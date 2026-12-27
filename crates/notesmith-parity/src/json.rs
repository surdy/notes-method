//! JSON as Obsidian's captures use it, which `serde_json::Value` cannot hold: strings with
//! half a surrogate pair, objects whose key order means something, and infinite numbers.

use anyhow::{Context, bail};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::collections::BTreeSet;
use std::fmt;

/// Deeper values are refused, so that a hostile file cannot overflow the stack.
const MAX_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// As JavaScript prints it, which makes `1` and `1.0` the same and keeps `NaN`.
    Number(String),
    Text(Text),
    List(Vec<Json>),
    Object(Vec<(Text, Json)>),
}

/// UTF-8, except that half a surrogate pair is kept as the three bytes it would take (WTF-8).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text(Vec<u8>);

impl Text {
    pub fn from_utf16(units: &[u16]) -> Self {
        let mut bytes = Vec::with_capacity(units.len());
        for char in char::decode_utf16(units.iter().copied()) {
            match char {
                Ok(char) => bytes.extend(char.encode_utf8(&mut [0; 4]).bytes()),
                Err(half) => {
                    let unit = half.unpaired_surrogate();
                    let tail = |bits: u16| 0x80 | (bits & 0x3f) as u8;
                    bytes.extend([0xe0 | (unit >> 12) as u8, tail(unit >> 6), tail(unit)]);
                }
            }
        }
        Self(bytes)
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self(text.as_bytes().to_vec())
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut rest = self.0.as_slice();
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(text) => return f.write_str(text),
                Err(error) => {
                    let (good, bad) = rest.split_at(error.valid_up_to());
                    f.write_str(std::str::from_utf8(good).unwrap_or_default())?;
                    let len = bad.len().min(3);
                    if let [a, b, c] = bad[..len] {
                        let unit = (u32::from(a & 0x0f) << 12)
                            | (u32::from(b & 0x3f) << 6)
                            | u32::from(c & 0x3f);
                        write!(f, "\\u{unit:04x}")?;
                    }
                    rest = &bad[len..];
                }
            }
        }
        Ok(())
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{self}\"")
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(flag) => write!(f, "{flag}"),
            Json::Number(number) => f.write_str(number),
            Json::Text(text) => write!(f, "{text:?}"),
            Json::List(items) => {
                f.write_str("[")?;
                for (index, item) in items.iter().enumerate() {
                    let comma = if index == 0 { "" } else { ", " };
                    write!(f, "{comma}{item}")?;
                }
                f.write_str("]")
            }
            Json::Object(entries) => {
                f.write_str("{")?;
                for (index, (key, value)) in entries.iter().enumerate() {
                    let comma = if index == 0 { "" } else { ", " };
                    write!(f, "{comma}{key}: {value}")?;
                }
                f.write_str("}")
            }
        }
    }
}

impl Json {
    pub fn text(text: impl AsRef<str>) -> Self {
        Json::Text(text.as_ref().into())
    }

    pub fn float(number: f64) -> Self {
        Json::Number(number.to_string())
    }

    /// JavaScript has no integers: one that it would round is not the same number.
    pub fn integer(number: i128) -> Self {
        let float = number as f64;
        if float as i128 == number {
            Json::float(float)
        } else {
            Json::Number(number.to_string())
        }
    }

    pub fn object<const N: usize>(entries: [(&str, Json); N]) -> Self {
        Json::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// A key that an object in here has more than once, which has no meaning in JSON.
    pub fn duplicate_key(&self) -> Option<&Text> {
        match self {
            Json::List(items) => items.iter().find_map(Json::duplicate_key),
            Json::Object(entries) => {
                let mut seen = BTreeSet::new();
                let twice = entries.iter().find(|(key, _)| !seen.insert(key));
                twice
                    .map(|(key, _)| key)
                    .or_else(|| entries.iter().find_map(|(_, value)| value.duplicate_key()))
            }
            _ => None,
        }
    }

    pub fn as_index(&self) -> Option<usize> {
        match self {
            Json::Number(number) => number.parse().ok(),
            _ => None,
        }
    }

    /// An empty list or object. Obsidian leaves out most fields that have nothing in them.
    pub fn is_empty(&self) -> bool {
        match self {
            Json::List(items) => items.is_empty(),
            Json::Object(entries) => entries.is_empty(),
            _ => false,
        }
    }
}

pub fn parse(json: &str) -> anyhow::Result<Json> {
    let raw: &RawValue = serde_json::from_str(json)?;
    let json = value(raw, 0)?;
    if let Some(key) = json.duplicate_key() {
        bail!("the key {key} is there twice");
    }
    Ok(json)
}

// `serde_json` checks the syntax. This walks the values one level at a time, because only
// then can a string be asked for as bytes, the one way it accepts half a surrogate pair.
fn value(raw: &RawValue, depth: usize) -> anyhow::Result<Json> {
    if depth > MAX_DEPTH {
        bail!("nested deeper than {MAX_DEPTH} levels");
    }
    let text = raw.get();
    Ok(match text.as_bytes().first().context("no value")? {
        b'n' => Json::Null,
        b't' => Json::Bool(true),
        b'f' => Json::Bool(false),
        b'"' => Json::Text(serde_json::from_str(text)?),
        b'[' => {
            let items: Vec<&RawValue> = serde_json::from_str(text)?;
            let items = items.into_iter().map(|item| value(item, depth + 1));
            Json::List(items.collect::<anyhow::Result<_>>()?)
        }
        b'{' => {
            let Entries(entries) = serde_json::from_str(text)?;
            let entries = entries
                .into_iter()
                .map(|(key, item)| Ok((key, value(item, depth + 1)?)))
                .collect::<anyhow::Result<Vec<_>>>()?;
            number(&entries).unwrap_or(Json::Object(entries))
        }
        _ => Json::float(text.parse()?),
    })
}

/// How the capture tool writes a number that JSON does not have.
fn number(entries: &[(Text, Json)]) -> Option<Json> {
    let [(key, Json::Text(name))] = entries else {
        return None;
    };
    let numbers = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
    let names = ["Infinity", "-Infinity", "NaN"];
    let index = names.iter().position(|other| name == *other)?;
    (key == "$number").then(|| Json::float(numbers[index]))
}

struct Entries<'a>(Vec<(Text, &'a RawValue)>);

impl<'de> Deserialize<'de> for Entries<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Entries<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Entries(entries))
            }
        }
        deserializer.deserialize_map(InOrder)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = Text;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }

            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Text, E> {
                Ok(Text(bytes.to_vec()))
            }

            fn visit_str<E>(self, text: &str) -> Result<Text, E> {
                Ok(text.into())
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}
