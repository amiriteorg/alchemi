//! Parse a small data language for examples. No snippet is compiled or evaluated.
use alchemi_core::audit::{Case, ErrorClass, Runtime};
use serde_json::{Map, Value};

pub struct Block {
    pub line: usize,
    pub runtime: Runtime,
    /// Either account for the entire block, or identify its first unsupported line.
    pub cases: Result<Cases, usize>,
}

fn language(info: &str) -> Option<Runtime> {
    match info
        .split_whitespace()
        .next()?
        .to_ascii_lowercase()
        .as_str()
    {
        "js" | "javascript" | "ts" | "typescript" | "mjs" | "cjs" => Some(Runtime::Node),
        "py" | "python" | "python3" | "pycon" => Some(Runtime::Python),
        _ => None,
    }
}

pub fn extract(text: &str) -> anyhow::Result<Vec<Block>> {
    Ok(document(text, false)?
        .into_iter()
        .filter_map(|e| e.block)
        .collect())
}

/// Entries preserve source order. A bare promise and a standalone example
/// each own a requirement, even when their wording or export names match.
pub struct Entry<'a> {
    pub promise: Option<(usize, &'a str)>,
    pub block: Option<Block>,
}

pub fn feature_heading(name: &str) -> bool {
    matches!(
        name.trim()
            .trim_end_matches(':')
            .to_ascii_lowercase()
            .as_str(),
        "acceptance criteria"
            | "requirements"
            | "features"
            | "user stories"
            | "functional requirements"
            | "core features"
    )
}

fn bullet(s: &str) -> Option<(usize, &str)> {
    let tail = match s.as_bytes().first()? {
        b'-' | b'*' | b'+' => &s[1..],
        b'0'..=b'9' => s
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(['.', ')'])?,
        _ => return None,
    };
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    let body = tail.trim_start();
    let title = ["[x]", "[X]", "[ ]"]
        .iter()
        .find_map(|p| {
            body.strip_prefix(p)
                .filter(|t| t.is_empty() || t.starts_with(char::is_whitespace))
        })
        .unwrap_or(body)
        .trim();
    Some((s.len() - body.len(), title))
}

pub fn document(text: &str, promises: bool) -> anyhow::Result<Vec<Entry<'_>>> {
    let mut entries: Vec<Entry<'_>> = vec![];
    let mut lines = text.lines().enumerate().map(|(i, s)| (i + 1, s));
    let mut section = None;
    let mut pending = None;
    let mut count = 0;
    while let Some((line, raw)) = lines.next() {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        let attach = pending.take().is_some_and(|min| indent >= min);
        if promises {
            let name = s.trim_start_matches('#');
            let depth = s.len() - name.len();
            if (1..=6).contains(&depth)
                && (name.is_empty() || name.starts_with(char::is_whitespace))
            {
                if section.is_some_and(|level| depth <= level) {
                    section = None;
                }
                if section.is_none() && feature_heading(name.trim_end_matches('#')) {
                    section = Some(depth);
                }
                continue;
            }
            if section.is_some()
                && let Some((width, title)) = bullet(s)
            {
                anyhow::ensure!(!title.is_empty(), "empty promise at line {line}");
                anyhow::ensure!(
                    entries.len() < 100,
                    "limit of 100 documentation entries exceeded"
                );
                entries.push(Entry {
                    promise: Some((line, title)),
                    block: None,
                });
                pending = Some(indent + width);
                continue;
            }
        }
        let Some(marker @ ('~' | '`')) = s.chars().next() else {
            continue;
        };
        let info = s.trim_start_matches(marker);
        let width = s.len() - info.len();
        if width < 3 {
            continue;
        }
        let runtime = language(info);
        let mut closed = false;
        let mut body = Vec::new();
        for (n, row) in lines.by_ref() {
            let row = row.trim();
            if row.len() >= width && row.trim_start_matches(marker).is_empty() {
                closed = true;
                break;
            }
            if runtime.is_some() && !row.is_empty() {
                anyhow::ensure!(
                    row.len() <= 16384 && body.len() < 512,
                    "example block exceeds limits at line {n}"
                );
                body.push((n, row));
            }
        }
        anyhow::ensure!(closed, "unclosed Markdown fence at line {line}");
        if let Some(runtime) = runtime {
            let cases = parse(runtime, line, &body);
            if let Ok(items) = &cases {
                count += items.len();
            }
            anyhow::ensure!(count <= 32, "limit of 32 documentation examples exceeded");
            let block = Some(Block {
                line,
                runtime,
                cases,
            });
            if attach {
                entries.last_mut().expect("pending promise").block = block;
            } else {
                anyhow::ensure!(
                    entries.len() < 100,
                    "limit of 100 documentation entries exceeded"
                );
                entries.push(Entry {
                    promise: None,
                    block,
                });
            }
        }
    }
    if promises {
        anyhow::ensure!(
            entries.iter().any(|e| e.promise.is_some()),
            "no promise bullets under a supported feature heading"
        );
    }
    anyhow::ensure!(
        !entries.is_empty(),
        "no JavaScript, TypeScript or Python example fences found"
    );
    Ok(entries)
}

fn identifier(s: &str, python: bool) -> bool {
    (1..=128).contains(&s.len())
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || (!python && c == b'$'))
}

fn binding(s: &str, python: bool) -> Option<(String, &str)> {
    if python {
        let mut words = s.split_whitespace();
        let ("from", module, "import", export, None) = (
            words.next()?,
            words.next()?,
            words.next()?,
            words.next()?,
            words.next(),
        ) else {
            return None;
        };
        if module.len() > 4093
            || !module.split('.').all(|p| identifier(p, true))
            || !identifier(export, true)
        {
            return None;
        }
        return Some((format!("{}.py", module.replace('.', "/")), export));
    }
    let rest = s.strip_prefix("import")?.trim_start().strip_prefix('{')?;
    let (export, rest) = rest.split_once('}')?;
    let export = export.trim();
    let mut data = Data {
        rest: rest.trim_start().strip_prefix("from")?.trim_start(),
        python: false,
    };
    let path = data.string()?;
    let module = path.strip_prefix("./")?;
    data.take(";");
    if !data.rest.is_empty()
        || !identifier(export, false)
        || module.len() > 4096
        || !module.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
        || !matches!(
            module.rsplit('.').next()?,
            "js" | "ts" | "mjs" | "cjs" | "mts" | "cts"
        )
    {
        return None;
    }
    Some((module.into(), export))
}

type Cases = Vec<(usize, Case<Value>)>;

fn parse(runtime: Runtime, line: usize, body: &[(usize, &str)]) -> Result<Cases, usize> {
    let py = runtime == Runtime::Python;
    let mut rows = body
        .iter()
        .copied()
        .filter(|(_, s)| !s.starts_with(if py { "#" } else { "//" }));
    let (mut n, mut first) = rows.next().ok_or(line)?;
    if !py
        && matches!(
            first.trim_end_matches(';'),
            "import assert from \"node:assert/strict\"" | "import assert from 'node:assert/strict'"
        )
    {
        (n, first) = rows.next().ok_or(n)?;
    }
    let repl = py && first.starts_with(">>> ");
    if repl {
        first = &first[4..];
    }
    let (module, export) = binding(first, py).ok_or(n)?;
    let mut result = vec![];
    while let Some((n, s)) = rows.next() {
        if result.len() >= 32 {
            return Err(n);
        }
        let mut data = Data {
            rest: s,
            python: py,
        };
        let identity = !py && (data.take("assert.equal(") || data.take("assert.strictEqual("));
        let assertion = if repl {
            if !data.take(">>> ") {
                return Err(n);
            }
            false
        } else if py {
            data.take("assert ")
        } else {
            identity || data.take("assert.deepEqual(") || data.take("assert.deepStrictEqual(")
        };
        let log = !py && !assertion && data.take("console.log(");
        if !data.take(export) || !data.take("(") {
            return Err(n);
        }
        let args = data.values(")", 0).ok_or(n)?;
        if log && !data.take(")") {
            return Err(n);
        }
        let mut expected_line = n;
        if repl {
            if !data.rest.is_empty() {
                return Err(n);
            }
            (expected_line, data.rest) = rows.next().ok_or(n)?;
        } else if assertion {
            if !data.take(if py { "==" } else { "," }) {
                return Err(n);
            }
        } else {
            data.take(";");
            if !data.take(if py { "#" } else { "//" }) || !data.take("=>") {
                return Err(n);
            }
        }
        let (expect, expect_error) =
            if !assertion && !log && !repl && data.take(if py { "raises " } else { "throws " }) {
                let error = ErrorClass::parse(data.rest).ok_or(n)?;
                if !error.supported(runtime) {
                    return Err(n);
                }
                data.rest = "";
                (None, Some(error))
            } else {
                (Some(data.value(0).ok_or(expected_line)?), None)
            };
        // JSON structural comparison cannot establish JavaScript reference identity.
        if identity
            && expect
                .as_ref()
                .is_some_and(|v| v.is_object() || v.is_array())
        {
            return Err(n);
        }
        if !py && assertion && !data.take(")") {
            return Err(n);
        }
        if !repl {
            data.take(";");
        }
        if !data.rest.is_empty() {
            return Err(expected_line);
        }
        result.push((
            n,
            Case {
                module: module.clone(),
                export: export.into(),
                args,
                expect,
                expect_error,
                preserve_args: false,
                max_median_ms: None,
                scaling: None,
            },
        ));
    }
    if result.is_empty() {
        return Err(n);
    }
    Ok(result)
}

// A bounded literal reader handles both languages without replacing tokens inside strings.
struct Data<'a> {
    rest: &'a str,
    python: bool,
}
impl Data<'_> {
    fn take(&mut self, token: &str) -> bool {
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest.trim_start();
            return true;
        }
        false
    }

    fn string(&mut self) -> Option<String> {
        if let Some(rest) = self.rest.strip_prefix('\'') {
            let (s, rest) = rest.split_once('\'')?;
            if s.contains('\\') || s.chars().any(char::is_control) {
                return None;
            }
            self.rest = rest.trim_start();
            return Some(s.into());
        }
        let mut stream = serde_json::Deserializer::from_str(self.rest).into_iter::<String>();
        let value = stream.next()?.ok()?;
        self.rest = self.rest[stream.byte_offset()..].trim_start();
        Some(value)
    }

    fn values(&mut self, end: &str, depth: usize) -> Option<Vec<Value>> {
        let mut values = vec![];
        while !self.take(end) {
            values.push(self.value(depth + 1)?);
            if self.take(end) {
                break;
            }
            if !self.take(",") {
                return None;
            }
        }
        Some(values)
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > 32 {
            return None;
        }
        if self.take("[") {
            return self.values("]", depth).map(Value::Array);
        }
        if self.take("{") {
            let mut object = Map::new();
            while !self.take("}") {
                let key = self.string()?;
                if !self.take(":")
                    || (!self.python && key == "__proto__")
                    || object.insert(key, self.value(depth + 1)?).is_some()
                {
                    return None;
                }
                if self.take("}") {
                    break;
                }
                if !self.take(",") {
                    return None;
                }
            }
            return Some(Value::Object(object));
        }
        if self.rest.starts_with(['\'', '"']) {
            return self.string().map(Value::String);
        }
        let end = self
            .rest
            .find(|c: char| c.is_whitespace() || ",)]};".contains(c))
            .unwrap_or(self.rest.len());
        let (token, rest) = self.rest.split_at(end);
        let value = match (self.python, token) {
            (true, "True") | (false, "true") => Value::Bool(true),
            (true, "False") | (false, "false") => Value::Bool(false),
            (true, "None") | (false, "null") => Value::Null,
            _ => {
                let number: serde_json::Number = serde_json::from_str(token).ok()?;
                if (!self.python && number.as_f64()?.abs() >= 9007199254740992.0)
                    || (number.is_f64() && !token.contains(['.', 'e', 'E']) && token != "-0")
                {
                    return None;
                }
                Value::Number(number)
            }
        };
        self.rest = rest.trim_start();
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn converts_documented_calls_without_interpreting_strings() {
        let blocks = extract(
            r#"~~~~TypeScript title="examples"
import assert from "node:assert/strict";
import {format} from './src/dates.ts'
assert.deepStrictEqual(format({"k":[false, "=>",null]}, -1.5), ["a", "b"]);
console.log(format('a) // => b')); // => true
~~~~
~~~js
import {f} from "./f.cjs"
f(); // => "quote\""
~~~"#,
        )
        .unwrap();
        let calls = blocks[0].cases.as_ref().unwrap();
        assert_eq!(calls[0].1.module, "src/dates.ts");
        assert_eq!(
            calls[0].1.args,
            vec![json!({"k":[false,"=>",null]}), json!(-1.5)]
        );
        assert_eq!(calls[0].1.expect, Some(json!(["a", "b"])));
        assert_eq!(calls[1].1.args, vec![json!("a) // => b")]);
        assert_eq!(
            blocks[1].cases.as_ref().unwrap()[0].1.expect,
            Some(json!("quote\""))
        );
    }

    #[test]
    fn supports_python_assertions_and_prompt_pairs() {
        let blocks=extract("~~~py\nfrom cart import price\nassert price(False, {'a': None}) == True\nprice(1) # => 'True'\n~~~\n~~~pycon\n>>> from shop.cart import price\n>>> price('None')\n{'paid': True}\n~~~").unwrap();
        let calls = blocks[0].cases.as_ref().unwrap();
        assert_eq!(calls[0].1.args, vec![json!(false), json!({"a":null})]);
        assert_eq!(calls[0].1.expect, Some(json!(true)));
        assert_eq!(calls[1].1.expect, Some(json!("True")));
        let (n, c) = &blocks[1].cases.as_ref().unwrap()[0];
        assert_eq!(*n, 8);
        assert_eq!(c.module, "shop/cart.py");
        assert_eq!(c.args, vec![json!("None")]);
        assert_eq!(c.expect, Some(json!({"paid":true})));
    }

    #[test]
    fn unrecognized_expressions_never_become_partial_examples() {
        for s in [
            "f(1)",
            "f(g()) // => 0",
            "assert.strictEqual(f(1), [1])",
            "f(1) // => 2 + 3",
            "f(null); exit() // => 0",
            "assert.equal(f(), 1); other()",
            "f(9007199254740993) // => 0",
            "f({'a':1,'a':2}) // => false",
            "f(None) // => 0",
            "f([1,,2]) // => true",
            "f('secret') // => process.env.VALUE",
            "f(1) // => null // => true",
        ] {
            let text = format!("~~~js\nimport {{ f }} from './a.js'\nf(0) // => 1\n{s}\n~~~");
            assert!(matches!(extract(&text).unwrap()[0].cases, Err(4)), "{s}");
        }
        let nested = "[".repeat(5000);
        let text = format!("~~~js\nimport {{ f }} from './a.js'\nf({nested}) // => null\n~~~");
        assert!(extract(&text).unwrap()[0].cases.is_err());
    }

    #[test]
    fn fences_and_imports_have_strict_boundaries() {
        assert!(extract("~~~~md\n~~~js\n~~~\n~~~~").is_err());
        assert!(extract("~~~js\n~~~js").is_err());
        assert!(
            extract("~~~pycon\n>>> from a import f\n>>> f(1)\n~~~").unwrap()[0]
                .cases
                .is_err()
        );
        for path in [
            "../a.js",
            "./../a.js",
            "./a.js?t",
            "./.hidden/a.js",
            "library",
            "/tmp/a.js",
            "./bad.txt",
        ] {
            let text = format!("~~~js\nimport {{f}} from '{path}'\nf(1) // => 2\n~~~");
            assert!(matches!(extract(&text).unwrap()[0].cases, Err(2)));
        }
        let text = "~~~js\nimport {f} from './a.js'\nf(1) // => 2\n~~~\n".repeat(33);
        assert!(extract(&text).is_err());
    }
}
