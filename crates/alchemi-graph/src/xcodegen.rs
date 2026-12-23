//! Literal unit-test source membership, entirely within the current snapshot.
use saphyr_parser::{Event, Parser};
use std::collections::{BTreeMap, BTreeSet};

type Map = BTreeMap<String, Value>;

enum Value {
    Text(String),
    Map(Map),
    List(Vec<Value>),
}

impl Value {
    fn map(&self) -> Option<&Map> {
        if let Self::Map(m) = self {
            Some(m)
        } else {
            None
        }
    }

    fn text(&self) -> Option<&str> {
        if let Self::Text(s) = self {
            Some(s)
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

fn project(text: &str) -> Option<Map> {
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
    let Value::Map(mut root) = value(&mut rest, 0)? else {
        return None;
    };
    if !rest.is_empty() || root.contains_key("include") || root.get("name")?.text()?.is_empty() {
        return None;
    }
    let Value::Map(targets) = root.remove("targets")? else {
        return None;
    };
    (targets.len() <= 256).then_some(targets)
}

fn source(item: &Value) -> Option<&str> {
    let path = match item {
        Value::Text(s) => s.as_str(),
        Value::Map(m) if m.len() == 1 => m.get("path")?.text()?,
        _ => return None,
    };
    let path = path.strip_prefix("./").unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    (path.len() <= 1024
        && !path.contains(['$', '*', '?', '[', ']', '{', '}', ':', '\\'])
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|p| matches!(p, "." | ".." | "")))
    .then_some(path)
}

fn sources(target: &Value) -> Option<Vec<&str>> {
    let m = target.map()?;
    if m.get("type")?.text()? != "bundle.unit-test"
        || m.contains_key("templates")
        || m.keys().any(|key| key.starts_with("sources:"))
        || !matches!(
            m.get("platform")?.text()?,
            "macOS" | "iOS" | "tvOS" | "watchOS" | "visionOS"
        )
    {
        return None;
    }
    let Value::List(items) = m.get("sources")? else {
        return None;
    };
    if items.len() > 256 {
        return None;
    }
    items.iter().map(source).collect()
}

#[derive(Default)]
pub(crate) struct Targets {
    members: BTreeMap<String, Vec<usize>>,
    count: usize,
}
alchemi_core::heap!(Targets { members, count });

impl Targets {
    pub fn owners(&self, file: &str) -> &[usize] {
        self.members.get(file).map_or(&[], Vec::as_slice)
    }

    pub fn add(
        &mut self,
        dir: &str,
        text: &str,
        files: &BTreeMap<String, String>,
        budget: &mut usize,
    ) -> Result<(), &'static str> {
        let Some(targets) = project(text) else {
            return Ok(());
        };
        for paths in targets.values().filter_map(sources) {
            let mut members = BTreeSet::new();
            for path in paths {
                *budget = budget
                    .checked_sub(1)
                    .ok_or("too many XcodeGen source matches")?;
                let full = format!("{dir}{path}");
                if full.ends_with(".swift") && files.contains_key(&full) {
                    members.insert(full);
                    continue;
                }
                let prefix = format!("{full}/");
                for (file, _) in files
                    .range(prefix.clone()..)
                    .take_while(|(p, _)| p.starts_with(&prefix))
                {
                    *budget = budget
                        .checked_sub(1)
                        .ok_or("too many XcodeGen source matches")?;
                    if file.ends_with(".swift") {
                        members.insert(file.clone());
                    }
                }
            }
            for file in members {
                self.members.entry(file).or_default().push(self.count);
            }
            self.count += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
