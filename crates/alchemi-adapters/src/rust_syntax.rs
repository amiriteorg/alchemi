//! Retry known tree-sitter grammar gaps only after syn accepts the whole file.
//! The shadow text is never compiled. Keep every byte offset and line number so
//! dependency and test checks still read their evidence from the original.
use anyhow::{Context, Result, ensure};
use syn::visit::{self, Visit};
use tree_sitter::{Parser, Tree};

struct Shadow(Vec<u8>);

impl Shadow {
    fn blank(&mut self, range: std::ops::Range<usize>) {
        for byte in &mut self.0[range] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
    }
}

impl<'ast> Visit<'ast> for Shadow {
    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        for attr in &field.attrs {
            if attr.path().is_ident("cfg") {
                self.blank(
                    attr.pound_token.span.byte_range().start
                        ..attr.bracket_token.span.close().byte_range().end,
                );
            }
        }
        visit::visit_field_pat(self, field);
    }

    fn visit_type_trait_object(&mut self, ty: &'ast syn::TypeTraitObject) {
        if ty.dyn_token.is_some()
            && let Some(syn::punctuated::Pair::Punctuated(
                syn::TypeParamBound::Lifetime(lifetime),
                plus,
            )) = ty.bounds.pairs().next()
        {
            self.blank(lifetime.apostrophe.byte_range().start..plus.spans[0].byte_range().end);
        }
        visit::visit_type_trait_object(self, ty);
    }

    fn visit_type_fn_ptr(&mut self, ty: &'ast syn::TypeFnPtr) {
        for arg in &ty.inputs {
            if let syn::Type::Reference(reference) = &arg.ty
                && let syn::Type::Infer(infer) = reference.elem.as_ref()
            {
                self.0[infer.underscore_token.span.byte_range().start] = b'T';
            }
        }
        visit::visit_type_fn_ptr(self, ty);
    }

    fn visit_expr_range(&mut self, expr: &'ast syn::ExprRange) {
        // Keep the entire indexed expression, including any calls in its index.
        if let Some(syn::Expr::Lit(start)) = expr.start.as_deref()
            && let syn::Lit::Int(zero) = &start.lit
            && zero.base10_digits() == "0"
            && let syn::RangeLimits::HalfOpen(dots) = &expr.limits
            && let Some(syn::Expr::Index(index)) = expr.end.as_deref()
            && matches!(*index.expr, syn::Expr::Array(_))
        {
            self.blank(zero.span().byte_range().start..dots.spans[1].byte_range().end);
        }
        visit::visit_expr_range(self, expr);
    }
}

pub(super) fn parse(parser: &mut Parser, source: &str) -> Result<Tree> {
    let read = |parser: &mut Parser, text: &[u8]| {
        crate::parse(parser, text, crate::TIME).context("Rust parse cancelled")
    };
    let tree = read(parser, source.as_bytes())?;
    if !tree.root_node().has_error() {
        return Ok(tree);
    }
    // syn recursively visits the file. Bound depth before trying the fallback,
    // including for malformed input. Do not strip a shebang or BOM from spans.
    let mut cursor = tree.walk();
    'walk: loop {
        ensure!(cursor.depth() <= 96, "Rust fallback nesting limit exceeded");
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let file = syn::parse_str::<syn::File>(source).context("unsupported Rust syntax")?;
    let mut shadow = Shadow(source.as_bytes().to_vec());
    shadow.visit_file(&file);
    let tree = read(parser, &shadow.0)?;
    ensure!(!tree.root_node().has_error(), "unsupported Rust syntax");
    Ok(tree)
}
