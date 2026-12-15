//! The ARM9's CP15 system control coprocessor: TCMs and protection unit.

use crate::nds::*;

pub const CP15_ID: u32 = 0x41059461u32;
pub const CP15_CACHE_TYPE: u32 = 0x0F0D2112u32;
pub const CP15_TCM_SIZE: u32 = 0x00140180u32;
pub const CP15_CONTROL_FIXED: u32 = 0x00000078u32; // bits 3-6 read as one

pub fn tcm_size_of(reg: u32) -> u32 {
    // Region register size field: 512 shl n bytes (n = bits 1-5).
    let n = (reg >> 1) & 0x1F;
    if n < 3 { 4096u32 } else { 512u32 << n }
}

impl Cp15 {
    pub fn update_tcm(&mut self) {
        self.dtcm_base = self.dtcm_reg & 0xFFFF_F000u32;
        self.dtcm_size = tcm_size_of(self.dtcm_reg);
        self.itcm_size = tcm_size_of(self.itcm_reg);
        self.dtcm_enabled = (self.control & (1u32 << 16)) != 0;
        self.dtcm_load_mode = (self.control & (1u32 << 17)) != 0;
        self.itcm_enabled = (self.control & (1u32 << 18)) != 0;
        self.itcm_load_mode = (self.control & (1u32 << 19)) != 0;
    }

    pub fn reset(&mut self) {
        *self = Cp15::default();
        self.control = 0x00012078u32; // reset value: DTCM on, high vectors, ITCM off
        self.update_tcm();
    }

    pub fn vector_base(&self) -> u32 {
        if (self.control & (1u32 << 13)) != 0 { 0xFFFF0000u32 } else { 0 }
    }
}

pub fn ap_compact(ext: u32) -> u32 {
    // c5,c0,0/1 view of the extended permissions: the low 2 bits of each
    // region's 4-bit field (GBATEK "CP15 Protection Unit").
    let mut result = 0u32;
    for i in 0u32..8 {
        result |= ((ext >> (i * 4)) & 3) << (i * 2);
    }
    result
}

pub fn ap_extend(compact: u32) -> u32 {
    let mut result = 0u32;
    for i in 0u32..8 {
        result |= ((compact >> (i * 2)) & 3) << (i * 4);
    }
    result
}

impl Cp15 {
    pub fn read(&self, op1: u32, cn: u32, cm: u32, op2: u32) -> u32 {
        let _ = op1;
        match cn {
            0 => match op2 {
                1 => CP15_CACHE_TYPE,
                2 => CP15_TCM_SIZE,
                _ => CP15_ID,
            },
            1 => self.control,
            2 => {
                if op2 == 1 {
                    self.icache_cfg
                } else {
                    self.dcache_cfg
                }
            }
            3 => self.wbuf_cfg,
            5 => match op2 {
                0 => ap_compact(self.data_perm),
                1 => ap_compact(self.code_perm),
                2 => self.data_perm,
                _ => self.code_perm,
            },
            6 => self.prot_regions[(cm & 7) as usize],
            9 => {
                if cm == 1 {
                    if op2 == 1 { self.itcm_reg } else { self.dtcm_reg }
                } else {
                    if op2 == 1 { self.icache_lock } else { self.dcache_lock }
                }
            }
            13 if op2 == 1 => self.trace_pid, // c13,c0,0 FCSE PID reads 0
            _ => 0,
        }
    }

    pub fn write(&mut self, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
        // Returns nothing; callers re-read the TCM fields afterwards.
        let _ = op1;
        match cn {
            1 => {
                self.control = (self.control & !0x000FF085u32) | (v & 0x000FF085u32) | CP15_CONTROL_FIXED;
            }
            2 => {
                if op2 == 1 {
                    self.icache_cfg = v
                } else {
                    self.dcache_cfg = v
                }
            }
            3 => self.wbuf_cfg = v,
            5 => match op2 {
                0 => self.data_perm = ap_extend(v),
                1 => self.code_perm = ap_extend(v),
                2 => self.data_perm = v,
                _ => self.code_perm = v,
            },
            6 => self.prot_regions[(cm & 7) as usize] = v,
            7 => {
                if (cm == 0 && op2 == 4) || (cm == 8 && op2 == 2) {
                    self.halt_request = true;
                }
                // cache maintenance: bus9 cp15_write (caches in timing)
            }
            9 => {
                if cm == 1 {
                    if op2 == 1 {
                        self.itcm_reg = v & 0x3Eu32 // ITCM base is fixed at 0
                    } else {
                        self.dtcm_reg = v & 0xFFFF_F03Eu32
                    }
                } else {
                    if op2 == 1 { self.icache_lock = v } else { self.dcache_lock = v }
                }
            }
            13 if op2 == 1 => {
                // c13,c0,1 / c13,c1,1: plain R/W; libnds keeps its IRQ mask
                // here across handlers.
                self.trace_pid = v;
            }
            _ => {}
        }
        self.update_tcm();
    }
}
