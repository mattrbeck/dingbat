//! Port of src/dingbat/nds/arm/cp15.nim.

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

pub fn update_tcm(c: &mut Cp15) {
    c.dtcm_base = c.dtcm_reg & 0xFFFF_F000u32;
    c.dtcm_size = tcm_size_of(c.dtcm_reg);
    c.itcm_size = tcm_size_of(c.itcm_reg);
    c.dtcm_enabled = (c.control & (1u32 << 16)) != 0;
    c.dtcm_load_mode = (c.control & (1u32 << 17)) != 0;
    c.itcm_enabled = (c.control & (1u32 << 18)) != 0;
    c.itcm_load_mode = (c.control & (1u32 << 19)) != 0;
}

pub fn reset(c: &mut Cp15) {
    *c = Cp15::default();
    c.control = 0x00012078u32; // reset value: DTCM on, high vectors, ITCM off
    update_tcm(c);
}

pub fn vector_base(c: &Cp15) -> u32 {
    if (c.control & (1u32 << 13)) != 0 { 0xFFFF0000u32 } else { 0 }
}

pub fn ap_compact(ext: u32) -> u32 {
    // c5,c0,0/1 view of the extended permissions: the low 2 bits of each
    // region's 4-bit field.
    let mut result = 0u32;
    for i in 0u32..=7 {
        result = result | (((ext >> (i * 4)) & 3) << (i * 2));
    }
    result
}

pub fn ap_extend(compact: u32) -> u32 {
    let mut result = 0u32;
    for i in 0u32..=7 {
        result = result | (((compact >> (i * 2)) & 3) << (i * 4));
    }
    result
}

pub fn read(c: &Cp15, op1: u32, cn: u32, cm: u32, op2: u32) -> u32 {
    let _ = op1;
    match cn {
        0 => match op2 {
            1 => CP15_CACHE_TYPE,
            2 => CP15_TCM_SIZE,
            _ => CP15_ID,
        },
        1 => c.control,
        2 => {
            if op2 == 1 { c.icache_cfg } else { c.dcache_cfg }
        }
        3 => c.wbuf_cfg,
        5 => match op2 {
            0 => ap_compact(c.data_perm),
            1 => ap_compact(c.code_perm),
            2 => c.data_perm,
            _ => c.code_perm,
        },
        6 => c.prot_regions[(cm & 7) as usize],
        9 => {
            if cm == 1 {
                if op2 == 1 { c.itcm_reg } else { c.dtcm_reg }
            } else {
                if op2 == 1 { c.icache_lock } else { c.dcache_lock }
            }
        }
        13 => {
            if op2 == 1 { c.trace_pid } else { 0u32 } // c13,c0,0 FCSE PID reads 0
        }
        _ => 0,
    }
}

pub fn write(c: &mut Cp15, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
    // Returns nothing; callers re-read the TCM fields afterwards.
    let _ = op1;
    match cn {
        1 => {
            c.control = (c.control & !0x000FF085u32) | (v & 0x000FF085u32) | CP15_CONTROL_FIXED;
        }
        2 => {
            if op2 == 1 {
                c.icache_cfg = v
            } else {
                c.dcache_cfg = v
            }
        }
        3 => c.wbuf_cfg = v,
        5 => match op2 {
            0 => c.data_perm = ap_extend(v),
            1 => c.code_perm = ap_extend(v),
            2 => c.data_perm = v,
            _ => c.code_perm = v,
        },
        6 => c.prot_regions[(cm & 7) as usize] = v,
        7 => {
            if (cm == 0 && op2 == 4) || (cm == 8 && op2 == 2) {
                c.halt_request = true;
            }
            // cache maintenance: bus9 cp15_write (caches in timing)
        }
        9 => {
            if cm == 1 {
                if op2 == 1 {
                    c.itcm_reg = v & 0x3Eu32 // ITCM base is fixed at 0
                } else {
                    c.dtcm_reg = v & 0xFFFF_F03Eu32
                }
            } else {
                if op2 == 1 {
                    c.icache_lock = v
                } else {
                    c.dcache_lock = v
                }
            }
        }
        13 => {
            if op2 == 1 {
                c.trace_pid = v;
            }
        }
        _ => {}
    }
    update_tcm(c);
}
