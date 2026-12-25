//! Single-operator changes to exercise a project's own tests.
use super::{Config, WebSyntax};
use anyhow::Result;
use std::ops::Range;

pub struct Mutation<R = &'static str> {
    pub span: Range<usize>,
    pub line: usize,
    pub column: usize,
    pub kind: &'static str,
    pub replacement: R,
    pub guidance: &'static str,
}

fn operator(token: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let edge = "Assert the exact boundary and inputs on both sides.";
    let equality = "Exercise both matching and non-matching inputs.";
    let logic = "Test each condition independently and in combination.";
    let math = "Assert an exact result with distinct nonzero operands.";
    Some(match token {
        ">" => ("boundary", ">=", edge),
        ">=" => ("boundary", ">", edge),
        "<" => ("boundary", "<=", edge),
        "<=" => ("boundary", "<", edge),
        "===" => ("equality", "!==", equality),
        "!==" => ("equality", "===", equality),
        "==" => ("equality", "!=", equality),
        "!=" => ("equality", "==", equality),
        "and" => ("logic", "or", logic),
        "or" => ("logic", "and", logic),
        "&&" => ("logic", "||", logic),
        "||" => ("logic", "&&", logic),
        "+" => ("arithmetic", " - ", math),
        "-" => ("arithmetic", " + ", math),
        "*" => ("arithmetic", " / ", math),
        "/" => ("arithmetic", " * ", math),
        _ => return None,
    })
}

impl Mutation {
    pub fn into_owned(self) -> Mutation<String> {
        Mutation {
            span: self.span,
            line: self.line,
            column: self.column,
            kind: self.kind,
            replacement: self.replacement.to_owned(),
            guidance: self.guidance,
        }
    }

    pub(super) fn at(node: tree_sitter::Node, source: &str) -> Option<Self> {
        let (kind, replacement, guidance) = operator(&source[node.byte_range()])?;
        let pos = node.start_position();
        Some(Self {
            span: node.byte_range(),
            line: pos.row + 1,
            column: pos.column + 1,
            kind,
            replacement,
            guidance,
        })
    }
}

impl WebSyntax {
    /// Count all eligible sites, retaining at most the requested number per file.
    pub fn mutations(
        &mut self,
        file: &str,
        source: &str,
        limit: usize,
    ) -> Result<(usize, Vec<Mutation>)> {
        let mut sites = vec![];
        let mut count = 0;
        self.visit_mutations(file, source, |site| {
            count += 1;
            if sites.len() < limit {
                sites.push(site);
            }
        })?;
        Ok((count, sites))
    }

    pub fn visit_mutations(
        &mut self,
        file: &str,
        source: &str,
        mut visit: impl FnMut(Mutation),
    ) -> Result<()> {
        self.inspect(file, source, &Config::default(), |_, node| {
            // Visit the operator token itself so nested expressions stay in source order.
            if node.is_named()
                || node
                    .parent()
                    .is_none_or(|n| n.kind() != "binary_expression")
            {
                return;
            }
            if let Some(site) = Mutation::at(node, source) {
                visit(site);
            }
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_mutates_operators_in_real_expressions_in_source_order() {
        let mut adapter = WebSyntax::default();
        let text =
            "// a > 9\nconst x = '<'; const f = (a:number,b:number) => a>=10 && a!==b || a+-b<0;";
        let (count, sites) = adapter.mutations("app.ts", text, 4).unwrap();
        assert_eq!(count, 6);
        assert_eq!(
            sites
                .iter()
                .map(|m| &text[m.span.clone()])
                .collect::<Vec<_>>(),
            [">=", "&&", "!==", "||"]
        );
        for site in sites {
            let mut mutated = text.to_owned();
            mutated.replace_range(site.span, site.replacement);
            adapter.mutations("app.ts", &mutated, 1).unwrap();
        }
        assert!(adapter.mutations("app.js", "const x =", 4).is_err());
    }
}
