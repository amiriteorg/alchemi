//! Valid Rust that the grammar rejects.
use alchemi_adapters::index::Indexer;
use alchemi_core::audit::Issue;
use alchemi_graph::Facts;
use tree_sitter::Parser;

const FORMS: &[&str] = &[
    // Items.
    "extern \"C\" { pub type Opaque; }",
    "extern \"C\" { pub(crate) type Opaque; }",
    "unsafe extern \"C\" { safe fn now() -> u64; }",
    "impl A { pub const default: Self = Self(0); }",
    "macro_rules! m {\n  ($a:ident ~ $b:expr) => {\n    $a ~ $b\n  };\n}",
    "struct A<T> where T: Copy;",
    // Generics and bounds.
    "fn f<>() {} struct A<>(u8);",
    "fn f<T:>(a: T) {}",
    "fn f<T: Copy +>(a: T) {}",
    "fn f<T>() where T: Copy + {}",
    "fn f<T>() where T:, u8: Copy {}",
    "fn f<'a>() where 'a:, u8: Copy {}",
    "fn f() where (): Into<u8> {}",
    "fn f() where T: Into<Vec<T>>, (): Into<u8>, u8: Copy {}",
    "trait A where mac!(Self): Send {}",
    "trait A: where u8: Copy {}",
    "trait A: Copy + {}",
    "trait A { type B: Copy +; }",
    "trait A { type B:; }",
    "fn f(a: impl Copy +) {}",
    // Types.
    "type Hook<'a> = Box<dyn 'a + Fn()>;",
    "type Hook = Box<dyn Fn() + >;",
    "type A = Vec::<u8>;",
    "type A = Small<-5, 5>;",
    "fn f() { let low = |axis: fn(&_) -> f64| axis(&0); }",
    "fn f() { let low: fn(&[_], u8) = g; }",
    "fn f(a: &dyn Fn(&mut _)) {}",
    "fn f(a: raw, b: gen, c: union) {}",
    "fn f(a: gen) {}",
    "fn f(a: union) {}",
    // Expressions.
    "fn f() { for i in 0..[1, 2][n] {} }",
    "fn f() { for i in a()..[1, 2][n] {} }",
    "fn f() { for i in .. [1, 2][n] {} }",
    "fn f() { let a = 0..[1, 2]; }",
    "fn f() -> bool { a as T <= b }",
    "fn f() -> bool { 1 + a as c::T <= b && -a as T <= c }",
    "fn f() { g::<-1>(); }",
    "fn f() { A::<>::new(); }",
    "fn f() { f32::<_>(a); u8::<usize>(b); }",
    "fn f() { input.parse::<raw>(); }",
    "fn f() { match a { raw @ (A | B) => b, _ => c } }",
    "fn f() { A { a, .. } = b; }",
    "fn f() { loop { break &mut a; } }",
    "fn f() { str![[r\"a\"]]; }",
    "fn f() { bool!(a); }",
    "fn f() { usize!(a); isize::<_>(b); }",
    "fn f() { try!(g()); }",
    "fn f() { m!(a ~ b, (c, ~d)); }",
    // Patterns.
    "fn f() { let A { 0: a, 1: b } = c; }",
    "fn f() { let A::<u8> { a, b } = c; }",
    "fn f() { let a::A::<_> { b } = c; }",
    // Attributes.
    "fn f(s: S) { let S { #[cfg(feature = \"abc\")] x, y } = s; }",
    "fn f(#[a] #[b] c: u8) {}",
    "impl A { fn f(#[a] #[b] &self) {} }",
    "fn f() { let a = #[b] c; }",
    "fn f() { let a = (b, #[c] d); }",
    "fn f() { match a { _ => #[b] c() } }",
    "fn f() { loop { break #[a] b; } }",
    "fn f() { g(|| #[a] b); }",
    "type A = fn(#[a] #[b] u8);",
    "const A: u8 = #[b] c;",
];

/// What a review has to find below each of them.
const AFTER: &str = "mod sibling;
#[test] fn probe() { if !ready() { return; } assert!(ok()); }
#[test] fn sample() -> R { let read = || get().unwrap_or(0); let a = read(); let b = a - read(); if b <= 9 { return Err(low()); } Ok(()) }";

fn review(source: &str) -> anyhow::Result<(Facts, Vec<Issue>)> {
    Indexer::default().review_rust("src/lib.rs", source)
}

#[test]
fn forms_that_the_grammar_rejects_are_read() {
    let mut parser = Parser::new();
    let grammar = tree_sitter_rust::LANGUAGE.into();
    parser.set_language(&grammar).unwrap();
    for form in FORMS {
        let tree = parser.parse(form, None).unwrap();
        assert!(tree.root_node().has_error(), "the grammar reads {form}");
        let source = format!("{form}\n{AFTER}");
        let line = form.lines().count() + 1;
        let (facts, issues) = review(&source).unwrap_or_else(|error| panic!("{form}: {error}"));
        let imports: Vec<_> = facts
            .imports
            .iter()
            .map(|one| (&*one.name, one.line))
            .collect();
        assert_eq!(imports, [("mod:sibling", line)], "{form}");
        let issues: Vec<_> = issues.iter().map(|one| (&*one.rule, one.line)).collect();
        let expected = [
            ("testing.early-success", line + 1),
            ("testing.zero-fallback", line + 2),
        ];
        assert_eq!(issues, expected, "{form}");
        // One wrong line makes the whole file unknown again.
        assert!(review(&format!("{source}\nfn bad( {{")).is_err(), "{form}");
    }
}

#[test]
fn a_form_that_nobody_knows_is_refused() {
    let form = "fn f() where fn(A) -> B: Copy {}";
    let error = review(form).err().unwrap().to_string();
    assert_eq!(error, "unsupported Rust syntax");
}

/// Something that only the second attempt reads.
const GAP: &str = "const A: u8 = #[b] c;";

/// Ways to put code into other code: what comes first, one level, the code
/// inside of all, the end of a level, the rest, and the tokens per level.
const NESTS: &[(&str, &str, &str, &str, &str, usize)] = &[
    ("mod a {", "mod b {", "", "}", "}", 3),
    ("fn a() {", "fn b() {", "", "}", "}", 4),
    ("fn a() {", "pub(crate) fn b() {", "", "}", "}", 6),
    ("fn a() {", "unsafe {", "", "}", "}", 2),
    ("fn a() {", "if b {} else ", "{}", "", "}", 4),
    ("fn a() {", "for B {} in ", "c", "{}", "}", 5),
    ("fn a() {", "return ", "b", "", "}", 1),
    ("fn a() { let b =", "(", "c", ")", "; }", 1),
    ("fn a() { let b =", "[", "c", "]", "; }", 1),
    ("fn a() { let b =", "{", "c", "}", "; }", 1),
    ("fn a() { let b =", "&", "c", "", "; }", 1),
    ("fn a() { let b =", "&#[c]", "d", "", "; }", 1),
    ("fn a() { let b =", "c(", "d", ")", "; }", 2),
    ("fn a() { let b =", "C { d:", "e", "}", "; }", 4),
    ("fn a() { let b =", "|c, d|", "e", "", "; }", 5),
    ("fn a() { let b =", "async {", "c", "}", "; }", 2),
    ("fn a() { let b = c", "+ d", "", "", "; }", 2),
    ("fn a() { let b = c", "+ D {}", "", "", "; }", 3),
    ("fn a() { let b = c", "+ D {} as E", "", "", "; }", 5),
    ("fn a() { let b = c", ".d(e, f)", "", "", "; }", 3),
    ("fn a() { let b = c", "?", "", "", "; }", 1),
    ("fn a() { let", "B { c:", "d", "}", "= e; }", 4),
    ("type A =", "B<C, ", "D", ">", ";", 5),
    ("type A =", "&", "B", "", ";", 1),
    ("type A =", "fn(B, C) ->", "D", "", ";", 4),
    ("#[a =", "(", "1", ")", "] mod b {}", 1),
];

#[test]
fn nested_code_is_read_up_to_a_limit() {
    for (first, level, inside, end, rest, tokens) in NESTS {
        let review = |levels: usize| {
            let (level, end) = (level.repeat(levels), end.repeat(levels));
            review(&format!("{GAP} {first} {level} {inside} {end} {rest}"))
        };
        let error = |levels: usize| {
            let error = review(levels).err().map(|error| error.to_string());
            error.unwrap_or_else(|| panic!("{levels} times {level} is read"))
        };
        if let Err(error) = review(980 / tokens) {
            panic!("{level}: {error}");
        }
        assert_eq!(
            error(1000 / tokens + 1),
            "Rust nesting limit exceeded",
            "{level}"
        );
        error(50_000);
    }
}

#[test]
fn long_code_is_not_nested() {
    for (first, part, rest) in [
        ("", "fn a() { b; }", ""),
        ("", "const A: B = C;", ""),
        ("", "#[a] fn b() {}", ""),
        ("", "#[a(b)]", "fn c() {}"),
        ("", "/// Text.\n", "fn a() {}"),
        ("fn a() {", "b();", "}"),
        ("fn a() {", "if b {}", "}"),
        ("fn a() {", "#[b] let c = d;", "}"),
        ("fn a() { match b {", "C => {}", "} }"),
        ("struct A {", "b: C,", "}"),
        ("fn a() { b(", "c,", "); }"),
    ] {
        let code = format!("{GAP} {first} {} {rest}", part.repeat(3000));
        if let Err(error) = review(&code) {
            panic!("{part}: {error}");
        }
    }
}

#[test]
fn a_large_file_is_only_read_by_the_grammar() {
    let list = |count: usize| "1,".repeat(count);
    let code = |count: usize| format!("const A: &[u8] = &[{}];", list(count));
    assert!(review(&code(200_000)).is_ok());
    let gap = |count: usize| review(&format!("{GAP} {}", code(count)));
    assert!(gap(100_000).is_ok());
    let error = gap(200_000).err().unwrap().to_string();
    assert_eq!(error, "too many Rust tokens");
}
