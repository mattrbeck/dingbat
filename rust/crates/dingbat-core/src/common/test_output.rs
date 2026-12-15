//! What a test ROM reports, captured for the harnesses.

#[derive(Clone, Debug)]
pub struct TestOutput {
    pub serial_buffer: Vec<u8>,
    pub sram_status: u8,
    pub sram_text: Vec<u8>,
    /// The mooneye verdict: None while running.
    pub mooneye_pass: Option<bool>,
    /// Treat SM83 opcode 0xED as a mooneye breakpoint.
    pub ed_breakpoint: bool,
    /// LD B,B ends the run whatever the registers hold.
    pub bb_breakpoint: bool,
    pub mgba_debug_buffer: [u8; 256],
    pub mgba_debug_output: Vec<u8>,
    pub mgba_debug_enable: u16,
    /// The AGBEEG aging cartridge's CI port (a byte register at 0x04999990):
    /// NUL-terminated test name, then "PASS"/"FAIL", repeated, then "DONE".
    pub agbeeg_log: Vec<u8>,
    pub finished: bool,
    pub result_text: String,
}

impl Default for TestOutput {
    fn default() -> Self {
        TestOutput {
            serial_buffer: Vec::new(),
            sram_status: 0,
            sram_text: Vec::new(),
            mooneye_pass: None,
            ed_breakpoint: false,
            bb_breakpoint: false,
            mgba_debug_buffer: [0; 256],
            mgba_debug_output: Vec::new(),
            mgba_debug_enable: 0,
            agbeeg_log: Vec::new(),
            finished: false,
            result_text: String::new(),
        }
    }
}
