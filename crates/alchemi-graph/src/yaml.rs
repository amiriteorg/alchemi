//! Read one small YAML document as data.
use saphyr_parser::{Event, Parser};
use std::collections::BTreeMap;

pub(crate) type Map = BTreeMap<String, Value>;

pub(crate) enum Value {
    Text(String),
    Map(Map),
    List(Vec<Value>),
}

impl Value {
    pub fn map(&self) -> Option<&Map> {
        if let Self::Map(m) = self {
            Some(m)
        } else {
            None
        }
    }

    pub fn text(&self) -> Option<&str> {
        if let Self::Text(s) = self {
            Some(s)
        } else {
            None
        }
    }

    pub fn list(&self) -> Option<&[Self]> {
        if let Self::List(l) = self {
            Some(l)
        } else {
            None
        }
    }
}

// Read one bounded document. Never expand aliases, tags, merges or duplicate keys.
fn value(events: &mut &[Event<'_>], depth: usize) -> Option<Value> {
    if depth > 32 {
        return None;
    }
    let (first, rest) = events.split_first()?;
    *events = rest;
    match first {
        Event::Scalar(s, _, 0, None) => Some(Value::Text(s.to_string())),
        Event::SequenceStart(0, None) => {
            let mut list = Vec::new();
            while !matches!(events.first()?, Event::SequenceEnd) {
                list.push(value(events, depth + 1)?);
            }
            *events = &events[1..];
            Some(Value::List(list))
        }
        Event::MappingStart(0, None) => {
            let mut map = Map::new();
            while !matches!(events.first()?, Event::MappingEnd) {
                let Event::Scalar(key, _, 0, None) = events.first()? else {
                    return None;
                };
                *events = &events[1..];
                if key == "<<"
                    || map
                        .insert(key.to_string(), value(events, depth + 1)?)
                        .is_some()
                {
                    return None;
                }
            }
            *events = &events[1..];
            Some(Value::Map(map))
        }
        _ => None,
    }
}

/// The document of a file that holds a single map.
pub(crate) fn read(text: &str) -> Option<Map> {
    if text.len() > 256 * 1024 {
        return None;
    }
    let events = Parser::new_from_str(text)
        .take(16_384)
        .map(|r| r.ok().map(|(event, _)| event))
        .collect::<Option<Vec<_>>>()?;
    let [
        Event::StreamStart,
        Event::DocumentStart(_),
        body @ ..,
        Event::DocumentEnd,
        Event::StreamEnd,
    ] = events.as_slice()
    else {
        return None;
    };
    let mut rest = body;
    let Value::Map(root) = value(&mut rest, 0)? else {
        return None;
    };
    rest.is_empty().then_some(root)
}
