//! Port of src/dingbat/nds/boot.nim (one namespace with nds.nim's includes).

use crate::nds::*;
use crate::nds::{bus7::*, bus9::*, nds::*};

/// The BIOS GetCRC16 / header CRC: reflected 0xA001, byte-wise.
/// (Nim's default `start = 0xFFFF`.)
pub fn crc16(data: &[u8], start: u16) -> u16 {
    let mut crc = start;
    for &b in data {
        crc = crc ^ b as u16;
        for _ in 0..=7 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u16 } else { crc >> 1 };
        }
    }
    crc
}

/// firmware[02Ch]: the wifi settings CRC covers 02Ch..163h.
pub const FW_WIFI_CONFIG_LEN: isize = 0x138;
/// RF[0,4,5,6,7,8,9,0Ah,0Bh,1,2,3] as 24-bit index<<18 | data.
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
/// firmware[044h..063h]: W_CONFIG values after initialization from firmware.
pub const FW_W_CONFIG: [u16; 16] = [
    0x0002u16, 0x0017, 0x0026, 0x1818, 0x0048, 0x4840, 0x0058, 0x0042, 0x0140, 0x8064, 0xE0E0, 0x2443, 0x0003, 0x0032,
    0x01F4, 0x0101,
];

/// The type-2 RF's two writes for channel `ch` (firmware[0F2h + (ch-1)*6]).
pub fn fw_rf_channel(ch: isize) -> (u32, u32) {
    let mhz = if ch == 14 { 2484 } else { 2407 + 5 * ch };
    let num = ((((mhz - 374) as i64) << 25) + 22) / 44; // round(lo / 22 * 2^24)
    let n = (num >> 24) as u32;
    let frac = (num & 0xFFFFFF) as u32;
    ((5u32 << 18) | (n << 6) | (frac >> 18), (6u32 << 18) | (frac & 0x3FFFF))
}

/// synth_firmware's `w16at` template.
#[inline(always)]
pub fn synth_w16at(result: &mut [u8], o: isize, v: isize) {
    result[o as usize] = (v & 0xFF) as u8;
    result[(o + 1) as usize] = ((v >> 8) & 0xFF) as u8;
}

/// synth_firmware's `w24at` template.
#[inline(always)]
pub fn synth_w24at(result: &mut [u8], o: isize, v: u32) {
    result[o as usize] = (v & 0xFF) as u8;
    result[(o + 1) as usize] = ((v >> 8) & 0xFF) as u8;
    result[(o + 2) as usize] = ((v >> 16) & 0xFF) as u8;
}

/// A 256 KB firmware image for running without a firmware dump (boot.nim
/// lists what it holds).
pub fn synth_firmware() -> Vec<u8> {
    let mut result: Vec<u8> = vec![0u8; 256 * 1024];
    for i in 0x200..result.len() {
        result[i] = 0xFF;
    }
    let us: isize = 0x3FE00;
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
    // Wifi calibration. Games' wireless code refuses a section with config
    // length 0 or no enabled channel.
    synth_w16at(&mut result, 0x2C, FW_WIFI_CONFIG_LEN);
    result[0x2F] = 3; // wifi version: firmware v5
    let mac = [0x00u8, 0x09, 0xBF, 0x12, 0x34, 0x56]; // v1-v5 form 0009BFxxxxxx
    for i in 0..=5 {
        result[0x36 + i] = mac[i];
    }
    synth_w16at(&mut result, 0x3C, 0x3FFE); // channels 1..13 enabled
    synth_w16at(&mut result, 0x3E, 0xFFFF); // flags, "usually FFFFh"
    result[0x40] = 2; // RF chip type 2 (RF9008), as an original DS
    result[0x41] = 0x18; // 24 bits per RF entry
    result[0x42] = FW_RF_INIT.len() as u8; // 0Ch entries
    result[0x43] = 1; // unknown, "usually 01h"
    for (i, &v) in FW_W_CONFIG.iter().enumerate() {
        synth_w16at(&mut result, 0x44 + i as isize * 2, v as isize);
    }
    // BB[0..68h]: GBATEK names only 01h, 13h, 1Eh, 35h; 00h reads 6Dh (chip ID).
    // The rest: Assumed 00h.
    result[0x64 + 0x00] = 0x6D;
    result[0x64 + 0x01] = 0x9E;
    result[0x64 + 0x1E] = 0xBB;
    result[0x64 + 0x35] = 0x1F;
    for (i, &v) in FW_RF_INIT.iter().enumerate() {
        synth_w24at(&mut result, 0xCE + i as isize * 3, v);
    }
    for ch in 1..=14isize {
        let (rf5, rf6) = fw_rf_channel(ch);
        synth_w24at(&mut result, 0xF2 + (ch - 1) * 6, rf5);
        synth_w24at(&mut result, 0xF5 + (ch - 1) * 6, rf6);
        result[(0x146 + ch - 1) as usize] = 0xB4; // BB[1Eh] per channel: Assumed B4h
        result[(0x154 + ch - 1) as usize] = 0x10; // RF[9] TXVGC per channel: "usually 10h"
    }
    result[0x162] = 0x1A; // unknown, "usually 19h..1Ch": Assumed 1Ah
    for i in 0x163..=0x1FF {
        result[i] = 0xFF;
    }
    let wc = crc16(&result[0x2C..=(0x2C + FW_WIFI_CONFIG_LEN - 1) as usize], 0);
    synth_w16at(&mut result, 0x2A, wc as isize);
    // Access points 1-3: zero-filled, status FFh ("not configured"), CRC16
    // (initial 0) valid.
    for ap in 0..=2isize {
        let base = us - 0x400 + ap * 0x100;
        for i in 0..0x100 {
            result[(base + i) as usize] = 0;
        }
        result[(base + 0xE7) as usize] = 0xFF;
        let c = crc16(&result[base as usize..=(base + 0xFD) as usize], 0);
        synth_w16at(&mut result, base + 0xFE, c as isize);
    }
    for copy in 0..=1isize {
        let base = us + copy * 0x100;
        for i in 0..0x74 {
            result[(base + i) as usize] = 0; // 74h..FFh stay FFh: no extended settings
        }
        result[(base + 0x00) as usize] = 5; // version
        result[(base + 0x02) as usize] = 11; // favourite colour
        result[(base + 0x03) as usize] = 1; // birthday month
        result[(base + 0x04) as usize] = 1; // birthday day
        let nick = "dingbat";
        for (i, ch) in nick.bytes().enumerate() {
            result[(base + 0x06 + i as isize * 2) as usize] = ch;
        }
        result[(base + 0x1A) as usize] = nick.len() as u8;
        // touch calibration: adc (0x200,0x200) <-> (1,1); (0xE00,0xA00) <-> (255,191)
        let w16 = |result: &mut Vec<u8>, o: isize, v: isize| {
            result[(base + o) as usize] = (v & 0xFF) as u8;
            result[(base + o + 1) as usize] = (v >> 8) as u8;
        };
        w16(&mut result, 0x58, 0x200);
        w16(&mut result, 0x5A, 0x200);
        result[(base + 0x5C) as usize] = 1;
        result[(base + 0x5D) as usize] = 1;
        w16(&mut result, 0x5E, 0xE00);
        w16(&mut result, 0x60, 0xA00);
        result[(base + 0x62) as usize] = 255;
        result[(base + 0x63) as usize] = 191;
        w16(&mut result, 0x64, 1 | (3 << 4) | (0xFC << 8)); // English, max backlight, flags
        result[(base + 0x66) as usize] = 26; // year 2026
        result[(base + 0x70) as usize] = copy as u8; // update counter: copy 1 newer
        let c = crc16(&result[base as usize..=(base + 0x6F) as usize], 0xFFFF);
        w16(&mut result, 0x72, c as isize);
    }
    result
}

pub fn direct_boot(n: &mut Nds) {
    // PORT: Nim's `let rom = n.cart.rom` is a copy of the seq; a clone here
    // (the machine is written to while the header is read).
    let rom = n.cart.rom.clone();
    if rom.len() < 0x200 {
        eprintln!("nds: ROM too small for a header; nothing to boot");
        return;
    }
    let hdr32 = |o: isize| -> u32 { rd32(&rom, o) };
    let arm9_off = hdr32(0x20) as isize;
    let arm9_entry = hdr32(0x24);
    let arm9_ram = hdr32(0x28);
    let arm9_size = hdr32(0x2C) as isize;
    let arm7_off = hdr32(0x30) as isize;
    let arm7_entry = hdr32(0x34);
    let arm7_ram = hdr32(0x38);
    let arm7_size = hdr32(0x3C) as isize;
    // Binaries go through the CPUs' own maps, so 0x037F8000 / 0x0380xxxx ARM7
    // loads land in WRAM. WRAMCNT=3 first: all shared WRAM to the ARM7.
    n.wramcnt = 3;
    // PORT: Nim's unused bus objects `b9`, `b7` (discarded at the end) are dropped.
    for i in 0..arm9_size {
        if arm9_off + i < rom.len() as isize {
            write9::<8, false, false>(n, arm9_ram + i as u32, rom[(arm9_off + i) as usize] as u32);
        }
    }
    for i in 0..arm7_size {
        if arm7_off + i < rom.len() as isize {
            write7::<8>(n, arm7_ram + i as u32, rom[(arm7_off + i) as usize] as u32);
        }
    }
    // Secure area: the BIOS decrypts the first 2 KB, checks the "encryObj" ID
    // and overwrites it with E7FFDEFF E7FFDEFF.
    if arm9_off == 0x4000 && arm9_size >= 0x800 && cartcrypt::has_secure_area(&rom) {
        let mut area = rom[0x4000..0x4800].to_vec();
        if cartcrypt::boot_secure_area(&rom, &n.cart.key1_table, &mut area) {
            for i in 0..0x800usize {
                write9::<8, false, false>(n, arm9_ram + i as u32, area[i] as u32);
            }
        } else if n.cart.key1_table.len() == 0 && area.iter().any(|&it| it != 0) {
            eprintln!(
                "nds: the secure area looks encrypted and there is no BIOS7 dump to decrypt it (--bios); the game will likely crash"
            );
        }
    }
    // The HLE BIOS9 image keeps 0x20-0xBB for the logo the real one holds
    // there (hle_bios.s); it is the card's own header logo, 0C0h-15Bh
    if n.hle_bios9 && rom.len() >= 0x15C {
        for i in 0..0x9Cusize {
            n.bios9[0x20 + i] = rom[0xC0 + i];
        }
    }
    // Header to 0x27FFE00
    for i in 0..0x170usize {
        n.main_ram[0x3FFE00 + i] = rom[i];
    }
    // Boot info (GBATEK 12.2)
    let m32 = |n: &mut Nds, a: u32, v: u32| wr32(&mut n.main_ram, (a & 0x3FFFFF) as isize, v);
    let m16 = |n: &mut Nds, a: u32, v: u32| wr16(&mut n.main_ram, (a & 0x3FFFFF) as isize, v);
    let chip = n.cart.chip_id;
    m32(n, 0x027FF800u32, chip);
    m32(n, 0x027FF804u32, chip);
    m32(n, 0x027FFC00u32, chip);
    m32(n, 0x027FFC04u32, chip);
    m16(n, 0x027FF808u32, rd16(&rom, 0x15E));
    m16(n, 0x027FFC08u32, rd16(&rom, 0x15E));
    m16(n, 0x027FF80Au32, rd16(&rom, 0x06C));
    m16(n, 0x027FFC0Au32, rd16(&rom, 0x06C));
    m16(n, 0x027FF810u32, 0xFFFF);
    m16(n, 0x027FF850u32, 0x5835);
    m16(n, 0x027FFC10u32, 0x5835);
    m32(n, 0x027FF880u32, 7);
    m32(n, 0x027FF884u32, 6);
    let uso = spi::user_settings_offset(&n.spi) as u32;
    m32(n, 0x027FF868u32, uso);
    // as the real firmware leaves them: the firmware's part-5 CRC16
    // (fmw[026h]), the ARM7 RAM address (cart[038h]) and the boot flags
    let fw_crc = n.spi.firmware[0x26] as u32 | ((n.spi.firmware[0x27] as u32) << 8);
    m16(n, 0x027FF874u32, fw_crc);
    m32(n, 0x027FF860u32, rd32(&rom, 0x38));
    m32(n, 0x027FF890u32, 0xB0002A22u32);
    let gba = slot2::gba_header_info(&n.slot2); // 0xFF: no GBA cart
    for i in 0..12usize {
        n.main_ram[0x3FFC30 + i] = gba[i];
    }
    m16(n, 0x027FFC40u32, 1); // boot indicator
    let us = spi::user_settings(&n.spi);
    for i in 0..0x70isize {
        n.main_ram[(0x3FFC80 + i) as usize] = n.spi.firmware[(us + i) as usize];
    }
    wr32(&mut n.arm7_wram, 0xF980, 0xFBDD37BBu32);
    // I/O
    n.postflg9 = 1;
    n.postflg7 = 1;
    n.exmemcnt = 0x6000;
    n.exmem7_lo = 0;
    n.slot9_t = timing::slot_timing(n.exmemcnt);
    n.slot7_t = timing::slot_timing(n.exmem7_lo);
    // LCDs, both 2D engines, 3D rendering + geometry, engine A on top: what
    // the real firmware leaves at the cart's entry
    gpu::write_powcnt1(&mut n.gpu, 0x820F);
    n.powcnt2 = 1;
    n.wifiwaitcnt = 0x30; // the firmware's (GBATEK; the reference's direct boot too)
    n.biosprot = 0x1204;
    n.cart.romctrl = 0x2000_0000u32; // reset released, KEY2 data mode
    // CP15 and CPUs as the BIOS's own hand-off leaves them (boot.nim says why).
    cp15::reset(&mut n.cp15);
    cp15::write(&mut n.cp15, 0, 9, 1, 0, 0x0080000Au32);
    cp15::write(&mut n.cp15, 0, 1, 0, 0, 0x00012078u32);
    // The BIOS hand-off leaves the protection unit off but doesn't touch its
    // regions, permissions or cache bits. Assumed: a reference core's values.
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
        cp15::write(&mut n.cp15, 0, 6, cm, 0, v);
    }
    cp15::write(&mut n.cp15, 0, 5, 0, 2, 0x1511_1011u32); // data permissions
    cp15::write(&mut n.cp15, 0, 5, 0, 3, 0x0510_0011u32); // code permissions
    cp15::write(&mut n.cp15, 0, 2, 0, 0, 0x42); // data cachable: regions 1, 6
    cp15::write(&mut n.cp15, 0, 2, 0, 1, 0x42); // code cachable
    cp15::write(&mut n.cp15, 0, 3, 0, 0, 0x02); // write buffer: region 1
    cp15::write(&mut n.cp15, 0, 9, 1, 1, 0x20);
    timing::update_regions(&mut n.tm, &n.cp15);
    fetch_paths_off(n);
    n.arm9.vector_base = cp15::vector_base(&n.cp15);
    cpu::set_cpsr(&mut n.arm9, mSYS as u32 | cpu::FLAG_F);
    cpu::set_mode_sp(&mut n.arm9, mSYS, 0x00803EC0u32);
    cpu::set_mode_sp(&mut n.arm9, mIRQ, 0x00803FA0u32);
    cpu::set_mode_sp(&mut n.arm9, mSVC, 0x00803FC0u32);
    n.arm9.r[12] = arm9_entry;
    n.arm9.r[14] = arm9_entry;
    // ARM state: the PC's low two bits are not there. The fetch paths count
    // on a word-aligned PC to stay inside the block they read.
    n.arm9.next_pc = arm9_entry & !3u32;
    cpu::set_cpsr(&mut n.arm7, mSYS as u32 | cpu::FLAG_F);
    cpu::set_mode_sp(&mut n.arm7, mSYS, 0x0380FF00u32);
    cpu::set_mode_sp(&mut n.arm7, mIRQ, 0x0380FFB0u32);
    cpu::set_mode_sp(&mut n.arm7, mSVC, 0x0380FFDCu32);
    n.arm7.r[12] = arm7_entry;
    n.arm7.r[14] = arm7_entry;
    n.arm7.next_pc = arm7_entry & !3u32;
    n.arm7.vector_base = 0;
}

/// Power-on: both CPUs at their reset vectors in the real BIOSes. Values not
/// given by GBATEK are marked Assumed.
pub fn firmware_boot(n: &mut Nds) {
    n.wramcnt = 0; // Assumed: all shared WRAM to the ARM9
    fetch_paths_off(n);
    n.exmemcnt = 0x2000; // bit 13 reads set (GBATEK); ARM9 owns the slots
    n.cart.owner_arm7 = false;
    n.exmem7_lo = 0;
    n.postflg9 = 0;
    n.postflg7 = 0;
    n.biosprot = 0; // GBATEK "BIOSPROT": zero on power-up
    gpu::write_powcnt1(&mut n.gpu, 0); // Assumed: everything off
    n.powcnt2 = 1; // GBATEK "POWCNT2": speakers on, wifi off
    n.wifiwaitcnt = 0; // Assumed; the firmware sets 0030h
    cart::power_on(&mut n.cart);
    cp15::reset(&mut n.cp15);
    n.arm9.vector_base = cp15::vector_base(&n.cp15);
    cpu::set_cpsr(&mut n.arm9, mSVC as u32 | cpu::FLAG_I | cpu::FLAG_F);
    n.arm9.next_pc = n.arm9.vector_base;
    cpu::set_cpsr(&mut n.arm7, mSVC as u32 | cpu::FLAG_I | cpu::FLAG_F);
    n.arm7.vector_base = 0;
    n.arm7.next_pc = 0;
}
