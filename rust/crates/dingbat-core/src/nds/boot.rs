//! Port of src/dingbat/nds/boot.nim (one namespace with nds.nim's includes).
//!
//! Direct boot puts the machine in the state the BIOS and firmware leave it in
//! when they jump to a cart, without running them; docs/nds/gbatek-notes.md
//! 12.2 is the checklist it follows.

use crate::nds::nds::*;
use crate::nds::*;

/// The BIOS GetCRC16 / header CRC: reflected 0xA001, byte-wise.
/// (Nim's default `start = 0xFFFF`.)
pub fn crc16(data: &[u8], start: u16) -> u16 {
    let mut crc = start;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
        }
    }
    crc
}

/// firmware[02Ch]: the wifi settings CRC covers 02Ch..163h (GBATEK "DS
/// Firmware Wifi Calibration Data": "usually 0138h").
pub const FW_WIFI_CONFIG_LEN: usize = 0x138;
/// RF[0,4,5,6,7,8,9,0Ah,0Bh,1,2,3] as 24-bit index<<18 | data: GBATEK "DS Wifi
/// RF9008 Registers" example table, with RF[09h] = 01D50h ("firmware v5 and
/// up uses narrower tx filter").
pub const FW_RF_INIT: [u32; 12] = [
    0x00C007u32,
    0x129C03,
    0x141728,
    0x1AE8BA,
    0x1D456F,
    0x23FFFA,
    0x241D50,
    0x280001,
    0x2C0000,
    0x069C03,
    0x080022,
    0x0DFF6F,
];
/// firmware[044h..063h] for W_CONFIG_146h,148h,14Ah,14Ch,120h,122h,154h,144h,
/// 130h,132h,140h,142h, W_POWER_TX, 124h,128h,150h: GBATEK "DS Wifi
/// Configuration Ports"' "new value after initialization from firmware
/// settings" ("identical in all currently existing consoles"). W_POWER_TX has
/// none listed: Assumed its reset value 0003h.
pub const FW_W_CONFIG: [u16; 16] = [
    0x0002u16, 0x0017, 0x0026, 0x1818, 0x0048, 0x4840, 0x0058, 0x0042, 0x0140, 0x8064, 0xE0E0, 0x2443, 0x0003, 0x0032,
    0x01F4, 0x0101,
];

/// The type-2 RF's two writes for channel `ch` (firmware[0F2h + (ch-1)*6]):
/// RF[05h] = N << 6 | numerator bits 23-18, RF[06h] = numerator bits 17-0, a
/// fractional-N divider of the RFU's 22 MHz clock (GBATEK "DS Wifi RF9008
/// Registers", "DS Wifi" pin-outs). GBATEK's example (01728h, 2E8BAh) is N =
/// 92 + 10676410/2^24 = 2038 MHz / 22 MHz: channel 1 (2412 MHz) less a 374 MHz
/// IF. Other channels move the LO with the carrier (GBATEK "Channels": 2412..
/// 2472 MHz in 5 MHz steps, 2484 for 14), the fraction rounded to nearest.
pub fn fw_rf_channel(ch: usize) -> (u32, u32) {
    let mhz = if ch == 14 { 2484 } else { 2407 + 5 * ch as i64 };
    let num = (((mhz - 374) << 25) + 22) / 44; // round(lo / 22 * 2^24)
    let n = (num >> 24) as u32;
    let frac = (num & 0xFFFFFF) as u32;
    ((5u32 << 18) | (n << 6) | (frac >> 18), (6u32 << 18) | (frac & 0x3FFFF))
}

fn w16at(fw: &mut [u8], o: usize, v: u16) {
    fw[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn w24at(fw: &mut [u8], o: usize, v: u32) {
    fw[o..o + 3].copy_from_slice(&v.to_le_bytes()[..3]);
}

/// A 256 KB firmware image for running without a firmware dump (GBATEK "DS
/// Firmware Header", "Wifi Calibration Data", "Wifi Internet Access Points",
/// "User Settings"): an original-DS (type FFh, wifi v5) header with a MAC, a
/// CRC-valid type-2 wifi calibration section, three unconfigured access
/// points, two user-settings copies with valid CRCs. No firmware code: a
/// firmware boot needs a real dump.
pub fn synth_firmware() -> Vec<u8> {
    let mut result: Vec<u8> = vec![0u8; 256 * 1024];
    result[0x200..].fill(0xFF);
    let us: usize = 0x3FE00;
    result[0x08] = b'M';
    result[0x09] = b'A';
    result[0x0A] = b'C';
    result[0x0B] = b'P';
    result[0x1D] = 0xFF; // console type: DS
    result[0x1E] = 0xFF;
    result[0x1F] = 0xFF; // unused, FFh-filled
    result[0x20] = ((us / 8) & 0xFF) as u8;
    result[0x21] = ((us / 8) >> 8) as u8;
    result[0x28] = 0xFF;
    result[0x29] = 0xFF; // unused, FFh-filled
    // Wifi calibration (GBATEK "DS Firmware Wifi Calibration Data"). Games'
    // wireless code refuses a section with config length 0 or no enabled
    // channel ("A communication error has occurred" in SoulSilver's CONTINUE).
    w16at(&mut result, 0x2C, FW_WIFI_CONFIG_LEN as u16);
    result[0x2F] = 3; // wifi version: firmware v5
    let mac = [0x00u8, 0x09, 0xBF, 0x12, 0x34, 0x56]; // v1-v5 form 0009BFxxxxxx
    result[0x36..0x3C].copy_from_slice(&mac);
    w16at(&mut result, 0x3C, 0x3FFE); // channels 1..13 enabled
    w16at(&mut result, 0x3E, 0xFFFF); // flags, "usually FFFFh"
    result[0x40] = 2; // RF chip type 2 (RF9008), as an original DS
    result[0x41] = 0x18; // 24 bits per RF entry
    result[0x42] = FW_RF_INIT.len() as u8; // 0Ch entries
    result[0x43] = 1; // unknown, "usually 01h"
    for (i, &v) in FW_W_CONFIG.iter().enumerate() {
        w16at(&mut result, 0x44 + i * 2, v);
    }
    // BB[0..68h]: GBATEK names only 01h = 9Eh, 13h = 00h (CCA: carrier sense),
    // 1Eh = BBh (gain), 35h = 1Fh (ED threshold); 00h reads 6Dh (chip ID). The
    // rest: Assumed 00h (the BB chip's own settings; no model reads them).
    result[0x64] = 0x6D;
    result[0x64 + 0x01] = 0x9E;
    result[0x64 + 0x1E] = 0xBB;
    result[0x64 + 0x35] = 0x1F;
    for (i, &v) in FW_RF_INIT.iter().enumerate() {
        w24at(&mut result, 0xCE + i * 3, v);
    }
    for ch in 1..15 {
        let (rf5, rf6) = fw_rf_channel(ch);
        w24at(&mut result, 0xF2 + (ch - 1) * 6, rf5);
        w24at(&mut result, 0xF5 + (ch - 1) * 6, rf6);
        result[0x146 + ch - 1] = 0xB4; // BB[1Eh] per channel, "B1h..B7h": Assumed B4h
        result[0x154 + ch - 1] = 0x10; // RF[9] TXVGC per channel: "usually 10h"
    }
    result[0x162] = 0x1A; // unknown, "usually 19h..1Ch": Assumed 1Ah
    result[0x163..0x200].fill(0xFF);
    let wc = crc16(&result[0x2C..0x2C + FW_WIFI_CONFIG_LEN], 0);
    w16at(&mut result, 0x2A, wc);
    // Access points 1-3 (GBATEK "DS Firmware Wifi Internet Access Points"):
    // zero-filled, status FFh ("not configured"), CRC16 (initial 0) valid.
    for ap in 0..3 {
        let a = &mut result[us - 0x400 + ap * 0x100..][..0x100];
        a.fill(0);
        a[0xE7] = 0xFF;
        let c = crc16(&a[..0xFE], 0);
        w16at(a, 0xFE, c);
    }
    for copy in 0..2u8 {
        let s = &mut result[us + copy as usize * 0x100..][..0x100];
        s[..0x74].fill(0); // 74h..FFh stay FFh: no extended settings
        s[0] = 5; // version
        s[0x02] = 11; // favourite colour
        s[0x03] = 1; // birthday month
        s[0x04] = 1; // birthday day
        let nick = "dingbat";
        for (i, ch) in nick.bytes().enumerate() {
            s[0x06 + i * 2] = ch;
        }
        s[0x1A] = nick.len() as u8;
        // touch calibration: adc (0x200,0x200) <-> (1,1); (0xE00,0xA00) <-> (255,191)
        w16at(s, 0x58, 0x200);
        w16at(s, 0x5A, 0x200);
        s[0x5C] = 1;
        s[0x5D] = 1;
        w16at(s, 0x5E, 0xE00);
        w16at(s, 0x60, 0xA00);
        s[0x62] = 255;
        s[0x63] = 191;
        w16at(s, 0x64, 1 | (3 << 4) | (0xFC << 8)); // English, max backlight, flags
        s[0x66] = 26; // year 2026
        s[0x70] = copy; // update counter: copy 1 newer
        let c = crc16(&s[..0x70], 0xFFFF);
        w16at(s, 0x72, c);
    }
    result
}

/// GBATEK "DS Cartridge Header": where the ARM9 binary may load (main RAM).
pub const ARM9_LOAD: (u32, u32) = (0x0200_0000, 0x023B_FE00);
/// The same for the ARM7 binary: main RAM, or its own WRAM.
pub const ARM7_LOAD: [(u32, u32); 2] = [(0x0200_0000, 0x023B_FE00), (0x037F_8000, 0x0380_7E00)];

fn loads_inside(ram: u32, size: u32, (lo, hi): (u32, u32)) -> bool {
    ram >= lo && ram as u64 + size as u64 <= hi as u64
}

/// Why a direct boot cannot load this ROM's binaries, or None when it can:
/// a header too short, or a binary placed outside the RAM GBATEK allows it.
pub fn direct_boot_refusal(rom: &[u8]) -> Option<String> {
    if rom.len() < 0x200 {
        return Some("ROM too small for a header".to_string());
    }
    let (ram9, size9) = (rd32(rom, 0x28), rd32(rom, 0x2C));
    let (ram7, size7) = (rd32(rom, 0x38), rd32(rom, 0x3C));
    if !loads_inside(ram9, size9, ARM9_LOAD) {
        return Some(format!("its ARM9 binary ({size9:#X} bytes at {ram9:08X}) is outside main RAM"));
    }
    if !ARM7_LOAD.iter().any(|&r| loads_inside(ram7, size7, r)) {
        return Some(format!("its ARM7 binary ({size7:#X} bytes at {ram7:08X}) is outside main RAM and ARM7 WRAM"));
    }
    None
}

impl Nds {
    /// Boots the cart directly: the binaries loaded and the machine as the
    /// firmware leaves it at the cart's entry.
    pub fn direct_boot(&mut self) {
        // A copy: the machine is written to while the header is read.
        let rom = self.cart.rom.clone();
        if let Some(why) = direct_boot_refusal(&rom) {
            echo!("nds: {why}; nothing to boot");
            return;
        }
        let hdr32 = |o: usize| -> u32 { rd32(&rom, o) };
        let arm9_off = hdr32(0x20) as usize;
        let arm9_entry = hdr32(0x24);
        let arm9_ram = hdr32(0x28);
        let arm9_size = hdr32(0x2C) as usize;
        let arm7_off = hdr32(0x30) as usize;
        let arm7_entry = hdr32(0x34);
        let arm7_ram = hdr32(0x38);
        let arm7_size = hdr32(0x3C) as usize;
        // Binaries go through the CPUs' own maps, so 0x037F8000 / 0x0380xxxx ARM7
        // loads land in WRAM. WRAMCNT=3 first: all shared WRAM to the ARM7.
        self.wramcnt = 3;
        // The parts of the binaries the ROM holds.
        for (i, &b) in rom.iter().skip(arm9_off).take(arm9_size).enumerate() {
            self.write9::<8, false, false>(arm9_ram + i as u32, b as u32);
        }
        for (i, &b) in rom.iter().skip(arm7_off).take(arm7_size).enumerate() {
            self.write7::<8>(arm7_ram + i as u32, b as u32);
        }
        // Secure area (GBATEK "DS Cartridge Secure Area"): the BIOS decrypts the
        // first 2 KB, checks the "encryObj" ID and overwrites it with E7FFDEFF
        // E7FFDEFF. Dumps come decrypted (ID kept or already overwritten) or
        // encrypted; the encrypted form needs the BIOS7 dump's KEY1 table.
        if arm9_off == 0x4000 && arm9_size >= 0x800 && cartcrypt::has_secure_area(&rom) {
            let mut area = rom[0x4000..0x4800].to_vec();
            if cartcrypt::boot_secure_area(&rom, &self.cart.key1_table, &mut area) {
                for (i, &b) in area.iter().enumerate() {
                    self.write9::<8, false, false>(arm9_ram + i as u32, b as u32);
                }
            } else if self.cart.key1_table.is_empty() && area.iter().any(|&it| it != 0) {
                echo!(
                    "nds: the secure area looks encrypted and there is no BIOS7 dump to decrypt it (--bios); the game will likely crash"
                );
            }
        }
        // The HLE BIOS9 image keeps 0x20-0xBB for the logo the real one holds
        // there (hle_bios.s); it is the card's own header logo, 0C0h-15Bh
        if self.hle_bios9 && rom.len() >= 0x15C {
            self.bios9[0x20..0xBC].copy_from_slice(&rom[0xC0..0x15C]);
        }
        // Header to 0x27FFE00
        self.main_ram[0x3FFE00..0x3FFF70].copy_from_slice(&rom[..0x170]);
        // Boot info (GBATEK 12.2)
        let m32 = |n: &mut Nds, a: u32, v: u32| wr32(&mut n.main_ram[..], (a & 0x3FFFFF) as usize, v);
        let m16 = |n: &mut Nds, a: u32, v: u32| wr16(&mut n.main_ram[..], (a & 0x3FFFFF) as usize, v);
        let chip = self.cart.chip_id;
        m32(self, 0x027FF800u32, chip);
        m32(self, 0x027FF804u32, chip);
        m32(self, 0x027FFC00u32, chip);
        m32(self, 0x027FFC04u32, chip);
        m16(self, 0x027FF808u32, rd16(&rom, 0x15E));
        m16(self, 0x027FFC08u32, rd16(&rom, 0x15E));
        m16(self, 0x027FF80Au32, rd16(&rom, 0x06C));
        m16(self, 0x027FFC0Au32, rd16(&rom, 0x06C));
        m16(self, 0x027FF810u32, 0xFFFF);
        m16(self, 0x027FF850u32, 0x5835);
        m16(self, 0x027FFC10u32, 0x5835);
        m32(self, 0x027FF880u32, 7);
        m32(self, 0x027FF884u32, 6);
        let uso = self.spi.user_settings_offset() as u32;
        m32(self, 0x027FF868u32, uso);
        // as the real firmware leaves them (GBATEK "BIOS RAM Usage"; the user's
        // dumps booted with --boot firmware): the firmware's part-5 CRC16
        // (fmw[026h]; 27FF876h reads 0 there), the ARM7 RAM address (cart[038h])
        // and the boot flags
        let fw_crc = self.spi.firmware[0x26] as u32 | ((self.spi.firmware[0x27] as u32) << 8);
        m16(self, 0x027FF874u32, fw_crc);
        m32(self, 0x027FF860u32, rd32(&rom, 0x38));
        m32(self, 0x027FF890u32, 0xB0002A22u32);
        let gba = self.slot2.gba_header_info(); // 0xFF: no GBA cart
        self.main_ram[0x3FFC30..0x3FFC3C].copy_from_slice(&gba);
        m16(self, 0x027FFC40u32, 1); // boot indicator
        let us = self.spi.user_settings();
        self.main_ram[0x3FFC80..0x3FFCF0].copy_from_slice(&self.spi.firmware[us..us + 0x70]);
        wr32(&mut self.arm7_wram, 0xF980, 0xFBDD37BBu32);
        // I/O
        self.postflg9 = 1;
        self.postflg7 = 1;
        self.exmemcnt = 0x6000;
        self.exmem7_lo = 0;
        self.slot9_t = timing::slot_timing(self.exmemcnt);
        self.slot7_t = timing::slot_timing(self.exmem7_lo);
        // LCDs, both 2D engines, 3D rendering + geometry, engine A on top: what
        // the real firmware leaves at the cart's entry
        self.gpu.write_powcnt1(0x820F);
        self.powcnt2 = 1;
        self.wifiwaitcnt = 0x30; // the firmware's (GBATEK; the reference's direct boot too)
        self.biosprot = 0x1204;
        self.cart.romctrl = 0x2000_0000u32; // reset released, KEY2 data mode
        // CP15 and CPUs as the BIOS's own hand-off leaves them: on its way to the
        // entry (SoftReset and the firmware boot both pass through it) the ARM9
        // BIOS writes control 0x00012078 (DTCM on, ITCM off, high vectors) and
        // DTCM 0x0080000A (0x00800000, 16 KB), with the stacks in that DTCM; the
        // ARM7 BIOS sets its stacks at the top of its WRAM. Both end in System
        // mode, IRQs unmasked in the CPSR (IME is 0), FIQs masked.
        self.cp15.reset();
        self.cp15.write(0, 9, 1, 0, 0x0080000Au32);
        self.cp15.write(0, 1, 0, 0, 0x00012078u32);
        // The BIOS hand-off leaves the protection unit off but doesn't touch its
        // regions, permissions or cache bits: they stay as the firmware set them,
        // and old homebrew crt0s that enable the PU after adding only their own
        // regions rely on that (the 4K intro sd4k; docs/nds/compat.md). Assumed:
        // a reference core's direct-boot values, ITCM size 32 MB likewise
        // (tests/nds/src/boot_cp15, docs/dev/oracles.md); GBATEK lists none.
        for (cm, v) in [
            (0u32, 0x0400_0033u32),
            (1, 0x0200_002Bu32),
            (2, 0u32),
            (3, 0x0800_0035u32),
            (4, 0x0300_001Bu32),
            (5, 0u32),
            (6, 0xFFFF_001Du32),
            (7, 0x027F_F017u32),
        ] {
            self.cp15.write(0, 6, cm, 0, v);
        }
        self.cp15.write(0, 5, 0, 2, 0x1511_1011u32); // data permissions
        self.cp15.write(0, 5, 0, 3, 0x0510_0011u32); // code permissions
        self.cp15.write(0, 2, 0, 0, 0x42); // data cachable: regions 1, 6
        self.cp15.write(0, 2, 0, 1, 0x42); // code cachable
        self.cp15.write(0, 3, 0, 0, 0x02); // write buffer: region 1
        self.cp15.write(0, 9, 1, 1, 0x20);
        self.tm.update_regions(&self.cp15);
        self.fetch_paths_off();
        self.arm9.vector_base = self.cp15.vector_base();
        self.arm9.set_cpsr(CpuMode::Sys as u32 | cpu::FLAG_F);
        self.arm9.set_mode_sp(CpuMode::Sys, 0x00803EC0u32);
        self.arm9.set_mode_sp(CpuMode::Irq, 0x00803FA0u32);
        self.arm9.set_mode_sp(CpuMode::Svc, 0x00803FC0u32);
        self.arm9.r[12] = arm9_entry;
        self.arm9.r[14] = arm9_entry;
        // ARM state: the PC's low two bits are not there. The fetch paths count
        // on a word-aligned PC to stay inside the block they read.
        self.arm9.next_pc = arm9_entry & !3u32;
        self.arm7.set_cpsr(CpuMode::Sys as u32 | cpu::FLAG_F);
        self.arm7.set_mode_sp(CpuMode::Sys, 0x0380FF00u32);
        self.arm7.set_mode_sp(CpuMode::Irq, 0x0380FFB0u32);
        self.arm7.set_mode_sp(CpuMode::Svc, 0x0380FFDCu32);
        self.arm7.r[12] = arm7_entry;
        self.arm7.r[14] = arm7_entry;
        self.arm7.next_pc = arm7_entry & !3u32;
        self.arm7.vector_base = 0;
    }
}

impl Nds {
    /// Power-on: both CPUs at their reset vectors in the real BIOSes, which load
    /// the firmware from SPI flash; the firmware shows its menu and boots the
    /// card through the KEY1/KEY2 handshake (io/cart.rs). Values not given by
    /// GBATEK are marked Assumed.
    pub fn firmware_boot(&mut self) {
        self.wramcnt = 0; // Assumed: all shared WRAM to the ARM9
        self.fetch_paths_off();
        self.exmemcnt = 0x2000; // bit 13 reads set (GBATEK); ARM9 owns the slots
        self.cart.owner_arm7 = false;
        self.exmem7_lo = 0;
        self.postflg9 = 0;
        self.postflg7 = 0;
        self.biosprot = 0; // GBATEK "BIOSPROT": zero on power-up
        self.gpu.write_powcnt1(0); // Assumed: everything off
        self.powcnt2 = 1; // GBATEK "POWCNT2": speakers on, wifi off
        self.wifiwaitcnt = 0; // Assumed; the firmware sets 0030h
        self.cart.power_on();
        self.cp15.reset();
        self.arm9.vector_base = self.cp15.vector_base();
        self.arm9.set_cpsr(CpuMode::Svc as u32 | cpu::FLAG_I | cpu::FLAG_F);
        self.arm9.next_pc = self.arm9.vector_base;
        self.arm7.set_cpsr(CpuMode::Svc as u32 | cpu::FLAG_I | cpu::FLAG_F);
        self.arm7.vector_base = 0;
        self.arm7.next_pc = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(ram9: u32, size9: u32, ram7: u32, size7: u32) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        for (o, v) in [(0x20, 0x4000), (0x24, ram9), (0x28, ram9), (0x2C, size9)] {
            wr32(&mut rom, o, v);
        }
        for (o, v) in [(0x30, 0x6000), (0x34, ram7), (0x38, ram7), (0x3C, size7)] {
            wr32(&mut rom, o, v);
        }
        rom
    }

    #[test]
    fn binaries_load_only_where_gbatek_allows() {
        assert_eq!(direct_boot_refusal(&header(0x0200_0000, 0x1000, 0x037F_8000, 0x1000)), None);
        assert_eq!(direct_boot_refusal(&header(0x0200_0000, 0x3B_FE00, 0x0238_0000, 0x3_FE00)), None);
        assert_eq!(direct_boot_refusal(&header(0x0200_0000, 0x1000, 0x037F_8000, 0xFE00)), None);
        assert!(direct_boot_refusal(&header(0x0200_0000, 0x3B_FE01, 0x037F_8000, 0x1000)).is_some());
        assert!(direct_boot_refusal(&header(0x0400_0000, 0x100, 0x037F_8000, 0x1000)).is_some());
        assert!(direct_boot_refusal(&header(0xFFFF_FF00, 0x200, 0x037F_8000, 0x1000)).is_some());
        assert!(direct_boot_refusal(&header(0x0200_0000, 0x1000, 0x037F_8000, 0xFE01)).is_some());
        assert!(direct_boot_refusal(&header(0x0200_0000, 0x1000, 0x0400_0000, 0x10)).is_some());
        assert!(direct_boot_refusal(&[0u8; 0x1FF]).is_some());
    }

    #[test]
    fn a_refused_header_writes_nothing() {
        let n = new_nds(header(0x0400_0000, 0x200, 0x037F_8000, 0x1000), vec![], vec![], vec![], true, NdsBoot::Direct);
        assert!(n.main_ram.iter().all(|&b| b == 0));
        assert_eq!(n.wramcnt, 0);
    }
}
