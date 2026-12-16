//! The command line: `--key`, `--key=val` or `--key:val`; `-abc` is three
//! short options and `-k=val` (or `-k:val`) one with a value; any other word,
//! `-` included, is an argument. A program takes an option's value from the
//! next word with `value`.

pub enum Arg {
    /// An option's key (without dashes) and the value given with it.
    Opt(String, String),
    Word(String),
}

pub struct Opts {
    args: Vec<String>,
    i: usize,
    shorts: Vec<char>,
}

impl Opts {
    pub fn new(args: Vec<String>) -> Opts {
        Opts { args, i: 0, shorts: Vec::new() }
    }

    /// The process's arguments, one that is not UTF-8 converted lossily.
    pub fn from_env() -> Opts {
        Opts::new(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect())
    }

    pub fn next(&mut self) -> Option<Arg> {
        if !self.shorts.is_empty() {
            return Some(self.short());
        }
        let a = self.args.get(self.i)?.clone();
        self.i += 1;
        if let Some(body) = a.strip_prefix("--") {
            Some(match body.split_once([':', '=']) {
                Some((k, v)) => Arg::Opt(k.to_string(), v.to_string()),
                None => Arg::Opt(body.to_string(), String::new()),
            })
        } else if a.len() > 1 && a.starts_with('-') {
            self.shorts = a[1..].chars().collect();
            Some(self.short())
        } else {
            Some(Arg::Word(a))
        }
    }

    fn short(&mut self) -> Arg {
        let key = self.shorts.remove(0).to_string();
        if matches!(self.shorts.first(), Some(':' | '=')) {
            let val = self.shorts[1..].iter().collect();
            self.shorts.clear();
            return Arg::Opt(key, val);
        }
        Arg::Opt(key, String::new())
    }

    /// An option's value: `val`, or when that is empty the next word ("" at
    /// the end).
    pub fn value(&mut self, val: String) -> String {
        if !val.is_empty() || self.i >= self.args.len() {
            return val;
        }
        self.i += 1;
        self.args[self.i - 1].clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(words: &[&str]) -> Vec<String> {
        let mut p = Opts::new(words.iter().map(|s| s.to_string()).collect());
        let mut out = Vec::new();
        while let Some(a) = p.next() {
            out.push(match a {
                Arg::Opt(k, v) if k == "take" => format!("take={}", p.value(v)),
                Arg::Opt(k, v) => format!("opt {k}={v}"),
                Arg::Word(w) => format!("word {w}"),
            });
        }
        out
    }

    #[test]
    fn forms() {
        assert_eq!(
            all(&["rom.gb", "--mode=serial", "--x:1:2", "-ab", "-k=v", "-", "--take", "-5", "--take=", "z", "--take"]),
            [
                "word rom.gb",
                "opt mode=serial",
                "opt x=1:2",
                "opt a=",
                "opt b=",
                "opt k=v",
                "word -",
                "take=-5",
                "take=z",
                "take=",
            ]
        );
    }
}
