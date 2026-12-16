//! What the test, tool and desktop programs share: the command line, number
//! parsing, picture, sound and JSON files, hashes, a seeded generator.
//! Nothing here is on an app's path.
#![forbid(unsafe_code)]

pub mod hash;
pub mod image;
pub mod json;
pub mod num;
pub mod opts;
pub mod rng;
pub mod wav;

/// A fatal error as the programs report one: `Error: unhandled exception:
/// <msg> [<kind>]` on stderr, exit code 1.
pub fn unhandled(msg: impl std::fmt::Display, kind: &str) -> ! {
    eprintln!("Error: unhandled exception: {} [{}]", msg, kind);
    std::process::exit(1)
}
