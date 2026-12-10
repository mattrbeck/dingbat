use super::*;

impl Pipeline {
    pub fn push(&mut self, instr: u32) {
        debug_assert!(self.size < 2, "Pushing to full pipeline");
        let address = (self.pos + self.size) & 1;
        self.buffer[address as usize] = instr;
        self.size += 1;
    }

    pub fn shift(&mut self) -> u32 {
        self.size -= 1;
        let result = self.buffer[self.pos as usize];
        self.pos = (self.pos + 1) & 1;
        result
    }

    pub fn peek(&self) -> u32 {
        self.buffer[self.pos as usize]
    }

    pub fn clear(&mut self) {
        self.size = 0;
    }
}
