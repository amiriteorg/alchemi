//! Modules that code loads without an import statement, as far as the code
//! shows their names.
use super::{Reader, bare, called, text};
use crate::{callee, python::file_imports, review::specifier, sites, visit};
use std::collections::BTreeSet;
use tree_sitter::Node;

/// How much of such a name the code shows.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Load {
    /// All of it.
    Named(String),
    /// Only how it starts. The rest is there when the code runs.
    Starts(String),
    /// Nothing.
    Any,
}

/// Functions of Python that load a module by its name, and those that take the
/// path of its file.
const BY_NAME: [&str; 3] = ["import_module", "__import__", "run_module"];
const BY_PATH: [&str; 2] = ["spec_from_file_location", "run_path"];

/// Could this code load a module in such a way? For most files the text alone
/// shows that it doesn't.
fn may_load(file: &str, source: &str) -> bool {
    if file.ends_with(".py") {
        let mut names = BY_NAME.iter().chain(&BY_PATH);
        return names.any(|name| source.contains(name));
    }
    // A string and nothing else.
    let plain = |list: &str| {
        let quote = list.chars().next().filter(|c| matches!(c, '"' | '\''));
        let end = quote.and_then(|quote| list[1..].split_once(quote));
        end.is_some_and(|(_, rest)| rest.trim_start().starts_with([')', ',']))
    };
    let computed = |word: &str| {
        source.match_indices(word).any(|(n, _)| {
            let rest = source[n + word.len()..].trim_start();
            let list = rest.strip_prefix('(').map(str::trim_start);
            list.is_some_and(|list| !plain(list))
        })
    };
    let more = ["import.meta.glob", "import.meta.url", "require.context"];
    more.iter().any(|name| source.contains(name)) || computed("import") || computed("require")
}

/// Is this the package that the code itself is in?
fn own_package(node: Node, source: &str) -> bool {
    let name = text(node, source).trim_matches(['{', '}']);
    matches!(name, "__name__" | "__package__")
}

fn shown(name: Node, source: &str) -> Load {
    let (mut next, mut whole) = (Some(name), true);
    // Go down to the first piece.
    for _ in 0..32 {
        let Some(piece) = next.map(bare) else { break };
        let field = |name| piece.child_by_field_name(name);
        next = match piece.kind() {
            "string" | "template_string" => return literal(piece, whole, source),
            "binary_expression" | "binary_operator" => {
                whole = false;
                let own = |left: &Node| own_package(*left, source);
                field("left").filter(|left| !own(left)).or(field("right"))
            }
            // "app.{}".format(name)
            "call" if called(piece, source) == Some("format") => {
                field("function").and_then(|name| name.child_by_field_name("object"))
            }
            // new URL("./a.js", import.meta.url).href
            "member_expression" => field("object"),
            "new_expression" => address(piece, source),
            _ => None,
        };
    }
    Load::Any
}

fn literal(string: Node, mut whole: bool, source: &str) -> Load {
    let mut name = "";
    let mut cursor = string.walk();
    for part in string.named_children(&mut cursor) {
        match part.kind() {
            "string_start" | "string_end" => {}
            // A name in the same package can start with a dot instead.
            "interpolation" if name.is_empty() && own_package(part, source) => {}
            "string_fragment" | "string_content" if name.is_empty() => name = text(part, source),
            _ => {
                whole = false;
                break;
            }
        }
    }
    let pattern = name.find(['%', '{', '*', '?', '[', '(']);
    let name = name[..pattern.unwrap_or(name.len())].to_owned();
    match (name.len(), whole && pattern.is_none()) {
        (1..=1024, true) => Load::Named(name),
        (1..=1024, false) => Load::Starts(name),
        _ => Load::Any,
    }
}

fn arguments<'t>(call: Node<'t>) -> Vec<Node<'t>> {
    let Some(list) = call.child_by_field_name("arguments") else {
        return vec![];
    };
    let mut cursor = list.walk();
    let given = list.named_children(&mut cursor);
    given.filter(|n| !n.is_extra()).collect()
}

/// The path in new URL(path, import.meta.url), which starts at this file.
fn address<'t>(new: Node<'t>, source: &str) -> Option<Node<'t>> {
    let class = new.child_by_field_name("constructor")?;
    let given = arguments(new);
    let here = given.get(1).map(|base| text(*base, source));
    (text(class, source) == "URL" && here == Some("import.meta.url")).then(|| given[0])
}

/// The names that stand for the address of a module, as in
/// import page from "./page.js?url". The import shows where that is.
fn addresses<'a>(root: Node, source: &'a str) -> BTreeSet<&'a str> {
    let mut cursor = root.walk();
    let imports = root.named_children(&mut cursor);
    let names = imports.filter_map(|statement| {
        let (_, query) = specifier(statement, source)?.split_once('?')?;
        let clause = statement.named_child(0)?;
        let name = clause.named_child(0).map(|name| text(name, source));
        name.filter(|_| query.ends_with("url"))
    });
    names.collect()
}

/// What a script loads at this point.
fn script(node: Node, known: &BTreeSet<&str>, source: &str) -> Vec<Load> {
    // A worker or a program, or something else to read.
    if node.kind() == "new_expression" {
        let path = address(node, source).map(|path| shown(path, source));
        let whole = path.filter(|path| matches!(path, Load::Named(_)));
        return whole.into_iter().collect();
    }
    let function = callee(node).map(|name| text(name, source));
    let names = arguments(node);
    let Some(first) = names.first().map(|name| bare(*name)) else {
        return vec![];
    };
    match function {
        Some("import" | "require")
            if specifier(node, source).is_none() && !known.contains(text(first, source)) =>
        {
            vec![shown(first, source)]
        }
        Some("require.context") => match shown(first, source) {
            Load::Named(folder) => vec![Load::Starts(folder)],
            other => vec![other],
        },
        Some("import.meta.glob") => {
            let mut cursor = first.walk();
            let list = first.named_children(&mut cursor);
            let patterns = if first.kind() == "array" {
                list.collect()
            } else {
                vec![first]
            };
            // Some of them only say what to leave out.
            let out = |name: &Load| matches!(name, Load::Named(n) | Load::Starts(n) if n.starts_with('!'));
            let names = patterns.into_iter().map(|name| shown(name, source));
            names.filter(|name| !out(name)).collect()
        }
        _ => vec![],
    }
}

fn python(call: Node, source: &str) -> Option<Load> {
    let function = called(call, source)?;
    let named = BY_NAME.contains(&function);
    if !named && !BY_PATH.contains(&function) {
        return None;
    }
    let first = arguments(call).into_iter().next()?;
    Some(if named {
        shown(first, source)
    } else {
        Load::Any
    })
}

impl Reader {
    /// What this code loads without an import statement. `None` means that
    /// this file cannot be read.
    pub fn loads(&mut self, file: &str, source: &str) -> Option<BTreeSet<Load>> {
        let mut out = BTreeSet::new();
        if !may_load(file, source) {
            return Some(out);
        }
        let tree = sites::parse(&mut self.0, file, source)?;
        let root = tree.root_node();
        if file.ends_with(".py") {
            // The review follows these paths itself.
            let known = file_imports(root, source, &mut (64 * 1024)).files;
            let known: BTreeSet<_> = known.into_iter().map(|(_, line)| line).collect();
            visit(root, |node| {
                let line = node.start_position().row + 1;
                if node.kind() == "call" && !known.contains(&line) {
                    out.extend(python(node, source));
                }
            });
        } else {
            let known = addresses(root, source);
            visit(root, |node| {
                if matches!(node.kind(), "call_expression" | "new_expression") {
                    out.extend(script(node, &known, source));
                }
            });
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_shows_how_much_it_knows_about_what_it_loads() {
        let loads = |file: &str, source: &str| {
            let loads = Reader::default().loads(file, source).unwrap();
            let loads = loads.into_iter().map(|load| match load {
                Load::Named(name) => name,
                Load::Starts(name) => name + "…",
                Load::Any => "any".to_owned(),
            });
            loads.collect::<Vec<_>>().join(" ")
        };
        for (source, found) in [
            ("import(`./lang/${name}.js`);", "./lang/…"),
            (
                "import(/* @vite-ignore */ `./lang/${name}.js`);",
                "./lang/…",
            ),
            ("import(`./lang/en-${name}.js`);", "./lang/en-…"),
            ("import('./lang/' + name);", "./lang/…"),
            ("import('./lang/' + name + '.js');", "./lang/…"),
            ("import(('./lang/' + name) as string);", "./lang/…"),
            ("require('./lang/' + name);", "./lang/…"),
            ("import(`${folder}/a.js`);", "any"),
            ("import(name);", "any"),
            ("import(`${name}`);", "any"),
            ("require(join(folder, name));", "any"),
            (
                "import(new URL(`./lang/${name}.js`, import.meta.url).href);",
                "./lang/…",
            ),
            ("import(new URL(name, import.meta.url).href);", "any"),
            ("import(pathToFileURL(name).href);", "any"),
            ("import.meta.glob('./pages/*.tsx');", "./pages/…"),
            (
                "import.meta.glob<Page>(['./a/**', '!./a/b.ts', './c.ts'], { eager: true });",
                "./c.ts ./a/…",
            ),
            ("require.context('./pages', true, /tsx$/);", "./pages…"),
            ("new Worker(new URL('./a.ts', import.meta.url));", "./a.ts"),
            ("new URL('./a.ts', base); new URL('./a.ts');", ""),
            (
                "import.meta.url; new URL('./a.ts', base); new Page('./b.ts', import.meta.url);",
                "",
            ),
            ("new URL(name, import.meta.url);", ""),
            ("new URL(`./${name}`, import.meta.url);", ""),
            (
                "import './a'; import('./a'); require('./a'); import(`./a`);",
                "",
            ),
            ("import.meta.env.MODE; import.meta.url;", ""),
            ("important(name); required (name);", ""),
            ("import a from './a?url'; import(a);", ""),
            (
                "import a from 'a/b?worker&url'; import(/* @vite-ignore */ a as string);",
                "",
            ),
            ("import a from './a?raw'; import(a);", "any"),
            ("import a from './a?url'; import(b);", "any"),
        ] {
            assert_eq!(loads("a.ts", source), found, "{source}");
        }
        for (source, found) in [
            ("importlib.import_module(f\".{name}\", __name__)", ".…"),
            ("import_module(f\"{__name__}.{name}\")", ".…"),
            ("import_module(f\"{__name__}.views\")", ".views"),
            (
                "import_module(__package__ + \".views.\" + name)",
                ".views.…",
            ),
            ("import_module(\"app.views.\" + name)", "app.views.…"),
            ("import_module(\"app.%s\" % name)", "app.…"),
            ("import_module(\"app.{}.views\".format(name))", "app.…"),
            ("__import__(f\"app.{name}\", None, None, [\"a\"])", "app.…"),
            ("import_module(\"app.views\")", "app.views"),
            ("runpy.run_module('app.main')", "app.main"),
            ("import_module(names[name], __name__)", "any"),
            ("import_module(\".\".join(names))", "any"),
            ("import_module(f\"{name}.views\")", "any"),
            ("runpy.run_path('app/main.py')", "any"),
            ("importlib.util.spec_from_file_location(name, path)", "any"),
            ("import_module()", ""),
            ("from importlib import import_module", ""),
            ("import app.views", ""),
        ] {
            assert_eq!(loads("app/a.py", source), found, "{source}");
        }
        // The imports show this one.
        let source = "import importlib.util\nfrom pathlib import Path\nspec = importlib.util.spec_from_file_location(\"b\", Path(__file__).parent / \"b.py\")\nmod = importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\n";
        assert_eq!(loads("app/a.py", source), "");
        // One long sum of names must not take long.
        let long = format!("import(a{});", " + a".repeat(5_000));
        assert_eq!(loads("a.ts", &long), "any");
        assert!(
            Reader::default()
                .loads("a.ts", "import(a; const =")
                .is_none()
        );
        assert!(
            Reader::default()
                .loads("a.ts", "const =")
                .unwrap()
                .is_empty()
        );
    }
}
