//! The part of Nim's std/json the T5 programs use: `parseJson`, the node
//! accessors, `%*` (build a `JsonNode` by hand) and `$` (compact output,
//! `toUgly`). Objects keep their insertion order (Nim's OrderedTable).

use dingbat_core::nim::nim_float_str;

#[derive(Clone, Debug, PartialEq)]
pub enum JsonNode {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<JsonNode>),
    Obj(Vec<(String, JsonNode)>),
}

impl JsonNode {
    /// Nim `n[key]` (raises when the key is missing: here a panic).
    pub fn get(&self, key: &str) -> &JsonNode {
        match self {
            JsonNode::Obj(f) => &f.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("key not found: {}", key)).1,
            _ => panic!("not an object"),
        }
    }
    pub fn has_key(&self, key: &str) -> bool {
        match self {
            JsonNode::Obj(f) => f.iter().any(|(k, _)| k == key),
            _ => false,
        }
    }
    /// Nim `getStr` ("" for a node that is not a string).
    pub fn get_str(&self) -> String {
        match self {
            JsonNode::Str(s) => s.clone(),
            _ => String::new(),
        }
    }
    /// Nim `getInt` (0 for a node that is not an integer).
    pub fn get_int(&self) -> isize {
        match self {
            JsonNode::Int(i) => *i as isize,
            _ => 0,
        }
    }
    /// Nim `items` over an array (nothing for anything else).
    pub fn items(&self) -> &[JsonNode] {
        match self {
            JsonNode::Arr(a) => a,
            _ => &[],
        }
    }
    /// Nim `pairs` over an object.
    pub fn pairs(&self) -> &[(String, JsonNode)] {
        match self {
            JsonNode::Obj(f) => f,
            _ => &[],
        }
    }
    /// Nim `add` on an array node.
    pub fn add(&mut self, n: JsonNode) {
        if let JsonNode::Arr(a) = self {
            a.push(n);
        }
    }
    /// Nim `n[key] = v` on an object node (replaces in place).
    pub fn set(&mut self, key: &str, v: JsonNode) {
        if let JsonNode::Obj(f) = self {
            if let Some(e) = f.iter_mut().find(|(k, _)| k == key) {
                e.1 = v;
            } else {
                f.push((key.to_string(), v));
            }
        }
    }
}

/// `%*{...}`: an object from (key, node) pairs, in order.
pub fn jobj(fields: Vec<(&str, JsonNode)>) -> JsonNode {
    let mut o = JsonNode::Obj(Vec::new());
    for (k, v) in fields {
        o.set(k, v);
    }
    o
}
pub fn jint<T: TryInto<i64>>(v: T) -> JsonNode {
    JsonNode::Int(v.try_into().ok().unwrap())
}
pub fn jfloat(v: f64) -> JsonNode {
    JsonNode::Float(v)
}
pub fn jbool(v: bool) -> JsonNode {
    JsonNode::Bool(v)
}
pub fn jstr(v: &str) -> JsonNode {
    JsonNode::Str(v.to_string())
}

fn escape_json(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\t' => out.push_str("\\t"),
            '\u{b}' => out.push_str("\\u000b"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\0'..='\u{7}' => out.push_str(&format!("\\u000{}", c as u32)),
            '\u{e}'..='\u{1f}' => out.push_str(&format!("\\u00{:02X}", c as u32)),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push('"');
}

/// Nim `$` on a JsonNode (`toUgly`).
pub fn to_ugly(n: &JsonNode, out: &mut String) {
    match n {
        JsonNode::Arr(a) => {
            out.push('[');
            for (i, c) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                to_ugly(c, out);
            }
            out.push(']');
        }
        JsonNode::Obj(f) => {
            out.push('{');
            for (i, (k, v)) in f.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                escape_json(k, out);
                out.push(':');
                to_ugly(v, out);
            }
            out.push('}');
        }
        JsonNode::Str(s) => escape_json(s, out),
        JsonNode::Int(i) => out.push_str(&i.to_string()),
        JsonNode::Float(f) => out.push_str(&nim_float_str(*f)),
        JsonNode::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonNode::Null => out.push_str("null"),
    }
}

impl std::fmt::Display for JsonNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = String::new();
        to_ugly(self, &mut s);
        f.write_str(&s)
    }
}

/// Nim `parseJson` (raises on bad input: here an `Err`).
pub fn parse_json(s: &str) -> Result<JsonNode, String> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let n = parse_value(b, &mut i)?;
    skip_ws(b, &mut i);
    if i != b.len() {
        return Err(format!("trailing data at {}", i));
    }
    Ok(n)
}

pub fn parse_file(path: &str) -> Result<JsonNode, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("{}: {}", path, e))?;
    parse_json(&s)
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
        *i += 1;
    }
}

fn parse_value(b: &[u8], i: &mut usize) -> Result<JsonNode, String> {
    skip_ws(b, i);
    if *i >= b.len() {
        return Err("unexpected end".to_string());
    }
    match b[*i] {
        b'{' => {
            *i += 1;
            let mut o = JsonNode::Obj(Vec::new());
            skip_ws(b, i);
            if *i < b.len() && b[*i] == b'}' {
                *i += 1;
                return Ok(o);
            }
            loop {
                skip_ws(b, i);
                let k = parse_string(b, i)?;
                skip_ws(b, i);
                if *i >= b.len() || b[*i] != b':' {
                    return Err(format!("':' expected at {}", i));
                }
                *i += 1;
                let v = parse_value(b, i)?;
                o.set(&k, v);
                skip_ws(b, i);
                if *i < b.len() && b[*i] == b',' {
                    *i += 1;
                    continue;
                }
                if *i < b.len() && b[*i] == b'}' {
                    *i += 1;
                    return Ok(o);
                }
                return Err(format!("'}}' expected at {}", i));
            }
        }
        b'[' => {
            *i += 1;
            let mut a = Vec::new();
            skip_ws(b, i);
            if *i < b.len() && b[*i] == b']' {
                *i += 1;
                return Ok(JsonNode::Arr(a));
            }
            loop {
                a.push(parse_value(b, i)?);
                skip_ws(b, i);
                if *i < b.len() && b[*i] == b',' {
                    *i += 1;
                    continue;
                }
                if *i < b.len() && b[*i] == b']' {
                    *i += 1;
                    return Ok(JsonNode::Arr(a));
                }
                return Err(format!("']' expected at {}", i));
            }
        }
        b'"' => Ok(JsonNode::Str(parse_string(b, i)?)),
        b't' if b[*i..].starts_with(b"true") => {
            *i += 4;
            Ok(JsonNode::Bool(true))
        }
        b'f' if b[*i..].starts_with(b"false") => {
            *i += 5;
            Ok(JsonNode::Bool(false))
        }
        b'n' if b[*i..].starts_with(b"null") => {
            *i += 4;
            Ok(JsonNode::Null)
        }
        b'-' | b'0'..=b'9' => {
            let st = *i;
            let mut is_float = false;
            *i += 1;
            while *i < b.len() && matches!(b[*i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                if matches!(b[*i], b'.' | b'e' | b'E') {
                    is_float = true;
                }
                *i += 1;
            }
            let t = std::str::from_utf8(&b[st..*i]).unwrap();
            if is_float {
                t.parse::<f64>().map(JsonNode::Float).map_err(|e| e.to_string())
            } else {
                t.parse::<i64>().map(JsonNode::Int).map_err(|e| e.to_string())
            }
        }
        c => Err(format!("unexpected '{}' at {}", c as char, i)),
    }
}

fn parse_string(b: &[u8], i: &mut usize) -> Result<String, String> {
    if *i >= b.len() || b[*i] != b'"' {
        return Err(format!("string expected at {}", i));
    }
    *i += 1;
    let mut out: Vec<u8> = Vec::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        match c {
            b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
            b'\\' => {
                if *i >= b.len() {
                    break;
                }
                let e = b[*i];
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'/' => out.push(b'/'),
                    b'\\' => out.push(b'\\'),
                    b'"' => out.push(b'"'),
                    b'u' => {
                        let h = std::str::from_utf8(&b[*i..*i + 4]).map_err(|e| e.to_string())?;
                        let v = u32::from_str_radix(h, 16).map_err(|e| e.to_string())?;
                        *i += 4;
                        let ch = char::from_u32(v).unwrap_or('\u{fffd}');
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return Err(format!("bad escape at {}", i)),
                }
            }
            _ => out.push(c),
        }
    }
    Err("unterminated string".to_string())
}
