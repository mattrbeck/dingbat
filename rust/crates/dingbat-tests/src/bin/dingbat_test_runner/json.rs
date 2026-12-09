//! The part of std/json the runner uses: parse a document, keep object keys
//! in file order, and read values the way JsonNode's getters do.
// PORT: std/json -> this hand-written reader (no JSON in Rust's std).

#[derive(Clone, Debug)]
pub enum JsonNode {
    JNull,
    JBool(bool),
    JInt(i64),
    JFloat(f64),
    JString(String),
    JObject(Vec<(String, JsonNode)>),
    JArray(Vec<JsonNode>),
}
pub use JsonNode::*;

impl JsonNode {
    /// `node[key]`; a missing key is Nim's KeyError.
    pub fn at(&self, key: &str) -> Result<&JsonNode, String> {
        if let JObject(fields) = self {
            for (k, v) in fields {
                if k == key {
                    return Ok(v);
                }
            }
            return Err(format!("key not found: {}", key));
        }
        Err(format!("not an object: {}", key))
    }

    pub fn has_key(&self, key: &str) -> bool {
        match self {
            JObject(fields) => fields.iter().any(|(k, _)| k == key),
            _ => false,
        }
    }

    pub fn get_str(&self) -> String {
        match self {
            JString(s) => s.clone(),
            _ => String::new(),
        }
    }

    pub fn get_int(&self) -> isize {
        match self {
            JInt(n) => *n as isize,
            _ => 0,
        }
    }

    pub fn get_biggest_int(&self) -> i64 {
        match self {
            JInt(n) => *n,
            _ => 0,
        }
    }

    pub fn get_bool(&self) -> bool {
        match self {
            JBool(b) => *b,
            _ => false,
        }
    }

    pub fn is_int(&self) -> bool {
        matches!(self, JInt(_))
    }

    /// `for x in node` (an array).
    pub fn items(&self) -> &[JsonNode] {
        match self {
            JArray(a) => a,
            _ => &[],
        }
    }

    /// `for k, v in node.pairs` (an object).
    pub fn pairs(&self) -> &[(String, JsonNode)] {
        match self {
            JObject(f) => f,
            _ => &[],
        }
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }

    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("input({}) Error: {}", self.i, what))
    }

    fn lit(&mut self, word: &str) -> Result<(), String> {
        if self.b[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(())
        } else {
            self.err(&format!("{} expected", word))
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.b.len() {
            return self.err("bad unicode escape");
        }
        let s = std::str::from_utf8(&self.b[self.i..self.i + 4]).map_err(|e| e.to_string())?;
        let v = u32::from_str_radix(s, 16).map_err(|_| "bad unicode escape".to_string())?;
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            if self.i >= self.b.len() {
                return self.err("unterminated string");
            }
            let c = self.b[self.i];
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    if self.i >= self.b.len() {
                        return self.err("unterminated string");
                    }
                    let e = self.b[self.i];
                    self.i += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let mut cp = self.hex4()?;
                            if (0xD800..0xDC00).contains(&cp) && self.b[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                            let mut tmp = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                        }
                        _ => return self.err("bad escape"),
                    }
                }
                _ => out.push(c),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn number(&mut self) -> Result<JsonNode, String> {
        let start = self.i;
        let mut is_float = false;
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'0'..=b'9' => {}
                b'.' | b'e' | b'E' | b'+' | b'-' => is_float = true,
                _ => break,
            }
            self.i += 1;
        }
        let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|e| e.to_string())?;
        if is_float {
            s.parse::<f64>().map(JFloat).map_err(|e| e.to_string())
        } else {
            match s.parse::<i64>() {
                Ok(n) => Ok(JInt(n)),
                Err(_) => Ok(JString(s.to_string())),
            }
        }
    }

    fn value(&mut self) -> Result<JsonNode, String> {
        self.ws();
        if self.i >= self.b.len() {
            return self.err("unexpected end");
        }
        match self.b[self.i] {
            b'{' => {
                self.i += 1;
                let mut fields: Vec<(String, JsonNode)> = Vec::new();
                self.ws();
                if self.i < self.b.len() && self.b[self.i] == b'}' {
                    self.i += 1;
                    return Ok(JObject(fields));
                }
                loop {
                    self.ws();
                    if self.i >= self.b.len() || self.b[self.i] != b'"' {
                        return self.err("string literal as key expected");
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.i >= self.b.len() || self.b[self.i] != b':' {
                        return self.err("':' expected");
                    }
                    self.i += 1;
                    let v = self.value()?;
                    // Nim's OrderedTable `[]=`: a repeated key keeps its slot.
                    if let Some(slot) = fields.iter_mut().find(|(fk, _)| *fk == k) {
                        slot.1 = v;
                    } else {
                        fields.push((k, v));
                    }
                    self.ws();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    } else if self.i < self.b.len() && self.b[self.i] == b'}' {
                        self.i += 1;
                        return Ok(JObject(fields));
                    } else {
                        return self.err("'}' expected");
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.i < self.b.len() && self.b[self.i] == b']' {
                    self.i += 1;
                    return Ok(JArray(items));
                }
                loop {
                    items.push(self.value()?);
                    self.ws();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    } else if self.i < self.b.len() && self.b[self.i] == b']' {
                        self.i += 1;
                        return Ok(JArray(items));
                    } else {
                        return self.err("']' expected");
                    }
                }
            }
            b'"' => self.string().map(JString),
            b't' => self.lit("true").map(|_| JBool(true)),
            b'f' => self.lit("false").map(|_| JBool(false)),
            b'n' => self.lit("null").map(|_| JNull),
            b'-' | b'0'..=b'9' => self.number(),
            _ => self.err("unexpected character"),
        }
    }
}

pub fn parse_json(s: &str) -> Result<JsonNode, String> {
    let mut p = Parser { b: s.as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i < p.b.len() {
        return p.err("EOF expected");
    }
    Ok(v)
}

pub fn parse_file(path: &str) -> Result<JsonNode, String> {
    let data = std::fs::read(path).map_err(|_| format!("cannot read from file: {}", path))?;
    parse_json(&String::from_utf8_lossy(&data))
}
