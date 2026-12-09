//! Port of `src/dingbat/common/test_output.nim`.

#[derive(Clone, Debug)]
pub struct TestOutput {
    pub serial_buffer: Vec<u8>,
    pub sram_status: u8,
    pub sram_text: Vec<u8>,
    /// -1=running, 0=pass, 1=fail
    pub mooneye_result: isize,
    pub ed_breakpoint: bool,
    pub bb_breakpoint: bool,
    pub mgba_debug_buffer: [u8; 256],
    pub mgba_debug_pos: isize,
    pub mgba_debug_output: Vec<u8>,
    pub mgba_debug_enable: u16,
    pub agbeeg_log: Vec<u8>,
    pub finished: bool,
    pub result_text: String,
}

pub fn new_test_output() -> TestOutput {
    TestOutput {
        serial_buffer: Vec::new(),
        sram_status: 0,
        sram_text: Vec::new(),
        mooneye_result: -1,
        ed_breakpoint: false,
        bb_breakpoint: false,
        mgba_debug_buffer: [0; 256],
        mgba_debug_pos: 0,
        mgba_debug_output: Vec::new(),
        mgba_debug_enable: 0,
        agbeeg_log: Vec::new(),
        finished: false,
        result_text: String::new(),
    }
}

impl Default for TestOutput {
    fn default() -> Self {
        new_test_output()
    }
}
