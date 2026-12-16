//! JSON through serde_json, into a tree that keeps an object's keys in file
//! order (the suites list their rows in it; serde_json's own map sorts).
//! A getter on a node of another kind gives the default (empty, 0, false).

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    /// A repeated key keeps its first place with the last value.
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(s: &str) -> Result<Json, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }

    pub fn read(path: &str) -> Result<Json, String> {
        let data = std::fs::read(path).map_err(|_| format!("cannot read from file: {}", path))?;
        Json::parse(&String::from_utf8_lossy(&data)).map_err(|e| format!("{}: {}", path, e))
    }

    pub fn at(&self, key: &str) -> Result<&Json, String> {
        match self {
            Json::Obj(f) => f.iter().find(|(k, _)| k == key).map(|(_, v)| v).ok_or(format!("key not found: {}", key)),
            _ => Err(format!("not an object: {}", key)),
        }
    }

    /// The value at `key`; panics when there is none.
    pub fn get(&self, key: &str) -> &Json {
        self.at(key).unwrap_or_else(|e| panic!("{}", e))
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.at(key).is_ok()
    }

    pub fn get_str(&self) -> &str {
        match self {
            Json::Str(s) => s,
            _ => "",
        }
    }

    pub fn get_int(&self) -> isize {
        self.get_i64() as isize
    }

    pub fn get_i64(&self) -> i64 {
        match self {
            Json::Int(n) => *n,
            _ => 0,
        }
    }

    /// An integer as a float too.
    pub fn get_float(&self) -> f64 {
        match self {
            Json::Float(f) => *f,
            Json::Int(n) => *n as f64,
            _ => 0.0,
        }
    }

    pub fn get_bool(&self) -> bool {
        matches!(self, Json::Bool(true))
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Json::Int(_))
    }

    pub fn items(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
        }
    }

    pub fn pairs(&self) -> &[(String, Json)] {
        match self {
            Json::Obj(f) => f,
            _ => &[],
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Json::Arr(a) => a.len(),
            Json::Obj(f) => f.len(),
            _ => 0,
        }
    }

    pub fn push(&mut self, n: Json) {
        if let Json::Arr(a) = self {
            a.push(n);
        }
    }

    pub fn set(&mut self, key: &str, v: Json) {
        if let Json::Obj(f) = self {
            match f.iter_mut().find(|(k, _)| k == key) {
                Some(e) => e.1 = v,
                None => f.push((key.to_string(), v)),
            }
        }
    }
}

/// An object of these fields, in this order.
pub fn obj(fields: Vec<(&str, Json)>) -> Json {
    let mut o = Json::Obj(Vec::new());
    for (k, v) in fields {
        o.set(k, v);
    }
    o
}

macro_rules! from_int {
    ($($t:ty)*) => {$(
        impl From<$t> for Json {
            fn from(v: $t) -> Json {
                Json::Int(v as i64)
            }
        }
    )*};
}
from_int!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);

impl From<f64> for Json {
    fn from(v: f64) -> Json {
        Json::Float(v)
    }
}

impl From<bool> for Json {
    fn from(v: bool) -> Json {
        Json::Bool(v)
    }
}

impl From<&str> for Json {
    fn from(v: &str) -> Json {
        Json::Str(v.to_string())
    }
}

impl From<String> for Json {
    fn from(v: String) -> Json {
        Json::Str(v)
    }
}

impl From<&String> for Json {
    fn from(v: &String) -> Json {
        Json::Str(v.clone())
    }
}

/// `get`.
impl std::ops::Index<&str> for Json {
    type Output = Json;
    fn index(&self, key: &str) -> &Json {
        self.get(key)
    }
}

/// `items()[i]`.
impl std::ops::Index<usize> for Json {
    type Output = Json;
    fn index(&self, i: usize) -> &Json {
        &self.items()[i]
    }
}

/// Compact: no whitespace.
impl std::fmt::Display for Json {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serde_json::to_string(self).map_err(|_| std::fmt::Error)?)
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Json::Null => s.serialize_unit(),
            Json::Bool(b) => s.serialize_bool(*b),
            Json::Int(n) => s.serialize_i64(*n),
            Json::Float(x) => s.serialize_f64(*x),
            Json::Str(t) => s.serialize_str(t),
            Json::Arr(a) => {
                let mut q = s.serialize_seq(Some(a.len()))?;
                for v in a {
                    q.serialize_element(v)?;
                }
                q.end()
            }
            Json::Obj(f) => {
                let mut m = s.serialize_map(Some(f.len()))?;
                for (k, v) in f {
                    m.serialize_entry(k, v)?;
                }
                m.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Json, D::Error> {
        d.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
        Ok(Json::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
        Ok(Json::Int(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
        Ok(i64::try_from(v).map(Json::Int).unwrap_or(Json::Float(v as f64)))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
        Ok(Json::Float(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<Json, E> {
        Ok(Json::Str(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<Json, E> {
        Ok(Json::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(v) = a.next_element()? {
            items.push(v);
        }
        Ok(Json::Arr(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Json, A::Error> {
        let mut o = Json::Obj(Vec::new());
        while let Some((k, v)) = a.next_entry::<String, Json>()? {
            o.set(&k, v);
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_kinds() {
        let j =
            Json::parse(r#"{"z":1,"a":[true,null,2.5,"s\n"],"m":{"y":-3,"x":18446744073709551615},"z":4}"#).unwrap();
        assert_eq!(j.pairs().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["z", "a", "m"]);
        assert_eq!(j.get("z").get_int(), 4);
        assert_eq!(j.get("a").items()[3].get_str(), "s\n");
        assert_eq!(j.get("m").get("y").get_i64(), -3);
        assert!(!j.get("m").get("x").is_int());
        assert!(!j.has_key("nope"));
        assert_eq!(j.to_string(), r#"{"z":4,"a":[true,null,2.5,"s\n"],"m":{"y":-3,"x":1.8446744073709552e+19}}"#);
        let o = obj(vec![("b", 1u8.into()), ("a", "x".into()), ("f", 0.1.into())]);
        assert_eq!(o.to_string(), r#"{"b":1,"a":"x","f":0.1}"#);
    }
}
