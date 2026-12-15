//! Port of `src/dingbat/gba/gpio.nim`. GPIO had a `gba` back-reference, so
//! every proc takes the machine and reaches the port as `gba.bus.gpio`.

use super::*;

pub const SOLAR_DARK: u8 = 0xE8u8; // sensor light level with no sunlight

impl Gba {
    pub fn new_gpio(&mut self) -> GPIO {
        let mut result = GPIO { data: 0, direction: 0, allow_reads: false, rtc: self.new_rtc(), ..Default::default() };
        // Gyro carts (WarioWare: Twisted!) have no RTC; gyro clock edges on the
        // shared pins would fabricate RTC commands.
        let gc = self.cartridge.game_code();
        result.gyro_present = true && (gc == b"RZWE" || gc == b"RZWJ" || gc == b"RZWP");
        result.solar_present = true && (gc[0..=2] == *b"U3I" || gc[0..=2] == *b"U32" || gc[0..=2] == *b"U33");
        result.solar_level = SOLAR_DARK;
        // An RTC cart's clock persists in its battery file: the trailer read with
        // the save resumes it.
        if true && self.storage.rtc_cart && !result.gyro_present {
            self.storage.rtc = true;
            if self.storage.has_trailer {
                // rtc_apply_trailer works on `gba.bus.gpio.rtc`: the new
                // port is put there for the call, and whatever was there is put
                // back.
                let trailer = self.storage.trailer;
                let saved = core::mem::replace(&mut self.bus.gpio, result);
                let _ = self.rtc_apply_trailer(&trailer);
                result = core::mem::replace(&mut self.bus.gpio, saved);
            }
        }
        result
    }

    /// Reset (bit 1) clears the counter; each rising clock (bit 0) counts up,
    /// saturating. Chip select is not modelled: Boktai resets the counter before
    /// every measurement, so RTC traffic cannot reach a reading.
    pub fn solar_update(&mut self, pins: u8) {
        let gpio = &mut self.bus.gpio;
        if (pins & 2u8) != 0 {
            gpio.solar_counter = 0;
        }
        let clock = (pins & 1u8) != 0;
        if clock && !gpio.solar_clock && gpio.solar_counter < 0xFFu8 {
            gpio.solar_counter += 1;
        }
        gpio.solar_clock = clock;
    }

    pub fn solar_flag(&self) -> u8 {
        let gpio = &self.bus.gpio;
        if gpio.solar_counter >= gpio.solar_level { 0x8u8 } else { 0u8 }
    }
}

pub fn address_in_gpio(address: u32) -> bool {
    (0x080000C4u32..=0x080000C9u32).contains(&address)
}

impl Gba {
    /// Cart rumble motor state: GPIO bit 3 driven high as an output (Drill Dozer,
    /// WarioWare: Twisted!). Boktai's solar sensor uses bit 3 as an input, so
    /// this can only be rumble.
    pub fn gpio_rumble(&self) -> bool {
        let gpio = &self.bus.gpio;
        (gpio.direction & 0x8u8) != 0 && (gpio.data & 0x8u8) != 0
    }

    /// GBATEK "GBA Cart Gyro Sensor": bit 0 = start conversion, bit 1 = serial
    /// clock, bit 2 = serial data; "4 dummy bits ... followed by 12 data bits".
    /// Shifted out on the falling edge (Assumed: the game's read loop does not
    /// fix the edge, and rising-edge shifting halves every reading in WarioWare:
    /// Twisted!). Neutral 0x6C0, ±0x323 about the hard-rotation extremes;
    /// 0x000 / 0xFFF mean "no sensor", hence the clamp to 1..=0xFFE.
    pub fn gyro_update(&mut self, pins: u8) {
        let gpio = &mut self.bus.gpio;
        if (pins & 1u8) != 0 {
            let v = 1isize.max(0xFFEisize.min(0x6C0 + (gpio.gyro_z * (0x323 as f64)) as isize));
            gpio.gyro_sample = v as u16;
        }
        let clock = (pins & 2u8) != 0;
        if gpio.gyro_clock && !clock {
            gpio.gyro_out = ((gpio.gyro_sample >> 15) & 1u16) as u8;
            gpio.gyro_sample <<= 1;
        }
        gpio.gyro_clock = clock;
    }

    /// Nim `[]` on GPIO.
    pub fn gpio_read(&self, io_addr: u32) -> u8 {
        match io_addr & 0xFFu32 {
            0xC4 => {
                // IO Port Data
                if self.bus.gpio.allow_reads {
                    if self.bus.gpio.gyro_present {
                        let gpio = &self.bus.gpio;
                        ((gpio.data & gpio.direction) | (gpio.gyro_out << 2)) & 0xFu8
                    } else {
                        // An output pin reads back the latch; an input pin the line:
                        // the chip's SIO, and low for CS and SCK, which only the port
                        // drives (gba-rtc-test "In Pin" tests). Bit 3 is Boktai's solar
                        // flag and otherwise unconnected, reading low.
                        let lines = (if self.rtc_sio_level() { 0x2u8 } else { 0u8 })
                            | (if self.bus.gpio.solar_present { self.solar_flag() } else { 0u8 });
                        let gpio = &self.bus.gpio;
                        ((gpio.data & gpio.direction) | (lines & !gpio.direction)) & 0xFu8
                    }
                } else {
                    0u8
                }
            }
            0xC6 => {
                // IO Port Direction
                self.bus.gpio.direction & 0xFu8
            }
            0xC8
                // IO Port Control
                if self.bus.gpio.allow_reads => { 1u8 }
            _ => 0u8,
        }
    }

    /// Hand the port's output levels to the device on the pins. An input bit is
    /// not driven; the device sees it low (gba-rtc-test).
    pub fn drive_pins(&mut self, prev: u8) {
        let pins = self.bus.gpio.data & self.bus.gpio.direction;
        if self.bus.gpio.gyro_present {
            self.gyro_update(pins);
        } else {
            let direction = self.bus.gpio.direction;
            self.rtc_write(pins, prev, direction);
            if self.bus.gpio.solar_present {
                self.solar_update(pins);
            }
        }
    }

    /// Nim `[]=` on GPIO.
    pub fn gpio_write(&mut self, io_addr: u32, value: u8) {
        match io_addr & 0xFFu32 {
            0xC4 => {
                // IO Port Data: latches every bit written (not masked by direction);
                // a bit drives its pin while its direction is Out. Assumed from
                // Nintendo's RTC library, which writes SCK, then SCK|CS, and only
                // then sets the direction. Masked by direction, Sennen Kazoku misses
                // its power-on status probe and resets the clock at every boot.
                let prev = self.bus.gpio.data & self.bus.gpio.direction;
                self.bus.gpio.data = value & 0xFu8;
                self.drive_pins(prev);
            }
            0xC6 => {
                // IO Port Direction
                let prev = self.bus.gpio.data & self.bus.gpio.direction;
                self.bus.gpio.direction = value & 0x0Fu8;
                if (self.bus.gpio.data & self.bus.gpio.direction) != prev {
                    self.drive_pins(prev);
                }
            }
            0xC8 => {
                // IO Port Control
                self.bus.gpio.allow_reads = bit(value, 0);
            }
            _ => {}
        }
    }
}
