use super::*;

// Both windows are the identity: mbc_read indexes rom[idx] for either.
pub fn rom_rom_map(cart: &Mbc) -> (isize, isize) {
    (0, 0x4000)
}

pub fn rom_read(cart: &mut Mbc, idx: isize) -> u8 {
    match idx {
        0x0000..=0x3FFF => cart.rom[idx as usize],
        0x4000..=0x7FFF => cart.rom[idx as usize],
        0xA000..=0xBFFF => {
            let off = idx - 0xA000;
            if off < cart.ram.len() as isize { cart.ram[off as usize] } else { 0xFFu8 }
        }
        _ => 0xFFu8,
    }
}

pub fn rom_write(gb: &mut Gb, idx: isize, val: u8) {
    let cart = &mut gb.cartridge;
    match idx {
        0xA000..=0xBFFF => {
            let off = idx - 0xA000;
            if off < cart.ram.len() as isize {
                cart.ram_dirty = true;
                cart.ram[off as usize] = val;
            }
        }
        _ => {}
    }
}
