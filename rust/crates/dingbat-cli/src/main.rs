//! Headless runner for the Rust cores: the minimal front end, and the Rust
//! side of the lockstep check against the Nim cores (tools/rsparity).
#![forbid(unsafe_code)]

mod chain;
mod gbatrace;
mod gbtrace;
#[cfg(not(feature = "skip_nds"))]
mod ndstrace;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("gbtrace") => gbtrace::run(&args[1..]),
        Some("gbatrace") => gbatrace::run(&args[1..]),
        #[cfg(not(feature = "skip_nds"))]
        Some("ndstrace") => ndstrace::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: dingbat-rs gbtrace|gbatrace|ndstrace <rom> <frames> [--dmg|--cgb] [--press=<frame>:<btn>,...] [--insn=<frame>] [--dump=<frame>:<path>] [--load=<frame>:<path>] [--ppm=<path>] [--every=<frames>]"
            );
            2
        }
    };
    std::process::exit(code);
}
