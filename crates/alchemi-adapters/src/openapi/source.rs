//! Parse once, refusing duplicate object keys (including payload fields) and
//! recording the source line of each operation without exporting route names.
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap, io::Read};

pub(super) type Lines = BTreeMap<String, BTreeMap<String, usize>>;

struct Source<'a> {
    bytes: &'a [u8],
    line: &'a Cell<usize>,
}
impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.bytes.read(buf)?;
        for &b in &buf[..n] {
            if b == b'\n' {
                self.line.set(self.line.get() + 1);
            }
        }
        Ok(n)
    }
}

enum Level<'a> {
    Root,
    Paths,
    Path(&'a str),
    Other,
}

struct Reader<'a> {
    line: &'a Cell<usize>,
    lines: &'a mut Lines,
    level: Level<'a>,
}

impl<'de> DeserializeSeed<'de> for Reader<'_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Reader<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = vec![];
        while let Some(v) = seq.next_element_seed(Reader {
            line: self.line,
            lines: self.lines,
            level: Level::Other,
        })? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut obj = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if obj.contains_key(&key) {
                return Err(serde::de::Error::custom("duplicate JSON key"));
            }
            let level = match self.level {
                Level::Root if key == "paths" => Level::Paths,
                Level::Paths if key.starts_with('/') => {
                    self.lines.insert(key.clone(), BTreeMap::new());
                    Level::Path(&key)
                }
                Level::Path(path) => {
                    self.lines
                        .get_mut(path)
                        .expect("path entered")
                        .insert(key.clone(), self.line.get());
                    Level::Other
                }
                _ => Level::Other,
            };
            let value = map.next_value_seed(Reader {
                line: self.line,
                lines: self.lines,
                level,
            })?;
            obj.insert(key, value);
        }
        Ok(Value::Object(obj))
    }
}

pub(super) fn parse(text: &str) -> serde_json::Result<(Value, Lines)> {
    let line = Cell::new(1);
    let mut lines = Lines::new();
    let mut d = serde_json::Deserializer::from_reader(Source {
        bytes: text.as_bytes(),
        line: &line,
    });
    let value = Reader {
        line: &line,
        lines: &mut lines,
        level: Level::Root,
    }
    .deserialize(&mut d)?;
    d.end()?;
    Ok((value, lines))
}
