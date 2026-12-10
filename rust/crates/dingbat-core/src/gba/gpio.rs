//! Port of `src/dingbat/gba/gpio.nim`. GPIO had a `gba` back-reference, so
//! every proc takes the machine and reaches the port as `gba.bus.gpio`.

use super::*;

pub const SOLAR_DARK: u8 = 0xE8u8; // sensor light level with no sunlight

impl Gba {
    pub fn new_gpio(&mut self) -> GPIO {
        let mut result = GPIO { data: 0, direction: 0, allow_reads: false, rtc: self.new_rtc(), ..Default::default() };
        // Gyro carts (WarioWare: Twisted!) have no RTC
        // PORT: always non-nil (gba.cartridge)
        let gc = self.cartridge.game_code();
        result.gyro_present = true && (gc == b"RZWE" || gc == b"RZWJ" || gc == b"RZWP");
        result.solar_present = true && (gc[0..=2] == *b"U3I" || gc[0..=2] == *b"U32" || gc[0..=2] == *b"U33");
        result.solar_level = SOLAR_DARK;
        // An RTC cart's clock persists in its battery file: the trailer read with
        // the save resumes it.
        // PORT: always non-nil (gba.storage)
        if true && self.storage.rtc_cart && !result.gyro_present {
            self.storage.rtc = true;
            if self.storage.has_trailer {
                // PORT: rtc_apply_trailer works on `gba.bus.gpio.rtc`: the new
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
    /// saturating.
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

    pub fn solar_flag(&mut self) -> u8 {
        let gpio = &self.bus.gpio;
        if gpio.solar_counter >= gpio.solar_level { 0x8u8 } else { 0u8 }
    }
}

pub fn address_in_gpio(address: u32) -> bool {
    address >= 0x080000C4u32 && address <= 0x080000C9u32
}

impl Gba {
    /// Cart rumble motor state: GPIO bit 3 driven high as an output.
    pub fn gpio_rumble(&mut self) -> bool {
        let gpio = &self.bus.gpio;
        (gpio.direction & 0x8u8) != 0 && (gpio.data & 0x8u8) != 0
    }

    /// GBATEK "GBA Cart Gyro Sensor": bit 0 = start conversion, bit 1 = serial
    /// clock, bit 2 = serial data; shifted out on the falling edge (Assumed).
    pub fn gyro_update(&mut self, pins: u8) {
        let gpio = &mut self.bus.gpio;
        if (pins & 1u8) != 0 {
            let v = 1isize.max(0xFFEisize.min(0x6C0 + (gpio.gyro_z * (0x323 as f64)) as isize));
            gpio.gyro_sample = v as u16;
        }
        let clock = (pins & 2u8) != 0;
        if gpio.gyro_clock && !clock {
            gpio.gyro_out = ((gpio.gyro_sample >> 15) & 1u16) as u8;
            gpio.gyro_sample = gpio.gyro_sample << 1;
        }
        gpio.gyro_clock = clock;
    }

    /// Nim `[]` on GPIO.
    pub fn gpio_read(&mut self, io_addr: u32) -> u8 {
        match io_addr & 0xFFu32 {
            0xC4 => {
                // IO Port Data
                if self.bus.gpio.allow_reads {
                    if self.bus.gpio.gyro_present {
                        let gpio = &self.bus.gpio;
                        ((gpio.data & gpio.direction) | (gpio.gyro_out << 2)) & 0xFu8
                    } else {
                        // An output pin reads back the latch; an input pin the line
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
            0xC8 => {
                // IO Port Control
                if self.bus.gpio.allow_reads { 1u8 } else { 0u8 }
            }
            _ => 0u8,
        }
    }

    /// Hand the port's output levels to the device on the pins.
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
                // IO Port Data: latches every bit written (not masked by direction)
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
