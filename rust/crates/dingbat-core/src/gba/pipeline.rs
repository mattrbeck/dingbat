use super::*;

pub fn push(p: &mut Pipeline, instr: u32) {
    debug_assert!(p.size < 2, "Pushing to full pipeline");
    let address = (p.pos + p.size) & 1;
    p.buffer[address as usize] = instr;
    p.size += 1;
}

pub fn shift(p: &mut Pipeline) -> u32 {
    p.size -= 1;
    let result = p.buffer[p.pos as usize];
    p.pos = (p.pos + 1) & 1;
    result
}

pub fn peek(p: &Pipeline) -> u32 {
    p.buffer[p.pos as usize]
}

pub fn clear(p: &mut Pipeline) {
    p.size = 0;
}
