//! Port of src/dingbat/nds/io/cart.nim.
//!
//! PORT: the `irq9`, `irq7`, `sched` cursors are parameters (PORT_NOTES.md,
//! "Cursors"); `export backup, cartcrypt` -> call `backup::` / `cartcrypt::`.

use crate::nds::*;

pub fn chip_id_for(size: isize, ir: bool) -> u32 {
    let mb = core::cmp::max(1, size >> 20);
    let mut p: isize = 1;
    while p < mb {
        p = p << 1;
    }
    let size = if p <= 128 { p - 1 } else { 0x100 - p / 256 };
    let mut result = 0xC2u32 | ((size as u32) << 8);
    if p >= 128 {
        result = result | 0x8000_0000u32;
    }
    if ir {
        result = result | 0x0001_0000u32;
    }
    result
}

pub fn sync_key2(c: &mut Cart, seed0: u64) {
    c.card_k2 = cartcrypt::init_key2(seed0, cartcrypt::KEY2_SEED1);
    c.con_k2 = c.card_k2.clone();
    c.card_k2_on = true;
    for cpu in 0..=1 {
        c.seed_lo[cpu] = [(seed0 & 0xFFFF_FFFFu64) as u32, (cartcrypt::KEY2_SEED1 & 0xFFFF_FFFFu64) as u32];
        c.seed_hi[cpu] = [(seed0 >> 32) as u32, (cartcrypt::KEY2_SEED1 >> 32) as u32];
    }
}

pub fn set_key1_table(c: &mut Cart, table: Vec<u8>) {
    c.key1_table = table;
    if c.key1_table.len() as isize == cartcrypt::KEY1_TABLE_SIZE && c.rom.len() >= 0x10 {
        c.key1 = cartcrypt::init_key1(&c.key1_table, cartcrypt::gamecode(&c.rom), 2, 8);
    }
    c.secure = cartcrypt::card_secure_area(&c.rom, &c.key1_table);
}

pub fn new_cart(rom: Vec<u8>) -> Cart {
    let size = rom.len() as isize;
    let ir = size > 0x0C && rom[0x0C] == b'I';
    let sel = if size > 0x13 { rom[0x13] } else { 0u8 };
    // PORT: cursors irq9, irq7, sched not stored.
    let mut result = Cart {
        rom,
        chip_id: chip_id_for(size, ir),
        backup: backup::new_backup(),
        mode: cmMain,
        ..Default::default()
    };
    if size == 0 {
        result.chip_id = 0xFFFF_FFFFu32;
    }
    result.backup.ir = ir;
    if size > 0x0E && result.rom[0x0C] == b'A' && result.rom[0x0D] == b'R' && result.rom[0x0E] == b'F' {
        backup::force_kind(&mut result.backup, bkEeprom);
    }
    set_key1_table(&mut result, Vec::new());
    sync_key2(&mut result, cartcrypt::card_seed0(0, sel));
    result
}

pub fn power_on(c: &mut Cart) {
    c.in_reset = true;
    c.mode = cmRaw;
    c.romctrl = 0;
}

#[inline]
pub fn byte_cycles(c: &Cart) -> i64 {
    if (c.romctrl & (1u32 << 27)) != 0 { 16 } else { 10 }
}

pub fn schedule_word(c: &mut Cart, sched: &mut NdsScheduler, first: bool) {
    let mut bytes = 4i64;
    if first {
        bytes += 8 + (c.romctrl & 0x1FFF) as i64;
    } else if (c.pos & 0x1FF) == 0 && (c.romctrl & (1u32 << 28)) != 0 {
        bytes += ((c.romctrl >> 16) & 0x3F) as i64;
    }
    let at = sched.now + bytes * byte_cycles(c);
    sched::schedule(sched, at, evCartDone);
}

pub fn rom_byte(c: &Cart, a: isize) -> u8 {
    if c.rom.len() == 0 {
        return 0xFF;
    }
    c.rom[(a % c.rom.len() as isize) as usize]
}

pub fn finish_irq(c: &mut Cart, irq9: &mut IrqCtl, irq7: &mut IrqCtl) {
    if (c.auxspicnt & 0x4000) != 0 {
        irq::raise_irq(if c.owner_arm7 { irq7 } else { irq9 }, irqCartDone);
    }
}

pub fn fill_chip_id(c: &mut Cart, len: isize) {
    for i in 0..len {
        c.buf[i as usize] = ((c.chip_id >> (8 * (i & 3))) & 0xFF) as u8;
    }
}

pub fn reply_raw(c: &mut Cart, cmd: [u8; 8], len: isize) {
    match cmd[0] {
        0x00 => {
            for i in 0..len {
                c.buf[i as usize] = rom_byte(c, i & 0xFFF);
            }
        }
        0x90 => fill_chip_id(c, len),
        0x3C => {
            for i in 0..len {
                c.buf[i as usize] = 0xFF;
            }
            if c.key1_table.len() > 0 {
                c.mode = cmKey1;
            }
        }
        _ => {
            for i in 0..len {
                c.buf[i as usize] = 0xFF;
            }
        }
    }
}

pub fn reply_key1(c: &mut Cart, wire: [u8; 8], len: isize) -> [u8; 8] {
    let mut lo = ((wire[4] as u32) << 24) | ((wire[5] as u32) << 16) | ((wire[6] as u32) << 8) | wire[7] as u32;
    let mut hi = ((wire[0] as u32) << 24) | ((wire[1] as u32) << 16) | ((wire[2] as u32) << 8) | wire[3] as u32;
    cartcrypt::decrypt64(&c.key1, &mut lo, &mut hi);
    let mut cmd = [0u8; 8];
    for i in 0..=3u32 {
        cmd[i as usize] = (hi >> (24 - 8 * i)) as u8;
        cmd[4 + i as usize] = (lo >> (24 - 8 * i)) as u8;
    }
    c.key1_repeat = cmd == c.last_cmd;
    if !c.key1_repeat {
        c.sec_pos = 0;
    }
    c.last_cmd = cmd;
    let result = cmd;
    for i in 0..len {
        c.buf[i as usize] = 0;
    }
    match cmd[0] >> 4 {
        0x1 => fill_chip_id(c, len),
        0x2 => {
            let blk = (((cmd[0] as isize) & 0xF) << 12) | ((cmd[1] as isize) << 4) | ((cmd[2] as isize) >> 4);
            let base = blk * 0x1000;
            for i in 0..len {
                let a = base + ((c.sec_pos + i) & 0xFFF);
                c.buf[i as usize] = if a >= 0x4000 && a < 0x8000 && c.secure.len() == 0x4000 {
                    c.secure[(a - 0x4000) as usize]
                } else {
                    rom_byte(c, a)
                };
            }
            c.sec_pos += len;
        }
        _ => {}
    }
    result
}

pub fn after_key1(c: &mut Cart) {
    if (c.chip_id & 0x8000_0000u32) != 0 && !c.key1_repeat {
        return;
    }
    match c.last_cmd[0] >> 4 {
        0x4 => {
            let mmmnnn = (((c.last_cmd[2] as u32) & 0xF) << 20)
                | ((c.last_cmd[3] as u32) << 12)
                | ((c.last_cmd[4] as u32) << 4)
                | ((c.last_cmd[5] as u32) >> 4);
            let sel = if c.rom.len() > 0x13 { c.rom[0x13] } else { 0u8 };
            cartcrypt::seed(&mut c.card_k2, cartcrypt::card_seed0(mmmnnn, sel), cartcrypt::KEY2_SEED1);
        }
        0x6 => c.card_k2_on = false,
        0xA => c.mode = cmMain,
        _ => {}
    }
}

pub fn reply_main(c: &mut Cart, cmd: [u8; 8], len: isize) {
    match cmd[0] {
        0xB7 => {
            let mut a = ((cmd[1] as isize) << 24) | ((cmd[2] as isize) << 16) | ((cmd[3] as isize) << 8) | cmd[4] as isize;
            if a < 0x8000 {
                a = 0x8000 + (a & 0x1FF);
            }
            for i in 0..len {
                c.buf[i as usize] = rom_byte(c, (a & !0xFFF) + ((a + i) & 0xFFF));
            }
        }
        0xB8 => fill_chip_id(c, len),
        _ => {
            for i in 0..len {
                c.buf[i as usize] = 0;
            }
        }
    }
}

pub fn crypt_stream(c: &mut Cart, s: &mut [u8], card_on: bool, con_on: bool) {
    // PORT: Key2 has no PartialEq in types.rs: compare the fields.
    if card_on && con_on && c.card_k2.x == c.con_k2.x && c.card_k2.y == c.con_k2.y {
        cartcrypt::skip(&mut c.card_k2, s.len() as isize);
        c.con_k2 = c.card_k2.clone();
        return;
    }
    for i in 0..s.len() {
        if card_on {
            s[i] = s[i] ^ cartcrypt::next(&mut c.card_k2);
        }
        if con_on {
            s[i] = s[i] ^ cartcrypt::next(&mut c.con_k2);
        }
    }
}

pub fn start_transfer(c: &mut Cart, irq9: &mut IrqCtl, irq7: &mut IrqCtl, sched: &mut NdsScheduler) {
    let bs = (c.romctrl >> 24) & 7;
    let len: isize = if bs == 0 {
        0
    } else if bs == 7 {
        4
    } else {
        0x100 << bs
    };
    c.buf.resize(len as usize, 0);
    c.pos = 0;
    if c.rom.len() == 0 || c.in_reset {
        for i in 0..len {
            c.buf[i as usize] = 0xFF;
        }
    } else {
        let con_cmd = (c.romctrl & (1u32 << 22)) != 0;
        let con_data = (c.romctrl & (1u32 << 13)) != 0;
        let gaps = (c.romctrl & (1u32 << 28)) != 0;
        let mode = c.mode;
        let card_on = c.card_k2_on && mode != cmRaw;
        let mut cmd = c.command;
        crypt_stream(c, &mut cmd, card_on && mode == cmMain, con_cmd);
        match mode {
            cmRaw => reply_raw(c, cmd, len),
            cmKey1 => cmd = reply_key1(c, cmd, len),
            cmMain => reply_main(c, cmd, len),
        }
        let _ = cmd;
        let mut gap = vec![0u8; if gaps { (c.romctrl & 0x1FFF) as usize } else { 0 }];
        crypt_stream(c, &mut gap, card_on, con_data);
        let gap2 = ((c.romctrl >> 16) & 0x3F) as isize;
        let mut i: isize = 0;
        while i < len {
            let n = core::cmp::min(0x200, len - i);
            // PORT: Nim passes c.buf's slice as the stream while crypt_stream
            // takes c; the buffer is moved out around the call.
            let mut buf = core::mem::take(&mut c.buf);
            crypt_stream(c, &mut buf[i as usize..(i + n) as usize], card_on, con_data);
            c.buf = buf;
            i += n;
            if gaps && i < len && gap2 > 0 {
                gap.resize(gap2 as usize, 0);
                crypt_stream(c, &mut gap, card_on, con_data);
            }
        }
        // PORT: dropped when defined(ndsdebug) (cartlog)
        if mode == cmKey1 {
            after_key1(c);
        }
    }
    if len == 0 {
        c.romctrl = c.romctrl & !0x8080_0000u32;
        finish_irq(c, irq9, irq7);
    } else {
        schedule_word(c, sched, true);
    }
}

pub fn word_ready(c: &mut Cart) {
    if (c.romctrl & 0x8000_0000u32) != 0 && c.pos < c.buf.len() as isize {
        c.romctrl = c.romctrl | 0x0080_0000u32;
    }
}

pub fn read_data(c: &mut Cart, irq9: &mut IrqCtl, irq7: &mut IrqCtl, sched: &mut NdsScheduler) -> u32 {
    if (c.romctrl & 0x0080_0000u32) == 0 {
        return c.last_word;
    }
    let mut result: u32 = 0;
    for i in 0..=3 {
        result = result | ((c.buf[(c.pos + i) as usize] as u32) << (8 * i));
    }
    c.last_word = result;
    c.pos += 4;
    c.romctrl = c.romctrl & !0x0080_0000u32;
    if c.pos >= c.buf.len() as isize {
        c.romctrl = c.romctrl & !0x8000_0000u32;
        finish_irq(c, irq9, irq7);
    } else {
        schedule_word(c, sched, false);
    }
    result
}

pub fn data_ready(c: &Cart) -> bool {
    (c.romctrl & 0x0080_0000u32) != 0
}

pub fn read_reg(c: &mut Cart, sched: &mut NdsScheduler, offset: u32) -> u32 {
    match offset {
        0x1A0 => {
            let busy = if sched.now < c.spi_busy_until { 0x80u32 } else { 0 };
            (c.auxspicnt as u32) | busy | ((c.spi_out as u32) << 16)
        }
        0x1A4 => c.romctrl,
        _ => 0,
    }
}

pub fn spi_byte_cycles(cnt: u16) -> i64 {
    const HZ: [i64; 4] = [4_000_000i64, 2_000_000, 1_000_000, 512 * 1024];
    (8 * sched::MASTER_HZ as i64 + HZ[(cnt & 3) as usize] - 1) / HZ[(cnt & 3) as usize]
}

#[inline]
pub fn spi_selected(c: &Cart) -> bool {
    (c.auxspicnt & 0xA000u16) == 0xA000
}

pub fn write_reg(
    c: &mut Cart,
    irq9: &mut IrqCtl,
    irq7: &mut IrqCtl,
    sched: &mut NdsScheduler,
    offset: u32,
    v: u32,
    mask: u32,
    pc: u32,
    from7: bool,
) {
    match offset {
        0x1A0 => {
            if (mask & 0xFFFF) != 0 {
                let was = spi_selected(c);
                c.auxspicnt = (c.auxspicnt & !(mask as u16)) | ((v as u16) & (mask as u16));
                if was && !spi_selected(c) {
                    backup::deselect(&mut c.backup);
                }
            }
            if (mask & 0x00FF_0000u32) != 0 && spi_selected(c) {
                c.spi_out = backup::transfer(&mut c.backup, (v >> 16) as u8, pc);
                c.spi_busy_until = sched.now + spi_byte_cycles(c.auxspicnt);
                // PORT: dropped when defined(ndsdebug) (spilog)
                if (c.auxspicnt & 0x40) == 0 {
                    backup::deselect(&mut c.backup);
                }
            }
        }
        0x1A4 => {
            let was_busy = (c.romctrl & 0x8000_0000u32) != 0;
            let ready = c.romctrl & 0x0080_0000u32;
            let reset_released = (c.romctrl & 0x2000_0000u32) != 0;
            c.romctrl = (((c.romctrl & !mask) | (v & mask)) & !0x0080_8000u32) | ready;
            if reset_released {
                c.romctrl = c.romctrl | 0x2000_0000u32;
            }
            if (v & mask & 0x8000u32) != 0 {
                let cpu = if from7 { 1 } else { 0 };
                let s0 = (c.seed_lo[cpu][0] as u64) | (((c.seed_hi[cpu][0] & 0x7F) as u64) << 32);
                let s1 = (c.seed_lo[cpu][1] as u64) | (((c.seed_hi[cpu][1] & 0x7F) as u64) << 32);
                cartcrypt::seed(&mut c.con_k2, s0, s1);
            }
            if c.in_reset && (c.romctrl & 0x2000_0000u32) != 0 {
                c.in_reset = false;
                c.mode = cmRaw;
                c.card_k2 = cartcrypt::init_key2(cartcrypt::KEY2_PRE_SEED0, cartcrypt::KEY2_SEED1);
                c.card_k2_on = true;
            }
            if (c.romctrl & 0x8000_0000u32) != 0 && !was_busy {
                start_transfer(c, irq9, irq7, sched);
            } else if was_busy && (c.romctrl & 0x8000_0000u32) == 0 {
                sched::cancel(sched, evCartDone);
                c.romctrl = c.romctrl & !0x0080_0000u32;
            }
        }
        0x1A8 | 0x1AC => {
            let base = (offset - 0x1A8) as usize;
            for i in 0..=3usize {
                if ((mask >> (8 * i)) & 0xFF) != 0 {
                    c.command[base + i] = ((v >> (8 * i)) & 0xFF) as u8;
                }
            }
        }
        0x1B0 | 0x1B4 => {
            let cpu = if from7 { 1 } else { 0 };
            let k = ((offset - 0x1B0) / 4) as usize;
            c.seed_lo[cpu][k] = (c.seed_lo[cpu][k] & !mask) | (v & mask);
        }
        0x1B8 => {
            let cpu = if from7 { 1 } else { 0 };
            if (mask & 0x7F) != 0 {
                c.seed_hi[cpu][0] = v & 0x7F;
            }
            if (mask & 0x7F_0000) != 0 {
                c.seed_hi[cpu][1] = (v >> 16) & 0x7F;
            }
        }
        _ => {}
    }
}
