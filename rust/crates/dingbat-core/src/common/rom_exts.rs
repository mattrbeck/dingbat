//! Port of `src/dingbat/common/rom_exts.nim`: the file extensions each core's
//! ROMs go by, for every frontend that picks a core by a file's name.
//!
//! Not `.dmg`: on macOS that is a disk image, which would boot as a Game Boy
//! cart full of noise.

pub const GB_ROM_EXTS: [&str; 4] = [".gb", ".gbc", ".cgb", ".sgb"];
pub const ROM_EXTS: [&str; 5] = [".gba", ".gb", ".gbc", ".cgb", ".sgb"];
