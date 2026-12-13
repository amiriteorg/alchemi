//! Additional audit signals collected during the same traversal as the scan rules.
use super::{Config, Finding, Node, Result, WebSyntax};
use alchemi_core::audit::{Issue, Priority};

#[derive(Default)]
pub struct Review {
    pub imports: Vec<String>,
    pub functions: usize,
    pub issues: Vec<Issue>,
    pub findings: Vec<Finding>,
}

fn import(node: Node, source: &str) -> Option<String> {
    let literal = match node.kind() {
        "import_statement" | "export_statement" => node.child_by_field_name("source")?,
        "call_expression"
            if matches!(
                &source[node.child_by_field_name("function")?.byte_range()],
                "require" | "import"
            ) =>
        {
            node.child_by_field_name("arguments")?.named_child(0)?
        }
        _ => return None,
    };
    if literal.kind() != "string" {
        return None;
    }
    let path = &source[literal.start_byte() + 1..literal.end_byte() - 1];
    (path.starts_with("./") || path.starts_with("../")).then(|| path.to_owned())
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

impl WebSyntax {
    pub fn review(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        max_lines: Option<usize>,
    ) -> Result<Review> {
        let mut review = Review::default();
        review.findings = self.inspect(file, source, config, |node| {
            review.observe(node, file, source, max_lines);
        })?;
        Ok(review)
    }
}

impl Review {
    pub(super) fn observe(
        &mut self,
        node: Node,
        file: &str,
        source: &str,
        max_lines: Option<usize>,
    ) {
        if let Some(path) = import(node, source) {
            self.imports.push(path);
        }
        let line = node.start_position().row + 1;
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
                add(
                    Priority::Review,
                    "quality.empty-catch",
                    "An error disappears silently",
                    "This exception handler only passes.".into(),
                    "Handle the failure or rethrow it and add a failure-path test.",
                );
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
                if node.child_by_field_name("function").is_some_and(|n| {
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
        assert_eq!(result.imports, ["./cart.js", "../key", "./data"]);
        assert_eq!(result.functions, 1);
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].rule, "budget.function-lines");
    }
}
