use super::*;

impl Pipeline {
    pub fn push(&mut self, instr: u32) {
        debug_assert!(self.size < 2, "Pushing to full pipeline");
        let address = (self.pos + self.size) & 1;
        self.buffer[address] = instr;
        self.size += 1;
    }

    pub fn shift(&mut self) -> u32 {
        self.size = self.size.wrapping_sub(1);
        let result = self.buffer[self.pos];
        self.pos = (self.pos + 1) & 1;
        result
    }

    pub fn peek(&self) -> u32 {
        self.buffer[self.pos]
    }

    pub fn clear(&mut self) {
        self.size = 0;
    }
}
