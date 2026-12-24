//! What one file shows about work that several parts share: code that only
//! stands in for an implementation, code that does something, and how a test
//! uses the modules it names. Messages are read here and never leave.
mod loads;
pub use loads::Load;

use crate::{
    above, callee, focused::function, python::type_checking, review::specifier, sites, visit,
};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser, Tree};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The code says that it is not implemented.
    Said,
    /// A function that does nothing but fail. It can be meant to.
    Fails,
    /// An abstract method. Its subclasses implement it.
    Abstract,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stub {
    pub line: usize,
    pub kind: Kind,
    /// The class it is in. It is abstract if another class extends it.
    pub class: Option<String>,
}

#[derive(Default, Debug)]
pub struct Shared {
    pub stubs: Vec<Stub>,
    /// Some function does something.
    pub code: bool,
}

/// How a test reaches other modules, besides its imports.
#[derive(Default, PartialEq, Eq, Debug)]
pub struct Uses {
    /// Modules that a mock replaces as a whole.
    pub replaced: Vec<String>,
    /// Modules that it loads in spite of a mock.
    pub actual: Vec<String>,
    /// Words of its strings that can name a file or a module.
    pub names: BTreeSet<String>,
    /// It asks a server. Nobody can tell what that runs.
    pub asks: bool,
}

#[derive(Default)]
pub struct Reader(Parser);

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

/// Does this message say that something is left to write? An application can
/// be about todos and stubs, so those words count only where they lead.
fn says(message: &str) -> bool {
    let words: Vec<_> = message
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect();
    let lower: Vec<_> = words.iter().map(|word| word.to_lowercase()).collect();
    let not = |word: &String| word == "not" || word == "never" || word.ends_with("n't");
    let missing = |(n, word): (usize, &String)| {
        names_a_gap(word)
            || word == "implemented" && lower[n.saturating_sub(3)..n].iter().any(not)
            || word == "implemented" && n > 0 && lower[n - 1] == "be"
    };
    let label = |word: Option<&String>| {
        word.is_some_and(|word| matches!(word.as_str(), "stub" | "placeholder"))
    };
    words.contains(&"TODO")
        || lower == ["todo"]
        || label(lower.first())
        || label(lower.last())
        || lower.iter().enumerate().any(missing)
}

/// NotImplementedError, unimplemented() and NOT_IMPLEMENTED.
fn names_a_gap(name: &str) -> bool {
    let plain: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let plain = plain.to_lowercase();
    plain.contains("notimplemented") || plain.contains("unimplemented")
}

/// Does an error, or the text it comes with, say so? A server can answer 501
/// on purpose.
fn admits(error: Node, source: &str) -> bool {
    let (mut message, mut named, mut status) = (String::new(), false, false);
    visit(error, |node| match node.kind() {
        "string_fragment" | "string_content" => {
            message.push_str(text(node, source));
            message.push(' ');
        }
        "identifier" | "property_identifier" => named |= names_a_gap(text(node, source)),
        "number" | "integer" => status |= text(node, source) == "501",
        _ => {}
    });
    !status && (named || says(&message))
}

/// The last name of what is called, such as "die" in Effect.die().
fn called<'a>(call: Node, source: &'a str) -> Option<&'a str> {
    let name = match call.kind() {
        "call_expression" => callee(call)?,
        "call" => call.child_by_field_name("function")?,
        _ => return None,
    };
    let last = name
        .child_by_field_name("property")
        .or_else(|| name.child_by_field_name("attribute"));
    Some(text(last.unwrap_or(name), source))
}

/// The expression itself, without what is only wrapped around it.
fn bare(mut node: Node) -> Node {
    while matches!(
        node.kind(),
        "await_expression"
            | "yield_expression"
            | "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) && let Some(inner) = node.named_child(0)
    {
        node = inner;
    }
    node
}

fn block(node: Node) -> bool {
    matches!(node.kind(), "statement_block" | "block")
}

/// A docstring, a directive or "void input;", which only pleases a linter.
fn idle(statement: Node, source: &str) -> bool {
    statement.is_extra()
        || statement.kind() == "expression_statement"
            && statement.named_child(0).is_some_and(|n| {
                n.kind() == "string"
                    || n.kind() == "unary_expression" && text(n, source).starts_with("void")
            })
}

/// The one statement of a function that only fails, or that Python leaves
/// empty with "...".
fn failure<'t>(function: Node<'t>, source: &str) -> Option<Node<'t>> {
    let body = function.child_by_field_name("body")?;
    let only = if block(body) {
        let mut cursor = body.walk();
        let mut rest = body
            .named_children(&mut cursor)
            .filter(|n| !idle(*n, source));
        let only = rest.next()?;
        if rest.next().is_some() {
            return None;
        }
        only
    } else {
        body
    };
    if matches!(only.kind(), "throw_statement" | "raise_statement") {
        return Some(only);
    }
    let value = match only.kind() {
        "return_statement" | "expression_statement" => only.named_child(0)?,
        _ => only,
    };
    let fails = |call| {
        matches!(
            called(call, source),
            Some("die" | "dieMessage" | "dieSync" | "reject")
        )
    };
    let value = bare(value);
    (value.kind() == "ellipsis" || fails(value)).then_some(only)
}

/// A helper that makes an error of what it gets, or one that is declared never
/// to return. A placeholder needs neither.
fn helper(function: Node, failure: Node, source: &str) -> bool {
    let kind = function.child_by_field_name("return_type");
    if kind.is_some_and(|kind| {
        let mut words = text(kind, source).split(|c: char| !c.is_alphanumeric());
        words.any(|word| matches!(word, "never" | "Never" | "NoReturn"))
    }) {
        return true;
    }
    let mut given = BTreeSet::new();
    for field in ["parameter", "parameters"] {
        if let Some(list) = function.child_by_field_name(field) {
            visit(list, |node| {
                if node.kind() == "identifier" {
                    given.insert(text(node, source));
                }
            });
        }
    }
    let mut passes = false;
    visit(failure, |node| {
        if node.kind() == "identifier" {
            let argument = node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "arguments" | "argument_list" | "throw_statement"
                )
            });
            passes |= argument || given.contains(text(node, source));
        }
    });
    passes
}

fn callable(node: Node) -> bool {
    function(node) || node.kind() == "function_definition"
}

/// Does this call only wrap the function it gets, such as Effect.fn("a")(b)?
fn wraps(call: Node, arguments: Node, source: &str) -> bool {
    let Some(target) = callee(call) else {
        return false;
    };
    match target.kind() {
        "call_expression" => true,
        "identifier" => arguments.named_child_count() == 1,
        _ => target
            .child_by_field_name("property")
            .is_some_and(|name| matches!(text(name, source), "fn" | "fnUntraced" | "gen")),
    }
}

/// A callback or a helper inside another function. If it only fails, that is a
/// step of working code. A member of an object or a class is no such step.
fn step(root: Node, node: Node, source: &str) -> bool {
    let outer = above(root, node).find(|n| class(*n) || callable(*n));
    if outer.is_none_or(class) || node.kind() == "method_definition" {
        return false;
    }
    let mut around = above(root, node);
    while let Some(parent) = around.next() {
        let passes = match parent.kind() {
            "pair" => return false,
            "parenthesized_expression" | "as_expression" | "satisfies_expression" => true,
            "arguments" => around
                .next()
                .is_some_and(|call| wraps(call, parent, source)),
            _ => false,
        };
        if !passes {
            return true;
        }
    }
    true
}

fn class(node: Node) -> bool {
    matches!(
        node.kind(),
        "class_declaration" | "abstract_class_declaration" | "class" | "class_definition"
    )
}

/// The names of the classes that a class extends.
fn bases<'a>(class: Node, source: &'a str) -> Vec<&'a str> {
    let list = class.child_by_field_name("superclasses").or_else(|| {
        let mut cursor = class.walk();
        class
            .named_children(&mut cursor)
            .find(|n| n.kind() == "class_heritage")
    });
    let mut names = Vec::new();
    let Some(list) = list else { return names };
    visit(list, |node| {
        let name = matches!(node.kind(), "identifier" | "property_identifier");
        let last = node
            .parent()
            .is_none_or(|p| p.child_by_field_name("object") != Some(node));
        if name && last {
            names.push(text(node, source));
        }
    });
    names
}

fn stub(root: Node, node: Node, kind: Kind, source: &str) -> Stub {
    let around: Vec<_> = above(root, node).collect();
    let nearest = |wanted: fn(Node) -> bool| around.iter().copied().find(|n| wanted(*n));
    let owner = nearest(class);
    let function = if callable(node) {
        Some(node)
    } else {
        nearest(callable)
    };
    let decorated = function
        .and_then(|f| f.parent())
        .filter(|p| p.kind() == "decorated_definition");
    let marked = decorated.is_some_and(|parent| {
        let mut cursor = parent.walk();
        parent
            .named_children(&mut cursor)
            .filter(|n| n.kind() == "decorator")
            .any(|n| text(n, source).contains("abstract") || text(n, source).contains("overload"))
    });
    let open = |class: Node| {
        class.kind() == "abstract_class_declaration"
            || class.kind() == "class_definition"
                && bases(class, source)
                    .iter()
                    .any(|name| matches!(*name, "ABC" | "ABCMeta" | "Protocol"))
    };
    let kind = if marked || owner.is_some_and(open) || nearest(in_trait).is_some() {
        Kind::Abstract
    } else {
        kind
    };
    let name = owner.and_then(|class| class.child_by_field_name("name"));
    Stub {
        line: node.start_position().row + 1,
        kind,
        class: name.map(|name| text(name, source).to_owned()),
    }
}

fn in_trait(node: Node) -> bool {
    node.kind() == "trait_item"
}

/// Does calling this function do anything? Small functions in the middle of a
/// declaration, such as a schema, and those that only print an object don't
/// make a file worth testing.
fn runs(function: Node, source: &str) -> bool {
    let name = function.child_by_field_name("name");
    let dull = [
        "constructor",
        "__init__",
        "__repr__",
        "__str__",
        "toString",
        "toJSON",
        "message",
    ];
    if name.is_some_and(|name| dull.contains(&text(name, source))) {
        return false;
    }
    let Some(body) = function.child_by_field_name("body") else {
        return false;
    };
    if !block(body) {
        return function.parent().is_some_and(|parent| {
            matches!(
                parent.kind(),
                "variable_declarator" | "public_field_definition" | "field_definition"
            )
        });
    }
    let mut cursor = body.walk();
    body.named_children(&mut cursor)
        .any(|n| !idle(n, source) && n.kind() != "pass_statement")
}

fn web(tree: &Tree, source: &str, out: &mut Shared) {
    // What a placeholder contains is part of it.
    let mut until = 0;
    let root = tree.root_node();
    visit(root, |node| {
        if node.start_byte() < until {
            return;
        }
        let said = match node.kind() {
            "throw_statement" | "raise_statement" => admits(node, source),
            "call_expression" => called(node, source).is_some_and(|name| {
                let fails = matches!(
                    name,
                    "die" | "dieMessage" | "dieSync" | "fail" | "failSync" | "reject" | "abort"
                );
                names_a_gap(name) || fails && admits(node, source)
            }),
            _ => false,
        };
        if said {
            until = node.end_byte();
            if !type_checking(root, node, source) {
                out.stubs.push(stub(root, node, Kind::Said, source));
            }
        } else if callable(node) {
            match failure(node, source) {
                None => out.code |= runs(node, source),
                // The traversal still reaches one that says so.
                Some(only)
                    if admits(only, source)
                        || helper(node, only, source)
                        || step(root, node, source)
                        || type_checking(root, node, source) => {}
                Some(only) => {
                    let line = only.start_position().row + 1;
                    let found = stub(root, node, Kind::Fails, source);
                    out.stubs.push(Stub { line, ..found });
                }
            }
        }
    });
}

fn rust(tree: &Tree, source: &str, out: &mut Shared) {
    let root = tree.root_node();
    visit(root, |node| {
        if node.kind() != "macro_invocation" {
            return;
        }
        let name = node.child_by_field_name("macro");
        let name = name.and_then(|name| text(name, source).rsplit("::").next());
        let said = match name {
            Some("todo" | "unimplemented") => true,
            Some("panic") => admits(node, source),
            _ => false,
        };
        let tests = |n: Node| {
            n.kind() == "mod_item"
                && n.child_by_field_name("name")
                    .is_some_and(|name| matches!(text(name, source), "test" | "tests"))
        };
        if said && !above(root, node).any(tests) {
            out.stubs.push(stub(root, node, Kind::Said, source));
        }
    });
}

/// The module that a mock names, as './a' or as import('./a').
fn module<'a>(argument: Node, source: &'a str) -> Option<&'a str> {
    if argument.kind() == "string" {
        return Some(text(argument, source).trim_matches(['\'', '"']));
    }
    specifier(argument, source)
}

/// Does a mock keep the module and change only some of it?
fn partial(rest: &[Node], source: &str) -> bool {
    rest.iter().any(|node| {
        let takes_original = function(*node)
            && (node.child_by_field_name("parameter").is_some()
                || node
                    .child_by_field_name("parameters")
                    .is_some_and(|list| list.named_child_count() > 0));
        let code = text(*node, source);
        takes_original
            || ["importActual", "requireActual", "importOriginal"]
                .iter()
                .any(|name| code.contains(name))
            || node.kind() == "object" && code.contains("spy")
    })
}

fn mock(call: Node, source: &str, out: &mut Uses) -> bool {
    let Some(target) = callee(call).filter(|n| n.kind() == "member_expression") else {
        return false;
    };
    let field = |name| target.child_by_field_name(name).map(|n| text(n, source));
    if !matches!(field("object"), Some("vi" | "vitest" | "jest" | "mock")) {
        return false;
    }
    let Some(list) = call.child_by_field_name("arguments") else {
        return false;
    };
    let mut cursor = list.walk();
    let list: Vec<_> = list
        .named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .collect();
    let Some(name) = list.first().and_then(|n| module(*n, source)) else {
        return false;
    };
    match field("property") {
        Some("mock" | "doMock" | "setMock" | "module" | "mockModule" | "unstable_mockModule") => {
            if !partial(&list[1..], source) {
                out.replaced.push(name.to_owned());
            }
        }
        Some(
            "importActual" | "requireActual" | "unmock" | "doUnmock" | "dontMock" | "deepUnmock",
        ) => out.actual.push(name.to_owned()),
        _ => return false,
    }
    true
}

/// Is this string the title of a test, a module that the imports show already
/// or a docstring? Those say nothing about a file.
fn label(string: Node, source: &str) -> bool {
    let Some(parent) = string.parent() else {
        return false;
    };
    match parent.kind() {
        "import_statement" | "export_statement" => return true,
        // Nothing uses such a string, except for the examples in it.
        "expression_statement" => return !text(string, source).contains(">>>"),
        _ => {}
    }
    let Some(call) = parent
        .parent()
        .filter(|n| parent.kind() == "arguments" && n.kind() == "call_expression")
    else {
        return false;
    };
    specifier(call, source).is_some()
        || parent.named_child(0) == Some(string) && sites::title(call, source).is_some()
}

/// The names between the braces of an import or export, without those marked
/// as types. `None` if it takes anything else, or nothing.
fn named<'a>(statement: Node, source: &'a str) -> Option<Vec<&'a str>> {
    let mut cursor = statement.walk();
    let mut clauses = statement.named_children(&mut cursor);
    let clause = clauses.find(|n| matches!(n.kind(), "import_clause" | "export_clause"))?;
    let list = if clause.kind() == "import_clause" {
        let only = clause.named_child(0)?;
        (clause.named_child_count() == 1 && only.kind() == "named_imports").then_some(only)?
    } else {
        clause
    };
    let mut cursor = list.walk();
    let specifiers: Vec<_> = list.named_children(&mut cursor).collect();
    let marked = |n: &Node| n.child(0).is_some_and(|word| word.kind() == "type");
    let names = specifiers.iter().filter(|n| !marked(n));
    let names = names.filter_map(|n| n.child_by_field_name("name"));
    (!specifiers.is_empty()).then(|| names.map(|n| text(n, source)).collect())
}

/// Does a source name this anywhere?
fn mentions(source: &str, name: &str) -> bool {
    let inside = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    source.match_indices(name).any(|(at, _)| {
        !source[..at].ends_with(inside) && !source[at + name.len()..].starts_with(inside)
    })
}

/// Could a module offer this name? It says so, or it hands on names that nobody
/// can read in it.
pub fn offers(file: &str, source: &str, name: &str) -> bool {
    let all = |word: &str| {
        let mut rest = source.split(word).skip(1);
        rest.any(|rest| rest.trim_start().starts_with('*'))
    };
    let any = if file.ends_with(".py") {
        all("import") || mentions(source, "__getattr__") || mentions(source, "globals")
    } else {
        all("export") || mentions(source, "exports")
    };
    any || mentions(source, name)
}

/// Did somebody add this name to a module?
pub fn added(before: &str, after: &str, name: &str) -> bool {
    mentions(after, name) && !mentions(before, name)
}

/// The names that one line of Python takes from a module, or `None` if it takes
/// all of it. "from a.b import c" names "a.b" and "a.b.c", which can be a module.
pub fn members(
    imports: &[&str],
    target: &str,
    lead: impl Fn(&str) -> Option<String>,
) -> Option<BTreeSet<String>> {
    let modules: Vec<_> = imports
        .iter()
        .filter(|name| lead(name).as_deref() == Some(target))
        .collect();
    let inside = |import: &str| {
        modules.iter().find_map(|module| {
            let rest = import.strip_prefix(**module)?;
            let dots = module.ends_with('.');
            let name = if dots { rest } else { rest.strip_prefix('.')? };
            lead(import).is_none().then(|| name.to_owned())
        })
    };
    let names: BTreeSet<_> = imports.iter().filter_map(|import| inside(import)).collect();
    Some(names).filter(|names| !names.is_empty())
}

impl Reader {
    /// The names that this line imports from a module. `None` if it takes the
    /// whole module or its default.
    pub fn taken(
        &mut self,
        file: &str,
        source: &str,
        line: usize,
        module: impl Fn(&str) -> bool,
    ) -> Option<BTreeSet<String>> {
        let tree = sites::parse(&mut self.0, file, source)?;
        let mut imports = vec![];
        visit(tree.root_node(), |node| {
            let statement = matches!(node.kind(), "import_statement" | "export_statement");
            if node.start_position().row + 1 == line
                && (statement || node.kind() == "call_expression")
                && specifier(node, source).is_some_and(&module)
            {
                imports.push(if statement { named(node, source) } else { None });
            }
        });
        let names: Option<Vec<_>> = imports.into_iter().collect();
        let names = names?.into_iter().flatten().map(str::to_owned);
        Some(names.collect()).filter(|names: &BTreeSet<_>| !names.is_empty())
    }

    /// The names that a module declares as types and nothing else. No code
    /// runs for them.
    pub fn types(&mut self, file: &str, source: &str) -> BTreeSet<String> {
        let (mut types, mut values) = (BTreeSet::new(), BTreeSet::new());
        let Some(tree) = sites::parse(&mut self.0, file, source) else {
            return types;
        };
        let root = tree.root_node();
        let mut cursor = root.walk();
        for statement in root.named_children(&mut cursor) {
            let node = statement
                .child_by_field_name("declaration")
                .unwrap_or(statement);
            let own = node.child_by_field_name("name");
            match node.kind() {
                "interface_declaration" | "type_alias_declaration" => {
                    types.extend(own.map(|name| text(name, source).to_owned()));
                }
                "lexical_declaration" | "variable_declaration" => {
                    let mut cursor = node.walk();
                    let all = node.named_children(&mut cursor);
                    let names = all.filter_map(|n| n.child_by_field_name("name"));
                    values.extend(names.map(|name| text(name, source).to_owned()));
                }
                _ => values.extend(own.map(|name| text(name, source).to_owned())),
            }
        }
        &types - &values
    }

    /// `None` means that this file cannot be read.
    pub fn shared(&mut self, file: &str, source: &str) -> Option<Shared> {
        let tree = sites::parse(&mut self.0, file, source)?;
        let mut out = Shared::default();
        if file.ends_with(".rs") {
            rust(&tree, source, &mut out);
        } else {
            web(&tree, source, &mut out);
        }
        // Nested functions can end on the same line.
        out.stubs.sort_by_key(|stub| stub.line);
        out.stubs.dedup_by_key(|stub| stub.line);
        Some(out)
    }

    /// Every class that some class in this file extends.
    pub fn bases(&mut self, file: &str, source: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        if let Some(tree) = sites::parse(&mut self.0, file, source) {
            visit(tree.root_node(), |node| {
                if class(node) {
                    names.extend(bases(node, source).into_iter().map(str::to_owned));
                }
            });
        }
        names
    }

    pub fn uses(&mut self, file: &str, source: &str) -> Option<Uses> {
        let tree = sites::parse(&mut self.0, file, source)?;
        let mut out = Uses::default();
        let mut skip = 0;
        visit(tree.root_node(), |node| match node.kind() {
            "call_expression" => {
                if mock(node, source, &mut out) {
                    // Only its first argument. A factory can use other files.
                    let list = node.child_by_field_name("arguments");
                    skip = list
                        .and_then(|list| list.named_child(0))
                        .map_or(skip, |n| n.end_byte());
                }
                out.asks |= callee(node).is_some_and(|n| text(n, source) == "fetch");
            }
            "string_fragment" | "string_content"
                if node.start_byte() >= skip
                    && node.parent().is_some_and(|string| !label(string, source)) =>
            {
                let words = text(node, source).split_whitespace();
                let named = words.filter(|w| w.len() <= 1024 && w.contains(['/', '.']));
                out.names.extend(named.map(str::to_owned));
            }
            _ => {}
        });
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::{Abstract, Fails, Said};

    fn shared(file: &str, source: &str) -> Shared {
        Reader::default().shared(file, source).unwrap()
    }

    fn kinds(file: &str, source: &str) -> Vec<Kind> {
        let stubs = shared(file, source).stubs;
        stubs.into_iter().map(|stub| stub.kind).collect()
    }

    #[test]
    fn a_message_says_that_something_is_missing_only_where_it_leads() {
        for message in [
            "Not implemented",
            "listRoutes: not implemented, part api does this",
            "This is not yet implemented.",
            "save isn't implemented",
            "has not been implemented",
            "Unimplemented!",
            "to be implemented by the api part",
            "TODO: write this",
            "save (TODO)",
            "todo",
            "stub: part db",
            "Scaffold stub",
            "Placeholder",
            "NOT_IMPLEMENTED",
        ] {
            assert!(says(message), "{message}");
        }
        for message in [
            "Todo not found",
            "todo: missing id",
            "the ticket stub is invalid",
            "implemented",
            "No implementation found for this service",
            "not found",
            "",
        ] {
            assert!(!says(message), "{message}");
        }
    }

    #[test]
    fn code_that_says_so_is_a_placeholder_wherever_it_fails() {
        for source in [
            "function a() { throw new Error('Not implemented'); }",
            "function a(x) { if (x) throw new Error(`a(${x}) is not implemented`); return 1; }",
            "const a = () => Effect.die('not implemented');",
            "const a = Effect.fn('a')(function* () { return yield* Effect.fail(new Error('TODO')); });",
            "const a = () => Promise.reject(new Error('unimplemented'));",
            "function a() { return new Promise((_, reject) => reject(new Error('TODO'))); }",
            "function a() { throw new NotImplementedError('a'); }",
            "function a() { return notImplemented('a'); }",
            "function a() { throw new Error(NOT_IMPLEMENTED); }",
        ] {
            assert_eq!(kinds("a.ts", source), [Said], "{source}");
        }
        for source in [
            "function a(x) { if (x) throw new HttpError(501, 'Not implemented'); return x; }",
            "class NotImplemented extends Data.TaggedError('NotImplemented')<{}> {}",
            "const message = 'not implemented';",
            "function a(x) { if (!x) throw new Error('no x'); return x; }",
        ] {
            assert_eq!(kinds("a.ts", source), [], "{source}");
        }
    }

    #[test]
    fn a_function_that_only_fails_is_told_apart_from_a_helper() {
        for source in [
            "export function a(): Item[] { throw new Error('part api does this'); }",
            "export const a = (id: string) => { void id; throw new Error('later'); };",
            "export const a = () => Effect.die(new Error('part api'));",
            "class A { run() { throw new Error('part api'); } }",
            "const a = Effect.fn('a')(function* () { return yield* Effect.die('part api'); });",
        ] {
            assert_eq!(kinds("a.ts", source), [Fails], "{source}");
        }
        for source in [
            "function fail(message: string): never { throw new Error('x: ' + message); }",
            "function fail(): never { throw new Error('bad state'); }",
            "function fail(message) { throw new Error(message); }",
            "const fail = name => { throw new Error(`no ${name}`); };",
            "const again = () => { throw first; };",
            "function again(error) { throw error; }",
            "const again = (error) => Effect.die(error);",
            "const a = Effect.catchTags({ Old: (error) => Effect.die(new Error(text(error))) });",
            "const a = { missing: (name) => { throw new Error(`no ${name}`); } };",
            "const a = () => Effect.die(new Error(message));",
            "const missing = () => Effect.fail(new Missing());",
            "function a() { work(); throw new Error('x'); }",
            "const a = (reject) => { reject(new Error('x')); work(); };",
        ] {
            assert_eq!(kinds("a.ts", source), [], "{source}");
        }
        for source in [
            "def fail() -> NoReturn:\n    raise ValueError(\"bad state\")\n",
            "def fail():\n    raise ValueError(message)\n",
        ] {
            assert_eq!(kinds("a.py", source), [], "{source}");
        }
    }

    #[test]
    fn a_step_inside_working_code_is_no_placeholder() {
        for source in [
            "function a(r) { return new Promise((resolve, reject) => { r.onerror = () => reject(r.error); r.on('end', () => reject(new Error('end'))); }); }",
            "async function a() { return await b().catch(() => { throw new Error('No b'); }); }",
            "function a(signal) { const stop = () => Promise.reject(new Error('stopped')); signal.on(stop); }",
            "const a = Effect.gen(function* () { return yield* b.pipe(Effect.catch(() => Effect.die('no b'))); });",
            "function a() { return { run: b.map(() => { throw new Error('no b'); }) }; }",
            "function a() { return { run: retry(() => { throw new Error('no b'); }, 1) }; }",
        ] {
            assert_eq!(kinds("a.ts", source), [], "{source}");
        }
        for source in [
            "app.get('/a', () => { throw new Error('part api'); });",
            "const a = Effect.gen(function* () { return yield* Effect.die('part api'); });",
            "const a = Layer.effect(A, Effect.gen(function* () { return A.of({ run: Effect.fn('run')(function* () { return yield* Effect.die('part api'); }) }); }));",
            "function a() { return { run: () => Effect.die('part api') }; }",
            "function a() { return { run() { throw new Error('part api'); } }; }",
            "function a() { return class { run() { throw new Error('part api'); } }; }",
            "function a() { return class { run = () => { throw new Error('part api'); }; }; }",
            "function a() { return { run: (() => { throw new Error('part api'); }) as Run }; }",
            "function a() { return { run: Effect.fn(function* () { return yield* Effect.die('part api'); }) }; }",
            "function a() { return { run: fn((b: B) => { throw new Error('part api'); }) }; }",
        ] {
            assert_eq!(kinds("a.ts", source), [Fails], "{source}");
        }
        let source = "def a(text):\n    def no(_):\n        raise ValueError(\"bad\")\n    return loads(text, no)\n";
        assert_eq!(kinds("a.py", source), []);
        // One that says so is unfinished wherever it is.
        let source = "function a() { b().catch(() => { throw new Error('Not implemented'); }); }";
        assert_eq!(kinds("a.ts", source), [Said]);
    }

    #[test]
    fn an_abstract_method_is_not_a_placeholder() {
        let source = "abstract class A { run() { throw new Error('not implemented'); } }";
        assert_eq!(kinds("a.ts", source), [Abstract]);
        let source = "class A { run() { throw new Error('not implemented'); } }\nclass B extends lib.A {}\nclass C extends D<A> {}\n";
        let stubs = shared("a.ts", source).stubs;
        assert_eq!(
            (stubs[0].kind, stubs[0].class.as_deref()),
            (Said, Some("A"))
        );
        let mut reader = Reader::default();
        let names: Vec<_> = reader.bases("a.ts", source).into_iter().collect();
        assert_eq!(names, ["A", "D"]);
        let names = reader.bases("a.js", "class B extends A {}\nclass C {}\n");
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["A"]);
        let source = "class A(Base, mod.Other, metaclass=Meta):\n    pass\n";
        assert!(reader.bases("a.py", source).contains("Other"));
        for (source, kind) in [
            ("class A(Protocol):\n    def a(self): ...\n", Abstract),
            (
                "class A(abc.ABC):\n    def a(self):\n        raise NotImplementedError\n",
                Abstract,
            ),
            (
                "class A:\n    @abc.abstractmethod\n    def a(self):\n        raise NotImplementedError\n",
                Abstract,
            ),
            ("@overload\ndef a(x: int) -> int: ...\n", Abstract),
            (
                "class A:\n    def a(self):\n        raise NotImplementedError\n",
                Said,
            ),
            (
                "def a(x):\n    \"\"\"Doc.\"\"\"\n    raise RuntimeError(f\"not {x} implemented\")\n",
                Said,
            ),
            ("def a(x: int) -> int: ...\n", Fails),
            (
                "if TYPE_CHECKING:\n    x = 1\nelse:\n    def a(x): ...\n",
                Fails,
            ),
            ("def a():\n    raise ValueError(\"part api\")\n", Fails),
        ] {
            assert_eq!(kinds("a.py", source), [kind], "{source}");
        }
        for source in [
            "def a():\n    pass\n",
            "if TYPE_CHECKING:\n    def a(x: int) -> int: ...\n",
            "if typing.TYPE_CHECKING:\n    class A:\n        def a(self):\n            raise NotImplementedError\n",
        ] {
            assert_eq!(kinds("a.py", source), [], "{source}");
        }
        let source = "fn a() { todo!(\"x\") }\nfn b() { std::unimplemented!() }\nfn c() { panic!(\"not implemented\") }\nfn d() { panic!(\"bad\") }\ntrait T { fn e() { todo!() } }\nmod tests { fn f() { todo!() } }\n";
        assert_eq!(kinds("a.rs", source), [Said, Said, Said, Abstract]);
    }

    #[test]
    fn a_placeholder_is_on_the_line_where_it_fails() {
        let source = "export function a(\n  id: string,\n): void {\n  throw new Error('part api');\n}\nexport function b() {\n  throw new Error('TODO');\n}\n";
        let found = shared("a.ts", source);
        let lines: Vec<_> = found.stubs.iter().map(|s| (s.line, s.kind)).collect();
        assert_eq!(lines, [(4, Fails), (7, Said)]);
        assert!(!found.code);
        assert!(Reader::default().shared("a.ts", "const =").is_none());
    }

    #[test]
    fn only_a_function_that_does_something_is_worth_a_test() {
        for source in [
            "export function a() { return 1; }",
            "export const a = (x: number) => x + 1;",
            "export const a = Effect.fn('a')(function* () { yield* work(); });",
            "class A { run() { work(); } }",
            "export const a = { run() { return 1; } };",
        ] {
            assert!(shared("a.ts", source).code, "{source}");
        }
        for source in [
            "export interface A { run(): void }",
            "export const A = Schema.String.pipe(Schema.filter((s) => s.length > 0));",
            "export class A extends Error { constructor(m: string) { super(m); } }",
            "export function a() {}",
            "export function a(): void { throw new Error('part api'); }",
            "export const limits = { size: 3 };",
        ] {
            assert!(!shared("a.ts", source).code, "{source}");
        }
        assert!(shared("a.py", "def a():\n    return 1\n").code);
        let source = "class A:\n    def __init__(self):\n        self.x = 1\ndef a():\n    \"\"\"Doc.\"\"\"\n    pass\n";
        assert!(!shared("a.py", source).code);
    }

    #[test]
    fn an_import_shows_which_names_it_takes() {
        let taken = |source: &str| {
            let names = Reader::default().taken("a.ts", source, 2, |name| name == "./b");
            names.map(|names| names.into_iter().collect::<Vec<_>>().join(" "))
        };
        for (line, names) in [
            ("import { A, B as C } from './b';", Some("A B")),
            ("import { type A, B } from './b';", Some("B")),
            ("export { A, B as C } from './b';", Some("A B")),
            ("import { default as A } from './b';", Some("default")),
            (
                "import { A } from './b'; import { D } from './b';",
                Some("A D"),
            ),
            ("import { A } from './b'; import * as D from './b';", None),
            ("import { A } from './b'; void import('./b');", None),
            (
                "import { A } from './b'; import { D } from './d';",
                Some("A"),
            ),
            (
                "import * as D from './d'; import { A } from './b';",
                Some("A"),
            ),
            ("import {\n  A,\n  D,\n} from './b';", Some("A D")),
            ("import { D } from './d';", None),
            ("import A, { B } from './b';", None),
            ("import * as A from './b';", None),
            ("export * from './b';", None),
            ("export * as A from './b';", None),
            ("import './b';", None),
            ("import {} from './b';", None),
            ("const { A } = await import('./b');", None),
            ("import A = require('./b');", None),
        ] {
            let source = format!("import {{ X }} from './x';\n{line}\nimport Y from './y';\n");
            assert_eq!(taken(&source).as_deref(), names, "{line}");
        }
        let source = "export interface A {}\ntype B = 1;\nexport class C {}\nexport interface C {}\nexport type D = 1;\nexport const D = 1;\nfunction e() { interface F {} }\nexport { B };\n";
        let types: Vec<_> = Reader::default()
            .types("a.ts", source)
            .into_iter()
            .collect();
        assert_eq!(types, ["A", "B"]);
    }

    #[test]
    fn a_line_of_python_shows_which_names_it_takes() {
        let lead = |name: &str| match name {
            "a.b" | ".b" => Some("a/b.py".to_owned()),
            "a.b.d" => Some("a/b/d.py".to_owned()),
            "." | "a" => Some("a/__init__.py".to_owned()),
            _ => None,
        };
        for (imports, names) in [
            // from a.b import x, y
            (&["a.b", "a.b.x", "a.b.y"][..], Some("x y")),
            // from .b import x
            (&[".b", ".b.x"], Some("x")),
            // from a.b import x, d, where d is a file
            (&["a.b", "a.b.x", "a.b.d"], Some("x")),
            (&["a.b", "a.b.d"], None),
            // import a.b, then from a import b
            (&["a.b"], None),
            (&["a", "a.b"], None),
            (&[".", ".b"], None),
            // from a.b import x; from c import y
            (&["a.b", "a.b.x", "c", "c.y"], Some("x")),
            (&["a.bc", "a.bc.x"], None),
            // from a.b import x; from a.bc import y
            (&["a.b", "a.b.x", "a.bc", "a.bc.y"], Some("x")),
        ] {
            let found = members(imports, "a/b.py", lead);
            let found = found.map(|names| names.into_iter().collect::<Vec<_>>().join(" "));
            assert_eq!(found.as_deref(), names, "{imports:?}");
        }
    }

    #[test]
    fn a_module_offers_what_it_names_or_hands_on() {
        let web = "export const size = 1;\nexport { a as b } from './a';\n";
        for (name, found) in [("size", true), ("b", true), ("siz", false), ("ize", false)] {
            assert_eq!(offers("a.ts", web, name), found, "{name}");
        }
        for (file, source, found) in [
            ("a.ts", "export * from './b';", true),
            ("a.ts", "import * as b from './b';", false),
            ("a.js", "module.exports = require('./b');", true),
            ("a.js", "exports[name] = 1;", true),
            ("a.py", "from b import *", true),
            ("a.py", "def __getattr__(name): ...", true),
            ("a.py", "globals()[name] = 1", true),
            ("a.py", "from b import c", false),
            ("a.py", "x$ = 1", false),
            ("a.ts", "const x$ = 1, _x = 2, x1 = 3;", false),
            ("a.ts", "const éx = 1;", false),
            ("a.ts", "// About x.", true),
        ] {
            assert_eq!(offers(file, source, "x"), found, "{source}");
        }
        for (before, after, found) in [
            ("a();", "a(); b();", true),
            ("a(); b();", "a(); b();", false),
            ("a();", "a();", false),
        ] {
            assert_eq!(added(before, after, "b"), found, "{after}");
        }
    }

    #[test]
    fn a_test_shows_which_modules_it_replaces() {
        let uses = |source: &str| Reader::default().uses("a.test.ts", source).unwrap();
        let replaced = |source: &str| uses(source).replaced;
        for source in [
            "vi.mock('./a');",
            "vi.mock('./a', () => ({ a: vi.fn() }));",
            "vi.mock(import('./a'), () => ({}));",
            "vi.mock<typeof import('./a')>('./a', () => ({}));",
            "jest.mock('./a', () => ({ a: jest.fn() }), { virtual: true });",
            "await jest.unstable_mockModule('./a', () => ({}));",
            "mock.module('./a', { namedExports: { a: 1 } });",
        ] {
            assert_eq!(replaced(source), ["./a"], "{source}");
            assert!(uses(source).names.is_empty(), "{source}");
        }
        for source in [
            "vi.mock('./a', async (original) => ({ ...(await original()), b: 1 }));",
            "vi.mock('./a', async () => ({ ...(await vi.importActual('./a')), b: 1 }));",
            "vi.mock('./a', { spy: true });",
            "vi.spyOn(a, 'b');",
            "other.mock('./a');",
        ] {
            assert!(replaced(source).is_empty(), "{source}");
        }
        assert_eq!(
            uses("const a = await vi.importActual<A>('./a');").actual,
            ["./a"]
        );
        assert_eq!(uses("jest.unmock('./a');").actual, ["./a"]);
        assert!(uses("await fetch('/a');").asks);
        assert!(!uses("await get('/a');").asks);
        let names = "import './b';\ntest('src/c.ts works', () => { spawn('node src/a.ts --x'); read('data'); });\ndescribe('d/e', () => {});\n";
        let names: Vec<_> = uses(names).names.into_iter().collect();
        assert_eq!(names, ["src/a.ts"]);
        let python = "sys.path\nrun([\"-m\", \"app.routes\"])\nopen(f\"{x}/app/a.py\")\n";
        let uses = Reader::default().uses("test_a.py", python).unwrap();
        assert_eq!(
            uses.names.into_iter().collect::<Vec<_>>(),
            ["/app/a.py", "app.routes"]
        );
        for (python, found) in [
            ("\"\"\"Tests for app.routes.\"\"\"\n", false),
            ("def test_a():\n    '''See app/routes.py.'''\n", false),
            ("\"\"\"\n>>> run('app.routes')\n\"\"\"\n", true),
            ("name = \"app.routes\"\n", true),
        ] {
            let uses = Reader::default().uses("test_a.py", python).unwrap();
            assert_eq!(!uses.names.is_empty(), found, "{python}");
        }
    }
}
