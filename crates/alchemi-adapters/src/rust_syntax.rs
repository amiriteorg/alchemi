//! Retry known tree-sitter grammar gaps only after syn accepts the whole file.
//! The shadow text is never compiled. Keep every byte offset and line number so
//! dependency and test checks still read their evidence from the original.
use anyhow::{Context, Result, ensure};
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use std::{ops::Range, thread};
use syn::{
    Attribute, Expr, Token, Type, TypeParamBound, WherePredicate,
    punctuated::{Pair, Punctuated},
    spanned::Spanned,
    visit::{self, Visit},
};
use tree_sitter::{Parser, Tree};

/// syn goes a few calls deeper for a token inside of others. 43,000 files with
/// 17 million lines had at most 8,323 open tokens, and those that need syn 289.
const OPEN: usize = 1000;
/// It needs up to 6 KB for one of them, or 40 KB in a build for tests.
const STACK: usize = 64 << 20;
/// It also needs about a KB of memory for each token of a file.
const TOKENS: usize = 250_000;

/// A `cfg` attribute that the tree does not show.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hidden {
    /// Its end. The next node is what it is on.
    pub from: usize,
    /// The condition itself, such as `feature = "a"`.
    pub when: Range<usize>,
    pub line: usize,
}

/// A file as the grammar reads it.
pub(crate) struct Read {
    pub tree: Tree,
    /// In the order of the source.
    pub hidden: Vec<Hidden>,
}

struct Shadow<'s> {
    source: &'s [u8],
    text: Vec<u8>,
    hidden: Vec<Hidden>,
}

/// From the start of one token to the end of another.
fn both(open: Span, close: Span) -> Range<usize> {
    open.byte_range().start..close.byte_range().end
}

/// The words for types that can also name something else.
fn primitive(name: &syn::Ident) -> bool {
    const SIZES: [&str; 6] = ["8", "16", "32", "64", "128", "size"];
    let name = name.to_string();
    matches!(name.as_str(), "bool" | "char" | "f32" | "f64" | "str")
        || name
            .strip_prefix(['i', 'u'])
            .is_some_and(|size| SIZES.contains(&size))
}

/// Whether the last word of an expression is a type, so that the grammar takes
/// the `<` of `a as T <= b` for the start of its arguments.
fn ends_with_type(mut expr: &Expr) -> bool {
    loop {
        expr = match expr {
            Expr::Cast(_) => return true,
            Expr::Binary(binary) => &binary.right,
            _ => return false,
        }
    }
}

impl Shadow<'_> {
    fn blank(&mut self, range: Range<usize>) {
        for byte in &mut self.text[range] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
    }

    /// Put a plain name where something else was, unless all of it is gone.
    fn name(&mut self, range: Range<usize>) {
        let start = range.start;
        if self.text[start] != b' ' {
            self.blank(range);
            self.text[start] = b'T';
        }
    }

    /// Make a name from a word that means something to the grammar.
    fn plain(&mut self, word: &syn::Ident) {
        self.text[word.span().byte_range().start].make_ascii_uppercase();
    }

    /// Take the attributes from something and remember its conditions.
    fn hide(&mut self, attributes: &[Attribute]) {
        for attribute in attributes {
            let sign = attribute.pound_token.span;
            let range = both(sign, attribute.bracket_token.span.close());
            // This stands for a comment, which can be anywhere.
            if self.source[range.start] != b'#' {
                continue;
            }
            if let syn::Meta::List(list) = &attribute.meta
                && list.path.is_ident("cfg")
            {
                let span = list.delimiter.span();
                self.hidden.push(Hidden {
                    from: range.end,
                    when: span.open().byte_range().end..span.close().byte_range().start,
                    line: sign.start().line,
                });
            }
            self.blank(range);
        }
    }

    /// Take the types from a name, such as `::<A, B>`.
    fn types(&mut self, types: &syn::AngleBracketedGenericArguments) {
        let first = types
            .colon2_token
            .map_or(types.lt_token.span, |sign| sign.spans[0]);
        self.blank(both(first, types.gt_token.span));
    }

    /// The grammar wants a bound on each side of a sign.
    fn bounds(&mut self, colon: Option<Token![:]>, bounds: &Punctuated<TypeParamBound, Token![+]>) {
        if let Some(colon) = colon
            && bounds.is_empty()
        {
            self.blank(colon.span.byte_range());
        } else if let Some(Pair::Punctuated(_, plus)) = bounds.pairs().next_back() {
            self.blank(plus.span.byte_range());
        }
    }

    /// The one sign in a macro call that the grammar does not know.
    fn signs(&mut self, tokens: &TokenStream) {
        for token in tokens.clone() {
            match token {
                TokenTree::Group(group) => self.signs(&group.stream()),
                TokenTree::Punct(sign) if sign.as_char() == '~' => {
                    self.blank(sign.span().byte_range());
                }
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Shadow<'_> {
    fn visit_ident(&mut self, name: &'ast syn::Ident) {
        if ["default", "gen", "raw", "union"]
            .iter()
            .any(|word| name == word)
        {
            self.plain(name);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.hide(attributes(expr));
        visit::visit_expr(self, expr);
    }

    fn visit_expr_binary(&mut self, binary: &'ast syn::ExprBinary) {
        if let syn::BinOp::Le(sign) = &binary.op
            && ends_with_type(&binary.left)
        {
            let range = both(sign.spans[0], sign.spans[1]);
            self.text[range].copy_from_slice(b"==");
        }
        visit::visit_expr_binary(self, binary);
    }

    fn visit_expr_break(&mut self, expr: &'ast syn::ExprBreak) {
        if let Some(Expr::Reference(value)) = expr.expr.as_deref()
            && let Some(word) = &value.mutability
        {
            self.blank(both(value.and_token.span, word.span));
        }
        visit::visit_expr_break(self, expr);
    }

    /// `f32::<_, Error>(size)` can also be a function.
    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        if let [part] = Vec::from_iter(&expr.path.segments)[..]
            && !part.arguments.is_none()
            && primitive(&part.ident)
        {
            self.plain(&part.ident);
        }
        visit::visit_expr_path(self, expr);
    }

    /// `a..[b, c][d]` needs another sign in front of the bracket.
    fn visit_expr_range(&mut self, expr: &'ast syn::ExprRange) {
        if let syn::RangeLimits::HalfOpen(dots) = &expr.limits {
            let range = both(dots.spans[0], dots.spans[1]);
            let (start, after) = (range.start, &self.source[range.end..]);
            if after.trim_ascii_start().starts_with(b"[") {
                self.blank(range);
                if expr.start.is_some() {
                    self.text[start] = b'+';
                }
            }
        }
        visit::visit_expr_range(self, expr);
    }

    /// `A { a, .. } = b` assigns to the parts of something.
    fn visit_expr_struct(&mut self, expr: &'ast syn::ExprStruct) {
        if let (Some(dots), None) = (&expr.dot2_token, &expr.rest) {
            self.blank(both(dots.spans[0], dots.spans[1]));
        }
        visit::visit_expr_struct(self, expr);
    }

    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        self.hide(&field.attrs);
        if let syn::Member::Unnamed(index) = &field.member {
            self.name(index.span.byte_range());
        }
        visit::visit_field_pat(self, field);
    }

    /// `let Range::<A> { start, end } = b`
    fn visit_pat_struct(&mut self, pattern: &'ast syn::PatStruct) {
        for part in &pattern.path.segments {
            if let syn::PathArguments::AngleBracketed(types) = &part.arguments {
                self.types(types);
            }
        }
        visit::visit_pat_struct(self, pattern);
    }

    fn visit_pat_type(&mut self, parameter: &'ast syn::PatType) {
        self.hide(&parameter.attrs);
        visit::visit_pat_type(self, parameter);
    }

    fn visit_receiver(&mut self, receiver: &'ast syn::Receiver) {
        self.hide(&receiver.attrs);
        visit::visit_receiver(self, receiver);
    }

    fn visit_signature(&mut self, signature: &'ast syn::Signature) {
        if let syn::Safety::Safe(word) = &signature.safety {
            self.blank(word.span.byte_range());
        }
        visit::visit_signature(self, signature);
    }

    fn visit_named_arg(&mut self, argument: &'ast syn::NamedArg) {
        self.hide(&argument.attrs);
        visit::visit_named_arg(self, argument);
    }

    fn visit_type_impl_trait(&mut self, ty: &'ast syn::TypeImplTrait) {
        self.bounds(None, &ty.bounds);
        visit::visit_type_impl_trait(self, ty);
    }

    fn visit_type_infer(&mut self, ty: &'ast syn::TypeInfer) {
        self.name(ty.underscore_token.span.byte_range());
    }

    fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
        for part in &path.path.segments {
            if let syn::PathArguments::AngleBracketed(types) = &part.arguments
                && let Some(sign) = &types.colon2_token
            {
                self.blank(both(sign.spans[0], sign.spans[1]));
            }
        }
        visit::visit_type_path(self, path);
    }

    fn visit_type_trait_object(&mut self, ty: &'ast syn::TypeTraitObject) {
        if let Some(Pair::Punctuated(TypeParamBound::Lifetime(first), plus)) =
            ty.bounds.pairs().next()
            && ty.dyn_token.is_some()
        {
            self.blank(both(first.apostrophe, plus.span));
        } else {
            self.bounds(None, &ty.bounds);
        }
        visit::visit_type_trait_object(self, ty);
    }

    fn visit_angle_bracketed_generic_arguments(
        &mut self,
        types: &'ast syn::AngleBracketedGenericArguments,
    ) {
        if types.args.is_empty() {
            self.types(types);
        }
        visit::visit_angle_bracketed_generic_arguments(self, types);
    }

    fn visit_generic_argument(&mut self, argument: &'ast syn::GenericArgument) {
        if let syn::GenericArgument::Const(Expr::Lit(value)) = argument {
            let start = value.lit.span().byte_range().start;
            if self.source[start] == b'-' {
                self.blank(start..start + 1);
            }
        }
        visit::visit_generic_argument(self, argument);
    }

    fn visit_generics(&mut self, generics: &'ast syn::Generics) {
        if let (Some(open), Some(close)) = (&generics.lt_token, &generics.gt_token)
            && generics.params.is_empty()
        {
            self.blank(both(open.span, close.span));
        }
        visit::visit_generics(self, generics);
    }

    fn visit_type_param(&mut self, parameter: &'ast syn::TypeParam) {
        self.bounds(parameter.colon_token, &parameter.bounds);
        visit::visit_type_param(self, parameter);
    }

    fn visit_where_clause(&mut self, clause: &'ast syn::WhereClause) {
        for pair in clause.predicates.pairs() {
            let empty = match pair.value() {
                WherePredicate::Lifetime(one) => one.bounds.is_empty(),
                WherePredicate::Type(one) => one.bounds.is_empty(),
                _ => false,
            };
            if empty {
                self.blank(pair.span().byte_range());
            }
        }
        visit::visit_where_clause(self, clause);
    }

    fn visit_predicate_type(&mut self, predicate: &'ast syn::PredicateType) {
        match &predicate.bounded_ty {
            Type::Macro(ty) => {
                self.name(both(ty.mac.path.span(), ty.mac.delimiter.span().close()));
            }
            Type::Tuple(ty) if ty.elems.is_empty() => {
                self.name(ty.paren_token.span.join().byte_range());
            }
            _ => {}
        }
        self.bounds(None, &predicate.bounds);
        visit::visit_predicate_type(self, predicate);
    }

    fn visit_trait_item_type(&mut self, item: &'ast syn::TraitItemType) {
        self.bounds(item.colon_token, &item.bounds);
        visit::visit_trait_item_type(self, item);
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.bounds(item.colon_token, &item.supertraits);
        visit::visit_item_trait(self, item);
    }

    /// `struct A<T> where T: B;`
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        visit::visit_item_struct(self, item);
        if let (syn::Fields::Unit, Some(bounds)) = (&item.fields, &item.generics.where_clause)
            && let Some(end) = &item.semi_token
        {
            let start = bounds.where_token.span.byte_range().start;
            self.blank(start..end.span.byte_range().start);
        }
    }

    fn visit_foreign_item_type(&mut self, item: &'ast syn::ForeignItemType) {
        if !matches!(item.vis, syn::Visibility::Inherited) {
            self.blank(item.vis.span().byte_range());
        }
        visit::visit_foreign_item_type(self, item);
    }

    /// No check reads the rules of a macro.
    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if item.ident.is_some() {
            let span = item.mac.delimiter.span();
            self.blank(span.open().byte_range().end..span.close().byte_range().start);
        } else {
            visit::visit_item_macro(self, item);
        }
    }

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        if let Some(name) = call.path.get_ident()
            && (primitive(name) || name == "try")
        {
            self.plain(name);
        }
        self.signs(&call.tokens);
        visit::visit_macro(self, call);
    }
}

/// The attributes of an expression, whatever its kind.
fn attributes(expr: &Expr) -> &[Attribute] {
    match expr {
        Expr::Array(one) => &one.attrs,
        Expr::Assign(one) => &one.attrs,
        Expr::Async(one) => &one.attrs,
        Expr::Await(one) => &one.attrs,
        Expr::Binary(one) => &one.attrs,
        Expr::Block(one) => &one.attrs,
        Expr::Break(one) => &one.attrs,
        Expr::Call(one) => &one.attrs,
        Expr::Cast(one) => &one.attrs,
        Expr::Closure(one) => &one.attrs,
        Expr::Const(one) => &one.attrs,
        Expr::Continue(one) => &one.attrs,
        Expr::Field(one) => &one.attrs,
        Expr::ForLoop(one) => &one.attrs,
        Expr::If(one) => &one.attrs,
        Expr::Index(one) => &one.attrs,
        Expr::Lit(one) => &one.attrs,
        Expr::Loop(one) => &one.attrs,
        Expr::Macro(one) => &one.attrs,
        Expr::Match(one) => &one.attrs,
        Expr::MethodCall(one) => &one.attrs,
        Expr::Paren(one) => &one.attrs,
        Expr::Path(one) => &one.attrs,
        Expr::Range(one) => &one.attrs,
        Expr::Reference(one) => &one.attrs,
        Expr::Repeat(one) => &one.attrs,
        Expr::Return(one) => &one.attrs,
        Expr::Struct(one) => &one.attrs,
        Expr::Try(one) => &one.attrs,
        Expr::Tuple(one) => &one.attrs,
        Expr::Unary(one) => &one.attrs,
        Expr::Unsafe(one) => &one.attrs,
        Expr::While(one) => &one.attrs,
        _ => &[],
    }
}

/// Whether something new begins after a block and not the rest of what it is in.
fn begins(next: Option<&TokenTree>) -> bool {
    match next {
        Some(TokenTree::Ident(word)) => !["as", "else", "in"].iter().any(|one| word == one),
        Some(TokenTree::Punct(sign)) => sign.as_char() == '#',
        _ => false,
    }
}

/// Refuse tokens that syn could need too much stack or memory for. A token can
/// only be inside of those since the last separator in each group around it.
fn bounded(tokens: TokenStream, around: usize, all: &mut usize) -> Result<()> {
    let (mut open, mut attribute) = (around, None);
    // The comma in `A<B, C>` or `|a, b|` separates nothing.
    let mut inside = false;
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        *all += 1;
        open += 1;
        ensure!(*all <= TOKENS, "too many Rust tokens");
        ensure!(open <= OPEN, "Rust nesting limit exceeded");
        match token {
            TokenTree::Punct(sign) => match sign.as_char() {
                ';' => (open, inside) = (around, false),
                ',' if !inside => open = around,
                '<' | '|' => inside = true,
                '#' => {
                    attribute = Some(open - 1);
                    continue;
                }
                _ => {}
            },
            TokenTree::Group(group) => {
                bounded(group.stream(), open, all)?;
                if let Some(before) = attribute {
                    open = before;
                } else if group.delimiter() == Delimiter::Brace && begins(tokens.peek()) {
                    (open, inside) = (around, false);
                }
            }
            _ => {}
        }
        attribute = None;
    }
    Ok(())
}

/// The text for the grammar, and what it does not say.
fn shadow(source: &str) -> Result<(Vec<u8>, Vec<Hidden>)> {
    let tokens: TokenStream = source.parse().ok().context("unsupported Rust syntax")?;
    bounded(tokens.clone(), 0, &mut 0)?;
    let file: syn::File = syn::parse2(tokens).context("unsupported Rust syntax")?;
    let mut shadow = Shadow {
        source: source.as_bytes(),
        text: source.as_bytes().to_vec(),
        hidden: Vec::new(),
    };
    shadow.visit_file(&file);
    let Shadow {
        text, mut hidden, ..
    } = shadow;
    hidden.sort_by_key(|one| one.from);
    Ok((text, hidden))
}

pub(crate) fn parse(parser: &mut Parser, source: &str) -> Result<Read> {
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    let mut read =
        |text: &[u8]| crate::parse(parser, text, crate::TIME).context("Rust parse cancelled");
    let tree = read(source.as_bytes())?;
    if !tree.root_node().has_error() {
        let hidden = Vec::new();
        return Ok(Read { tree, hidden });
    }
    // This thread also takes all that proc_macro2 keeps about the text with it.
    let (text, hidden) = thread::scope(|scope| {
        let thread = thread::Builder::new().stack_size(STACK);
        let thread = thread.spawn_scoped(scope, || shadow(source))?;
        let done = thread.join();
        done.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })?;
    let tree = read(&text)?;
    ensure!(!tree.root_node().has_error(), "unsupported Rust syntax");
    Ok(Read { tree, hidden })
}
