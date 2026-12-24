//! Additional audit signals collected during the same traversal as the scan rules.
use super::{Config, Finding, Node, Result, WebSyntax, above};
use alchemi_core::audit::{Issue, Priority};

pub struct Import {
    pub name: String,
    pub line: usize,
    /// Only a type checker reads it. Nothing is loaded when the code runs.
    pub types: bool,
}
alchemi_core::heap!(Import { name, line, types });

#[derive(Default)]
pub struct Review {
    pub imports: Vec<Import>,
    pub functions: usize,
    pub issues: Vec<Issue>,
    pub findings: Vec<Finding>,
}

/// The module that this code names, unless part of the name only shows when it
/// runs. A call can have a comment for a bundler first.
pub(super) fn specifier<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let literal = match node.kind() {
        "import_statement" | "export_statement" => node.child_by_field_name("source")?,
        "call_expression"
            if matches!(
                &source[node.child_by_field_name("function")?.byte_range()],
                "require" | "import"
            ) =>
        {
            let list = node.child_by_field_name("arguments")?;
            let name = list
                .named_children(&mut list.walk())
                .find(|n| !n.is_extra());
            name?
        }
        "identifier" | "type_identifier" => return type_import(&source[node.byte_range()]),
        _ => return None,
    };
    let computed = |n: Node| n.kind() == "template_substitution";
    let complete = match literal.kind() {
        "string" => true,
        "template_string" => !literal.named_children(&mut literal.walk()).any(computed),
        _ => false,
    };
    complete.then(|| &source[literal.start_byte() + 1..literal.end_byte() - 1])
}

// The parser can take import("./a") in a type for one name. No other name has
// a bracket.
fn type_import(name: &str) -> Option<&str> {
    let list = name
        .strip_prefix("import")?
        .trim_start()
        .strip_prefix('(')?;
    let path = list.strip_suffix(')')?.trim();
    path.get(1..path.len().checked_sub(1)?)
}

// "." and ".." are paths too. A name such as ".hidden" is not.
fn import(node: Node, source: &str) -> Option<String> {
    let path = specifier(node, source)?;
    matches!(path.split('/').next(), Some("." | "..")).then(|| path.to_owned())
}

fn stub(node: Node, source: &str) -> Option<bool> {
    let error = node.named_child(0)?;
    let value = match error.kind() {
        "string" => error,
        "new_expression" | "call_expression"
            if source[error.byte_range()].starts_with("new Error(")
                || source[error.byte_range()].starts_with("Error(") =>
        {
            error.child_by_field_name("arguments")?.named_child(0)?
        }
        _ => return None,
    };
    Some(
        value.kind() == "string"
            && matches!(
                source[value.byte_range()]
                    .trim_matches(['\'', '"'])
                    .trim_end_matches(['.', '!'])
                    .to_ascii_lowercase()
                    .as_str(),
                "not implemented" | "method not implemented" | "todo" | "unimplemented"
            ),
    )
}

// An explicitly type-only reference can inform the syntax index, but it
// cannot establish a test path to an implementation.
pub(super) fn type_only(root: Node, node: Node, source: &str) -> bool {
    if matches!(node.kind(), "identifier" | "type_identifier") {
        return true;
    }
    if node.kind() == "call_expression" {
        let mut whole = node;
        for parent in above(root, node) {
            match parent.kind() {
                "member_expression" | "instantiation_expression" => whole = parent,
                "type_query"
                | "type_alias_declaration"
                | "type_annotation"
                | "type_arguments"
                | "implements_clause" => return true,
                // The type comes after the value.
                "as_expression" | "satisfies_expression" => {
                    return parent.named_child(0) != Some(whole);
                }
                kind => return kind.ends_with("_type"),
            }
        }
        return false;
    }
    if node.children(&mut node.walk()).any(|n| n.kind() == "type") {
        return true;
    }
    // The grammar leaves out this word in export type * from "./a".
    let every = |n: &Node| matches!(n.kind(), "*" | "namespace_export");
    if let Some(all) = node.children(&mut node.walk()).find(every) {
        let start = node
            .child(0)
            .map_or(all.start_byte(), |word| word.end_byte());
        return source[start..all.start_byte()]
            .split_whitespace()
            .any(|word| word == "type");
    }
    let Some(clause) = node
        .named_children(&mut node.walk())
        .find(|n| matches!(n.kind(), "import_clause" | "export_clause"))
    else {
        return false;
    };
    let names = if clause.kind() == "import_clause" {
        let mut cursor = clause.walk();
        let mut children = clause.named_children(&mut cursor).filter(|n| !n.is_extra());
        let Some(list) = children.next() else {
            return false;
        };
        if list.kind() != "named_imports" || children.next().is_some() {
            return false;
        }
        list
    } else {
        clause
    };
    let mut cursor = names.walk();
    let mut names = names
        .named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .peekable();
    names.peek().is_some()
        && names.all(|n| n.children(&mut n.walk()).any(|part| part.kind() == "type"))
}

impl WebSyntax {
    pub fn review(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        max_lines: Option<usize>,
    ) -> Result<Review> {
        self.traverse(file, source, config, max_lines, false)
    }

    /// Also list the imports whose names are no path. Only the settings and
    /// manifests of a project tell which of them are its own.
    pub fn review_with_packages(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        max_lines: Option<usize>,
    ) -> Result<Review> {
        self.traverse(file, source, config, max_lines, true)
    }

    fn traverse(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        max_lines: Option<usize>,
        packages: bool,
    ) -> Result<Review> {
        let mut review = Review::default();
        let test = alchemi_graph::imports::test_candidate(file);
        review.findings = self.inspect(file, source, config, |root, node| {
            review.observe(root, node, file, source, max_lines);
            if test && let Some(issue) = super::web_snapshots::check(root, node, file, source) {
                review.issues.push(issue);
            }
            if packages
                && let Some(name) = specifier(node, source)
                && !name.starts_with('.')
            {
                review.imports.push(Import {
                    name: name.to_owned(),
                    line: node.start_position().row + 1,
                    types: type_only(root, node, source),
                });
            }
        })?;
        Ok(review)
    }
}

impl Review {
    pub(super) fn observe(
        &mut self,
        root: Node,
        node: Node,
        file: &str,
        source: &str,
        max_lines: Option<usize>,
    ) {
        let line = node.start_position().row + 1;
        if let Some(name) = import(node, source) {
            let types = type_only(root, node, source);
            self.imports.push(Import { name, line, types });
        }
        let mut add = |priority, rule: &str, title: &str, evidence: String, action: &str| {
            self.issues.push(Issue {
                dependency: None,
                end_line: None,
                priority,
                rule: rule.into(),
                file: file.into(),
                line,
                title: title.into(),
                evidence,
                action: action.into(),
            });
        };
        match node.kind() {
            "function_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "generator_function"
            | "function_expression"
            | "method_definition"
            | "arrow_function" => {
                self.functions += 1;
                let lines = node.end_position().row + 2 - line;
                if let Some(limit) = max_lines
                    && lines > limit
                {
                    add(
                        Priority::Blocker,
                        "budget.function-lines",
                        "Function exceeds the line budget",
                        format!("{lines} lines against a limit of {limit}."),
                        "Extract one responsibility and test the boundary before refactoring.",
                    );
                }
            }
            "except_clause"
                if node
                    .named_children(&mut node.walk())
                    .find(|c| c.kind() == "block")
                    .is_some_and(|body| {
                        body.named_children(&mut body.walk())
                            .all(|n| n.is_extra() || n.kind() == "pass_statement")
                    }) =>
            {
                if let Some(issue) = super::python::appends::partial_collection(node, file, source)
                {
                    self.issues.push(issue);
                } else {
                    add(
                        Priority::Review,
                        "quality.empty-catch",
                        "An error disappears silently",
                        "This exception handler only passes.".into(),
                        "Handle the failure or rethrow it and add a failure-path test.",
                    );
                }
            }
            "raise_statement"
                if node.named_child(0).is_some_and(|n| {
                    let name = n.child_by_field_name("function").unwrap_or(n);
                    &source[name.byte_range()] == "NotImplementedError"
                }) =>
            {
                add(
                    Priority::Review,
                    "quality.stub",
                    "Possible unfinished implementation",
                    "This branch raises NotImplementedError.".into(),
                    "Confirm this is an abstract interface or implement the expected result.",
                );
            }
            "catch_clause"
                if node.child_by_field_name("body").is_some_and(|body| {
                    body.named_children(&mut body.walk()).all(|n| n.is_extra())
                }) =>
            {
                add(
                    Priority::Review,
                    "quality.empty-catch",
                    "An error disappears silently",
                    "The catch body has no executable statements.".into(),
                    "Handle the failure or rethrow it and add a failure-path test.",
                );
            }
            "throw_statement" if stub(node, source) == Some(true) => {
                add(
                    Priority::Review,
                    "quality.stub",
                    "Possible unfinished implementation",
                    "This branch throws a placeholder error.".into(),
                    "Exercise this branch with a real example and implement the expected result.",
                );
            }
            "call_expression"
                if super::callee(node).is_some_and(|n| {
                    matches!(
                        &source[n.byte_range()],
                        "test.skip"
                            | "it.skip"
                            | "describe.skip"
                            | "test.todo"
                            | "xit"
                            | "xdescribe"
                    )
                }) =>
            {
                add(
                    Priority::Review,
                    "testing.skipped",
                    "Test is marked as skipped or pending",
                    "A test selection call excludes an example.".into(),
                    "Restore the example and check that it fails on the broken behavior.",
                );
            }
            _ => {}
        }
    }
}

/// Explicit public names and their declaration lines. Names stay in memory.
#[derive(Default)]
pub struct Surface(pub std::collections::BTreeMap<String, usize>);

impl Surface {
    pub(super) fn observe(&mut self, n: Node, source: &str) {
        let line = n.start_position().row + 1;
        let mut add = |name: Node| {
            if matches!(name.kind(), "identifier" | "type_identifier") {
                self.0.insert(source[name.byte_range()].to_owned(), line);
            }
        };
        match n.kind() {
            "export_statement" if n.parent().is_some_and(|p| p.kind() == "program") => {
                if n.children(&mut n.walk())
                    .any(|child| child.kind() == "default")
                {
                    self.0.insert("default".into(), line);
                } else if let Some(decl) = n.child_by_field_name("declaration") {
                    if let Some(name) = decl.child_by_field_name("name") {
                        add(name)
                    }
                    for item in decl.named_children(&mut decl.walk()) {
                        if item.kind() == "variable_declarator"
                            && let Some(name) = item.child_by_field_name("name")
                        {
                            add(name)
                        }
                    }
                } else {
                    for clause in n
                        .named_children(&mut n.walk())
                        .filter(|c| c.kind() == "export_clause")
                    {
                        for item in clause.named_children(&mut clause.walk()) {
                            if let Some(name) = item
                                .child_by_field_name("alias")
                                .or_else(|| item.child_by_field_name("name"))
                            {
                                add(name)
                            }
                        }
                    }
                }
            }
            "function_definition" | "class_definition"
                if n.parent().is_some_and(|p| {
                    p.kind() == "module"
                        || (p.kind() == "decorated_definition"
                            && p.parent().is_some_and(|t| t.kind() == "module"))
                }) && let Some(name) = n.child_by_field_name("name")
                    && !source[name.byte_range()].starts_with('_') =>
            {
                add(name)
            }
            _ => {}
        }
    }
}

impl WebSyntax {
    pub fn surface(&mut self, file: &str, source: &str) -> Result<Surface> {
        let mut names = Surface::default();
        self.inspect(file, source, &Config::default(), |_, n| {
            names.observe(n, source)
        })?;
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_and_limits_are_syntax_aware() {
        let src = r#"// test.skip('no')
export { total } from './cart.js';
const key = require('../key');
const get = async () => {
    return await import('./data');
};
try {} catch { report(); }
"#;
        let result = WebSyntax::default()
            .review("a.ts", src, &Config::default(), Some(2))
            .unwrap();
        let names: Vec<_> = result.imports.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["./cart.js", "../key", "./data"]);
        assert_eq!(result.functions, 1);
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].rule, "budget.function-lines");
    }

    #[test]
    fn a_dynamic_import_can_have_a_comment_and_backticks() {
        let names = |source: &str| {
            let result = WebSyntax::default()
                .review("a.ts", source, &Config::default(), None)
                .unwrap();
            let names: Vec<_> = result.imports.into_iter().map(|i| i.name).collect();
            names.join(" ")
        };
        for source in [
            "const a = import(/* webpackChunkName: \"a\" */ './a');",
            "const a = import(/* one */ /* two */\n  // three\n  \"./a\" /* four */);",
            "const a = import(`./a`);",
            "const a = import(/* one */ `./a`);",
            "const a = require(/* one */ './a');",
            "const a = require(`./a`);",
            "const a = import('./a', { with: { type: 'json' } });",
        ] {
            assert_eq!(names(source), "./a", "{source}");
        }
        for source in [
            "const a = import(`./${b}`);",
            "const a = import(`./a${b}`);",
            "const a = import(/* './a' */ b);",
            "const a = import(b, './a');",
            "const a = import(b`./a`);",
            "const a = require('./a' + b);",
            "const a = require(/* './a' */);",
            "const a = require();",
        ] {
            assert_eq!(names(source), "", "{source}");
        }
    }

    #[test]
    fn a_dot_is_a_path_and_a_hidden_name_is_not() {
        for (name, relative) in [
            (".", true),
            ("..", true),
            ("./", true),
            ("../..", true),
            ("./a", true),
            ("...", false),
            (".hidden", false),
            ("..hidden/a", false),
            ("a", false),
        ] {
            for source in [
                format!("import a from '{name}';"),
                format!("export * from '{name}';"),
                format!("const a = require('{name}');"),
                format!("const a = await import('{name}');"),
            ] {
                let result = WebSyntax::default()
                    .review("a.ts", &source, &Config::default(), None)
                    .unwrap();
                let names: Vec<_> = result.imports.iter().map(|i| i.name.as_str()).collect();
                let expected = if relative { vec![name] } else { vec![] };
                assert_eq!(names, expected, "{source}");
            }
        }
    }

    #[test]
    fn an_import_that_only_the_compiler_reads_is_marked() {
        for (source, types) in [
            ("import type { A } from './a';", true),
            ("import type A from './a';", true),
            ("import { type A, type B } from './a';", true),
            ("export type { A } from './a';", true),
            ("let a: typeof import('./a');", true),
            ("let a: typeof import('./a').b.c;", true),
            ("let a: typeof import('./a').b<C>;", true),
            ("let a: typeof import('./a')['b'];", true),
            ("let a: import('./a');", true),
            ("let a: B | import('./a').C;", true),
            ("let a: B<import('./a')>;", true),
            ("type A = import('./a').B;", true),
            ("class A implements import('./a').B {}", true),
            ("const a = b as import('./a').C;", true),
            ("const a = b satisfies import('./a').C;", true),
            ("import { type A, b } from './a';", false),
            ("import b, { type A } from './a';", false),
            ("import {} from './a';", false),
            ("import './a';", false),
            ("export * from './a';", false),
            ("const a = await import('./a');", false),
            ("const a = import('./a').b<C>;", false),
            ("const a = import('./a').b as C;", false),
            ("const a = import('./a').b satisfies C;", false),
            ("class A extends import('./a').B {}", false),
        ] {
            let result = WebSyntax::default()
                .review("a.ts", source, &Config::default(), None)
                .unwrap();
            let found: Vec<_> = result.imports.iter().map(|i| i.types).collect();
            assert_eq!(found, [types], "{source}");
        }
    }
}
