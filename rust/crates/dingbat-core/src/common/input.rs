nim_enum! {
    pub enum Input { UP, DOWN, LEFT, RIGHT, A, B, SELECT, START, L, R }
}

nim_enum! {
    /// The DS's two buttons a GB/GBA has no bit for.
    pub enum DsInput { dsX, dsY }
}
