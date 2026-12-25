//! Recognize a repeated linear search in an array deduplication expression.
use super::{Config, Node, WebSyntax, repair::Edit};
use anyhow::Result;

fn field<'a>(node: Node<'a>, name: &str) -> Option<Node<'a>> {
    node.child_by_field_name(name)
}

fn receiver<'a>(node: Node<'a>, method: &str, source: &str) -> Option<Node<'a>> {
    (node.kind() == "member_expression"
        && field(node, "optional_chain").is_none()
        && &source[field(node, "property")?.byte_range()] == method)
        .then_some(())?;
    field(node, "object")
}

fn single_arg(node: Node) -> Option<Node> {
    if node.kind() != "call_expression" || field(node, "optional_chain").is_some() {
        return None;
    }
    let args = field(node, "arguments")?;
    (args.named_child_count() == 1).then_some(())?;
    args.named_child(0)
}

fn identifier<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let id = if node.kind() == "required_parameter" && node.named_child_count() == 1 {
        node.named_child(0)?
    } else {
        node
    };
    (id.kind() == "identifier").then(|| &source[id.byte_range()])
}

fn distinct_count(node: Node, source: &str) -> Option<Edit> {
    let filter = receiver(node, "length", source)?;
    let list = identifier(
        receiver(field(filter, "function")?, "filter", source)?,
        source,
    )?;
    let callback = single_arg(filter)?;
    if callback.kind() != "arrow_function" || callback.child(0)?.kind() == "async" {
        return None;
    }
    let args = field(callback, "parameters")?;
    if args.named_child_count() != 2 {
        return None;
    }
    let item = identifier(args.named_child(0)?, source)?;
    let index = identifier(args.named_child(1)?, source)?;
    if list == item || list == index || item == index {
        return None;
    }
    let body = field(callback, "body")?;
    if body.kind() != "binary_expression" || field(body, "operator")?.kind() != "===" {
        return None;
    }
    let search = field(body, "left")?;
    if identifier(field(body, "right")?, source)? != index
        || identifier(
            receiver(field(search, "function")?, "indexOf", source)?,
            source,
        )? != list
        || identifier(single_arg(search)?, source)? != item
    {
        return None;
    }
    let raw = &source[node.byte_range()];
    if raw.contains(['/', '?']) {
        return None;
    }
    Some(Edit {
        span: node.byte_range(),
        replacement: format!("new Set({list}).size"),
    })
}

impl WebSyntax {
    /// Propose only after a measured scaling failure. The CLI must replay the full contract.
    pub fn distinct_counts(&mut self, file: &str, source: &str) -> Result<Vec<Edit>> {
        let mut edits = vec![];
        let mut shadowed = false;
        self.inspect(file, source, &Config::default(), |_, node| {
            if node.kind() == "identifier" && &source[node.byte_range()] == "Set" {
                shadowed = true;
            }
            if node.kind() == "member_expression"
                && edits.len() < 6
                && let Some(edit) = distinct_count(node, source)
            {
                edits.push(edit);
            }
        })?;
        if shadowed {
            edits.clear();
        }
        Ok(edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_simple_same_array_search_is_a_candidate() {
        let mut syntax = WebSyntax::default();
        let expr = "xs.filter((x,i) => xs.indexOf(x) === i).length";
        for file in ["f.mjs", "f.ts"] {
            let proposed = syntax.distinct_counts(file, expr).unwrap();
            assert_eq!(proposed.len(), 1);
            assert_eq!(proposed[0].replacement, "new Set(xs).size");
        }
        for other in [
            expr.replace("xs.indexOf", "other.indexOf"),
            expr.replace("=== i", "!== i"),
            expr.replace("indexOf(x)", "indexOf(i)"),
            expr.replace("x,i", "xs,i"),
            expr.replace("xs.filter", "xs?.filter"),
            expr.replace("=>", "=> /*keep*/"),
            expr.replace("(x,i)", "async (x,i)"),
            format!("const Set = other; {expr}"),
            format!("'{expr}'"),
        ] {
            assert!(
                syntax.distinct_counts("f.mjs", &other).unwrap().is_empty(),
                "{other}"
            );
        }
    }
}
