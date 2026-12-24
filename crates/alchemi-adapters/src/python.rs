//! Syntax-only Python review, mutation selection and numeric boundary edits.
pub(crate) mod appends;
pub mod embedded;
mod file_loads;
pub mod inspections;
pub(super) use file_loads::extract as file_imports;

use super::{
    Node, Parser, Result, Tree, above,
    challenge::Mutation,
    repair::Edit,
    review::{Import, Review},
    visit,
};
use anyhow::{Context, ensure};

#[derive(Default)]
pub struct PythonSyntax {
    parser: Parser,
}

fn name(node: Node, source: &str) -> String {
    let n = node.child_by_field_name("name").unwrap_or(node);
    source[n.byte_range()].split_whitespace().collect()
}

pub(super) fn imports(
    node: Node,
    source: &str,
    out: &mut Vec<String>,
    remaining: &mut usize,
    search: &Option<(std::ops::Range<usize>, String)>,
) {
    let root = search
        .as_ref()
        .filter(|(span, _)| span.contains(&node.start_byte()));
    // Limit expansion of a shared module prefix across a long list of imported names.
    let mut push = |value: String| {
        let value = if let Some((_, dir)) = root
            && !value.starts_with('.')
        {
            format!("root:{dir}:{value}")
        } else {
            value
        };
        if let Some(size) = remaining.checked_sub(value.len() + 1) {
            *remaining = size;
            out.push(value);
            true
        } else {
            *remaining = 0;
            false
        }
    };
    let base = node
        .child_by_field_name("module_name")
        .map(|n| name(n, source))
        .unwrap_or_default();
    if !base.is_empty() && !push(base.clone()) {
        return;
    }
    for item in node.children_by_field_name("name", &mut node.walk()) {
        let part = name(item, source);
        let sep = if base.is_empty() || base.ends_with('.') {
            ""
        } else {
            "."
        };
        if !push(format!("{base}{sep}{part}")) {
            break;
        }
    }
}

// Python never runs what is below "if TYPE_CHECKING:".
pub(crate) fn type_checking(root: Node, node: Node, source: &str) -> bool {
    let mut at = node;
    above(root, node).any(|parent| {
        let part = std::mem::replace(&mut at, parent);
        parent.kind() == "if_statement"
            && parent.child_by_field_name("consequence") == Some(part)
            && parent.child_by_field_name("condition").is_some_and(|test| {
                source[test.byte_range()].rsplit('.').next() == Some("TYPE_CHECKING")
            })
    })
}

impl PythonSyntax {
    fn tree(&mut self, source: &str) -> Result<Tree> {
        self.parser
            .set_language(&tree_sitter_python::LANGUAGE.into())?;
        let tree = crate::parse(&mut self.parser, source.as_bytes(), crate::TIME)
            .context("Python parse cancelled")?;
        ensure!(
            !tree.root_node().has_error(),
            "invalid or unsupported Python syntax"
        );
        Ok(tree)
    }

    fn inspect(&mut self, source: &str, observe: impl FnMut(Node)) -> Result<()> {
        visit(self.tree(source)?.root_node(), observe);
        Ok(())
    }

    pub fn review(&mut self, file: &str, source: &str, max_lines: Option<usize>) -> Result<Review> {
        let mut review = Review::default();
        let mut remaining = 2 * 1024 * 1024;
        let mut search = None;
        let tree = self.tree(source)?;
        let root = tree.root_node();
        visit(root, |node| {
            if node.kind() == "module" {
                let links = file_imports(node, source, &mut remaining);
                search = links.search;
                let types = false;
                let files = links.files.into_iter();
                review
                    .imports
                    .extend(files.map(|(name, line)| Import { name, line, types }));
            }
            if matches!(node.kind(), "import_statement" | "import_from_statement") {
                let mut names = vec![];
                imports(node, source, &mut names, &mut remaining, &search);
                let line = node.start_position().row + 1;
                let types = type_checking(root, node, source);
                let names = names.into_iter();
                review
                    .imports
                    .extend(names.map(|name| Import { name, line, types }));
            }
            review.observe(root, node, file, source, max_lines);
        });
        ensure!(remaining > 0, "Python import graph exceeds size limit");
        Ok(review)
    }

    pub fn mutations(&mut self, source: &str, limit: usize) -> Result<(usize, Vec<Mutation>)> {
        let mut sites = vec![];
        let mut count = 0;
        self.visit_mutations(source, |site| {
            count += 1;
            if sites.len() < limit {
                sites.push(site);
            }
        })?;
        Ok((count, sites))
    }

    pub fn visit_mutations(&mut self, source: &str, mut visit: impl FnMut(Mutation)) -> Result<()> {
        self.inspect(source, |n| {
            if !n.is_named()
                && n.parent().is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "comparison_operator" | "binary_operator" | "boolean_operator"
                    )
                })
                && let Some(site) = Mutation::at(n, source)
            {
                visit(site);
            }
        })?;
        Ok(())
    }

    /// Rebind a local name instead of sorting the caller's list in place.
    pub fn copying_sorts(&mut self, source: &str) -> Result<Vec<Edit>> {
        let mut edits = vec![];
        self.inspect(source, |n| {
            if n.kind() == "call"
                && edits.len() < 6
                && n.parent()
                    .is_some_and(|p| p.kind() == "expression_statement")
                && let Some(f) = n.child_by_field_name("function")
                && f.kind() == "attribute"
                && let Some(obj) = f.child_by_field_name("object")
                && obj.kind() == "identifier"
                && &source[obj.end_byte()..n.end_byte()] == ".sort()"
            {
                let name = &source[obj.byte_range()];
                edits.push(Edit {
                    span: n.byte_range(),
                    replacement: format!("{name} = sorted({name})"),
                });
            }
        })?;
        Ok(edits)
    }

    pub fn candidates(&mut self, source: &str, numbers: &[f64]) -> Result<Vec<Edit>> {
        let mut edits = vec![];
        self.inspect(source, |n| {
            if edits.len() >= 6
                || n.is_named()
                || !n
                    .parent()
                    .is_some_and(|p| p.kind() == "comparison_operator")
            {
                return;
            }
            if let Some(site) = Mutation::at(n, source)
                && site.kind == "boundary"
                && [n.prev_named_sibling(), n.next_named_sibling()]
                    .into_iter()
                    .flatten()
                    .any(|operand| {
                        matches!(operand.kind(), "integer" | "float")
                            && source[operand.byte_range()]
                                .replace('_', "")
                                .parse::<f64>()
                                .is_ok_and(|v| numbers.contains(&v))
                    })
            {
                edits.push(Edit {
                    span: site.span,
                    replacement: site.replacement.into(),
                });
            }
        })?;
        Ok(edits)
    }
}

impl PythonSyntax {
    pub fn surface(&mut self, source: &str) -> Result<super::review::Surface> {
        let mut names = super::review::Surface::default();
        self.inspect(source, |n| names.observe(n, source))?;
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_risk_flags_and_edits_are_syntax_aware() {
        let src = "import os, shop.cart as c\nfrom ..prices import rate as cost\n# x <= 10\ndef f(x):\n    try:\n        if 1 <= x < 10 and x != 3:\n            return x*2\n    except ValueError:\n        pass\n    raise NotImplementedError()\n";
        let mut py = PythonSyntax::default();
        let review = py.review("a.py", src, Some(3)).unwrap();
        assert_eq!(review.functions, 1);
        let names: Vec<_> = review.imports.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["os", "shop.cart", "..prices", "..prices.rate"]);
        assert_eq!(
            review
                .issues
                .iter()
                .map(|i| i.rule.as_str())
                .collect::<Vec<_>>(),
            [
                "budget.function-lines",
                "quality.empty-catch",
                "quality.stub"
            ]
        );
        let (count, sites) = py.mutations(src, 3).unwrap();
        assert_eq!(count, 5);
        assert_eq!(
            sites
                .iter()
                .map(|s| &src[s.span.clone()])
                .collect::<Vec<_>>(),
            ["<=", "<", "and"]
        );
        let candidates = py.candidates(src, &[10.0]).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].replacement, "<=");
    }

    #[test]
    fn an_import_that_only_a_type_checker_reads_is_marked() {
        let source = "import typing\nif typing.TYPE_CHECKING:\n    from a import A\nelif x:\n    import b\nelse:\n    import c\nif TYPE_CHECKING:\n    try:\n        import d\n    except ImportError:\n        pass\nif not TYPE_CHECKING:\n    import e\n";
        let review = PythonSyntax::default().review("a.py", source, None);
        let imports = review.unwrap().imports;
        let types = imports.iter().filter(|i| i.types).map(|i| i.name.as_str());
        assert_eq!(types.collect::<Vec<_>>(), ["a", "a.A", "d"]);
        assert_eq!(imports.len(), 7);
    }
}
