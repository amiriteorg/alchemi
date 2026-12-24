//! When a build has some code, as its `cfg` attributes say.
use alchemi_core::heap::Heap;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum When {
    Feature(String),
    /// What the target or the kind of build decides, such as `test`.
    Other(String),
    All(Vec<When>),
    Any(Vec<When>),
    Not(Box<When>),
}

impl Heap for When {
    fn heap(&self) -> usize {
        match self {
            Self::Feature(name) | Self::Other(name) => name.heap(),
            Self::All(list) | Self::Any(list) => list.heap(),
            Self::Not(inner) => size_of::<Self>() + inner.heap(),
        }
    }
}

/// No real condition is as long.
const PARTS: usize = 256;

struct Reader<'a> {
    rest: &'a str,
    parts: usize,
}

impl When {
    pub const ALWAYS: Self = Self::All(Vec::new());

    /// Read `all(unix, feature = "a")`. `None` if this is no condition.
    pub fn read(text: &str) -> Option<Self> {
        let (when, rest) = Self::first(text)?;
        rest.trim_start_matches(',')
            .trim()
            .is_empty()
            .then_some(when)
    }

    /// Read a condition and return what comes after it.
    pub fn first(text: &str) -> Option<(Self, &str)> {
        let mut reader = Reader {
            rest: text,
            parts: 0,
        };
        let when = reader.condition()?;
        reader.space();
        Some((when, reader.rest))
    }

    /// Whether it holds if `on` tells so for each name in it. `None` if that
    /// depends on a name without an answer.
    pub fn holds(&self, on: &impl Fn(&Self) -> Option<bool>) -> Option<bool> {
        // One of `all` that does not hold settles it, and one of `any` that does.
        let find = |list: &[Self], settles: bool| {
            let mut unknown = false;
            for one in list {
                match one.holds(on) {
                    Some(value) if value == settles => return Some(settles),
                    Some(_) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(!settles)
        };
        match self {
            Self::Feature(_) | Self::Other(_) => on(self),
            Self::All(list) => find(list, false),
            Self::Any(list) => find(list, true),
            Self::Not(inner) => inner.holds(on).map(|value| !value),
        }
    }

    /// Every feature and every other name in it.
    pub fn names<'a>(&'a self, names: &mut Vec<&'a Self>) {
        match self {
            Self::Feature(_) | Self::Other(_) => names.push(self),
            Self::All(list) | Self::Any(list) => list.iter().for_each(|one| one.names(names)),
            Self::Not(inner) => inner.names(names),
        }
    }

    pub fn features(&self) -> BTreeSet<&str> {
        let mut names = Vec::new();
        self.names(&mut names);
        names.into_iter().filter_map(Self::feature).collect()
    }

    pub fn feature(&self) -> Option<&str> {
        match self {
            Self::Feature(name) => Some(name),
            _ => None,
        }
    }

    pub fn test() -> Self {
        Self::Other("test".into())
    }
}

impl<'a> Reader<'a> {
    fn space(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            let after = if let Some(line) = self.rest.strip_prefix("//") {
                line.split_once('\n').map_or("", |(_, rest)| rest)
            } else if let Some(block) = self.rest.strip_prefix("/*") {
                block.split_once("*/").map_or("", |(_, rest)| rest)
            } else {
                return;
            };
            self.rest = after;
        }
    }

    fn take(&mut self, text: &str) -> bool {
        self.space();
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn word(&mut self) -> Option<&'a str> {
        self.space();
        let end = |c: char| !c.is_alphanumeric() && c != '_';
        let (word, rest) = self
            .rest
            .split_at(self.rest.find(end).unwrap_or(self.rest.len()));
        self.rest = rest;
        (!word.is_empty() && word.len() <= 256).then_some(word)
    }

    /// A string without escapes. No feature needs one.
    fn text(&mut self) -> Option<&'a str> {
        self.space();
        let raw = self.rest.strip_prefix('r').unwrap_or(self.rest);
        let marks = raw.len() - raw.trim_start_matches('#').len();
        let close = format!("\"{}", &raw[..marks]);
        let (text, rest) = raw[marks..].strip_prefix('"')?.split_once(close.as_str())?;
        self.rest = rest;
        (!text.contains('\\') && text.len() <= 256).then_some(text)
    }

    fn list(&mut self) -> Option<Vec<When>> {
        let mut list = Vec::new();
        while !self.take(")") {
            list.push(self.condition()?);
            if !self.take(",") {
                return self.take(")").then_some(list);
            }
        }
        Some(list)
    }

    /// The text up to the bracket that closes the open one.
    fn rest_of_list(&mut self) -> Option<&'a str> {
        let mut open = 1;
        let end = self.rest.bytes().position(|byte| {
            match byte {
                b'(' => open += 1,
                b')' => open -= 1,
                _ => {}
            }
            open == 0
        })?;
        let (inside, rest) = self.rest.split_at(end);
        self.rest = &rest[1..];
        Some(inside)
    }

    fn condition(&mut self) -> Option<When> {
        self.parts += 1;
        if self.parts > PARTS {
            return None;
        }
        let word = self.word()?;
        if self.take("(") {
            return Some(match word {
                "all" => When::All(self.list()?),
                "any" => When::Any(self.list()?),
                "not" => {
                    let mut list = self.list()?;
                    let inner = list.pop().filter(|_| list.is_empty())?;
                    When::Not(Box::new(inner))
                }
                _ => {
                    let inside = self.rest_of_list()?;
                    When::Other(format!("{word}({inside})"))
                }
            });
        }
        if self.take("=") {
            let value = self.text()?;
            return Some(if word == "feature" {
                When::Feature(value.to_owned())
            } else {
                When::Other(format!("{word}={value}"))
            });
        }
        Some(match word {
            "true" => When::ALWAYS,
            "false" => When::Any(Vec::new()),
            _ => When::Other(word.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(name: &str) -> When {
        When::Feature(name.into())
    }

    fn other(name: &str) -> When {
        When::Other(name.into())
    }

    #[test]
    fn a_condition_is_read_as_the_compiler_reads_it() {
        for (text, when) in [
            ("test", other("test")),
            (r#"feature = "a-b""#, feature("a-b")),
            (r##"feature=r#"a"#"##, feature("a")),
            (r#"target_os = "linux""#, other("target_os=linux")),
            ("all()", When::ALWAYS),
            ("true", When::ALWAYS),
            ("false", When::Any(vec![])),
            ("not(unix,)", When::Not(Box::new(other("unix")))),
            (
                "any( /* a */ unix, // b\n feature = \"c\" , )",
                When::Any(vec![other("unix"), feature("c")]),
            ),
            (
                r#"target(os = "linux", vendor = "x")"#,
                other(r#"target(os = "linux", vendor = "x")"#),
            ),
        ] {
            assert_eq!(When::read(text), Some(when), "{text}");
        }
        for text in [
            "",
            "all(",
            "not()",
            "not(a, b)",
            "a b",
            "feature = a",
            "feature = \"a",
            r#"feature = "a\u{62}""#,
            "= \"a\"",
        ] {
            assert_eq!(When::read(text), None, "{text}");
        }
        let (first, rest) = When::first("unix, derive(a::B), c(d)").unwrap();
        assert_eq!((first, rest), (other("unix"), ", derive(a::B), c(d)"));
    }

    #[test]
    fn no_condition_takes_long_to_read() {
        let deep = format!("{}a{}", "not(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(When::read(&deep), None);
        assert_eq!(When::read(&format!("all({})", "a,".repeat(100_000))), None);
    }

    #[test]
    fn a_condition_holds_with_the_names_that_are_on() {
        let when = When::read(r#"all(any(unix, feature = "a"), not(feature = "b"))"#).unwrap();
        // Nobody knows the names after a question mark.
        let with = |on: &[&str]| {
            when.holds(&|name| match name {
                When::Feature(name) | When::Other(name) => {
                    let unknown = on.contains(&format!("{name}?").as_str());
                    (!unknown).then(|| on.contains(&name.as_str()))
                }
                _ => unreachable!(),
            })
        };
        assert_eq!(with(&["unix"]), Some(true));
        assert_eq!(with(&["a"]), Some(true));
        assert_eq!(with(&["a", "unix?"]), Some(true));
        assert_eq!(with(&["unix?"]), None);
        assert_eq!(with(&[]), Some(false));
        assert_eq!(with(&["b?"]), Some(false));
        assert_eq!(with(&["a", "b?"]), None);
        assert_eq!(with(&["unix?", "b"]), Some(false));
        assert_eq!(when.features(), BTreeSet::from(["a", "b"]));
    }
}
