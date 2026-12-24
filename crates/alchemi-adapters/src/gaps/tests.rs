use super::*;
use crate::{AnalyzerAdapter, WebSyntax, index::Indexer};
use alchemi_core::Config;

const TYPED: &[&str] = &["ts", "mts", "cts", "tsx"];
const PLAIN: &[&str] = &["js", "mjs", "cjs", "jsx"];
const ELEMENTS: &[&str] = &["tsx", "js", "jsx"];

/// Valid code that the grammars alone take for an error.
const VALID: &[(&[&str], &str)] = &[
    // Imports in types.
    (
        TYPED,
        "const a = f<(b: import('./a').B) => import('./c').D[]>(e);",
    ),
    (TYPED, "const a = f<typeof import ( './a' ).b, C>(d);"),
    (TYPED, "function f(...a: import(\"./a\").B[]) {}"),
    (
        TYPED,
        "type A = B extends import('./a').C<infer D> ? D : never;",
    ),
    (
        TYPED,
        "type A = [...import('./a').B];\nconst b = f<import('./c')>(d);",
    ),
    (TYPED, "type A = (typeof import('./b').C<string>)[];"),
    (
        TYPED,
        "type A = import('./b').C[];\nd<import('./b').C>(import(\n  './b'\n));",
    ),
    (
        TYPED,
        "interface A { b: () => string & import('./b').C<'d'> }",
    ),
    // Words that are no keyword here.
    (TYPED, "abstract.set(1);\nconst abstract = 1;"),
    (
        TYPED,
        "interface A { abstract: boolean; accessor?: string }",
    ),
    (TYPED, "let as = 1;\nlet satisfies = 2;"),
    (TYPED, "using.a();\nf(using);"),
    (PLAIN, "using.a();\nconst using = 1;"),
    (PLAIN, "using.a();\n{ using b = c; }"),
    (TYPED, "class A {\n  private accessor\n  declare b: C\n}"),
    // Words that can only be a name here.
    (
        TYPED,
        "interface A {\n  in: string;\n  instanceof?: B\n  in(): void\n}",
    ),
    (TYPED, "type A = [string: string, null?: B, ...type: C[]];"),
    (TYPED, "type A = { [type in keyof B]: C };"),
    (TYPED, "type A = { -readonly [string in B]-?: C };"),
    (
        PLAIN,
        "import { in as a, default as b } from './a';\nexport { a as void, b as default };",
    ),
    (
        PLAIN,
        "export { if as a } from './a';\nexport * as in from './b';",
    ),
    (
        ELEMENTS,
        "const a = <p>{b}& {c} &<b>&</b>&</p>;\nconst d = <p>R&D, E & F</p>;",
    ),
    (ELEMENTS, "const a = <p>B & C {d && e}</p>;"),
    (&["tsx"], "const a = <li>`b` & c</li>;"),
    (
        ELEMENTS,
        "const a = <p>\n  & b\n  <b>c</b>\n  & {d}\n  & e\n</p>;",
    ),
    (
        ELEMENTS,
        "const a = <img alt='B & C' src=\"/d?e=1&f=2\" />;",
    ),
    (
        ELEMENTS,
        "const a = <p>it's <a href=\"/?b=1&c=2\">here</a></p>;",
    ),
    (PLAIN, "const a = <label for=\"b\" class={c}>d</label>;"),
    (PLAIN, "const a = <track default src=\"b\" />;"),
    (PLAIN, "const a = <track default />;"),
    (PLAIN, "const a = <p default for>b</p>;"),
    (
        PLAIN,
        "const a = <p><b for=\"c\" default>it's = &</b>{d}</p>;",
    ),
    (PLAIN, "const a = <a class:b={c} default>d</a>;"),
    // Parameters in braces that look like the type of an object.
    (TYPED, "type A = ({ b: c }: D) => E;"),
    (
        TYPED,
        "interface A {\n  b: ({\n    c: { d },\n  }?: E) => F;\n}",
    ),
    (TYPED, "type A = B<(({ c: d }: E) => F) | null>;"),
    // Escapes and NUL bytes.
    (TYPED, "type A = `\\n${string}\\`\\u{1F600}`;"),
    (TYPED, "type A = (`b\\n${C}\\\\`)[];"),
    (TYPED, "const a = String.raw`\\x${b}`;"),
    (PLAIN, "const a = String.raw`\\u{zz}`;\n// C:\\x"),
    (TYPED, "const a = '\0', b = `\0`;\n/* \0 */"),
    (PLAIN, "const a = /\0/;"),
    // The types of a tag.
    (TYPED, "const a = f<B[]>`c`;"),
    (TYPED, "function* f() { yield* g<{ a: B }>`${c}`; }"),
    (TYPED, "const a = b.c<{ d?: import('./e').F }>`g`;"),
    // Modifiers.
    (
        TYPED,
        "export type * from './a';\nexport type * as b from './b';",
    ),
    (TYPED, "interface A<in B, out C, in out D> {}"),
    (TYPED, "class A<out B> {}\ntype C< /* in */ in D> = E;"),
    (TYPED, "type A = keyof readonly B[] | keyof readonly [C];"),
    (
        TYPED,
        "declare module 'a' {\n  global { interface B {} }\n}",
    ),
    (TYPED, "class A { accessor b = 1; static accessor c: D; }"),
    (PLAIN, "class A { accessor b = 1; static accessor #c; }"),
    (PLAIN, "import a from './a.json' assert { type: 'json' };"),
    // Members that only a line break separates.
    (TYPED, "interface A {\n  b: C\n  <D>(e: D): F\n}"),
    (
        TYPED,
        "interface A {\n  b: C\n  <D extends (e: F) => G>(h: D): I\n}",
    ),
    (
        TYPED,
        "interface A {\n  b: 'c://d'\n  /** What's\n   * it = */\n  // e =\n  <F>(g: F): H\n}",
    ),
    (
        &["tsx"],
        "const a = <p>it's</p>;\ninterface A {\n  b: C\n  <D>(e: D): F\n}",
    ),
    (
        &["tsx"],
        "const a = b\n  <c>d;\ninterface A {\n  b: C\n  <D>(e: D): F\n}",
    ),
    (
        TYPED,
        "type A = {\n  (b: C): D[]\n  <\n    E,\n  >(f: E): void\n};",
    ),
    (
        PLAIN,
        "class A {\n  b\n  ['c'] = 1\n  static d\n  ['e']() {}\n}",
    ),
    (
        TYPED,
        "class A {\n  b: C[]\n  *d() {}\n  static #e // f\n  *g() {}\n}",
    ),
    (PLAIN, "class A {\n  b() {}\n  c\n  *d() {}\n}"),
    (
        PLAIN,
        "class A {\n  b\n  *c() {}\n  d\n  *e() {}\n  f\n  *g() {}\n  h\n  *i() {}\n}",
    ),
    (TYPED, "class A {\n  b: C.D\n  *[e]() {}\n}"),
];

/// Code that is wrong, and that would be right after a careless change.
const BROKEN: &[(&str, &str)] = &[
    ("ts", "const import('./a') = 1;"),
    ("ts", "f<import('./a').B>(c)<import('./d')> = 1;"),
    ("ts", "let a: import('./a')B;"),
    ("ts", "class A {\n  a = 1\n  in() {}\n}"),
    ("ts", "type A = [const: B];"),
    ("ts", "type A = [string: ];"),
    ("ts", "function f(a, null: B) {}"),
    ("ts", "type A = ({ 1 2 }: B) => C;"),
    ("ts", "type A = ({ a: 1 }: B) => C;"),
    ("ts", "type A = [B, { c: d }: E];"),
    ("ts", "type A = [b: B, { c: d }: E];"),
    ("ts", "a;\\b;"),
    ("ts", "a;\0;"),
    ("ts", "const a = `\\x` + String.raw`\\x`;"),
    ("ts", "const a = `\\x`();"),
    ("ts", "export type *;"),
    ("ts", "const a = b < in C;"),
    ("ts", "function f<in A>() {}"),
    ("ts", "interface A<in\n  B> {}"),
    ("ts", "type A = keyof readonly B;"),
    ("ts", "function f() { global { a } }"),
    ("ts", "class A { accessor b() {} }"),
    ("ts", "load<typeof import('./a')?.b>();"),
    ("ts", "abstract const a = 1;"),
    ("tsx", "const a = <p b={ & c }>D & E</p>;"),
    ("tsx", "const a = <p &>B & C</p>;"),
    ("tsx", "const a = <p>B & C;"),
    ("js", "class A {\n  b = 1\n  *c() {}\n}"),
    ("ts", "class A {\n  b: C = 1\n  *d() {}\n}"),
    ("ts", "class A {\n  b *c() {}\n}"),
    ("js", "const a = { in as b };"),
    ("js", "import { a as in } from './a';"),
    ("js", "import { in } from './a';"),
    ("js", "import { in as if } from './a';"),
    ("js", "export { in as b };"),
    ("js", "f(class=\"b\");"),
    ("js", "const class = 1;"),
];

fn parse(file: &str, source: &str) -> Result<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&crate::grammar(file).unwrap())?;
    crate::parse_source(&mut parser, file, source)
}

/// How often a kind of node is in the tree.
fn count(file: &str, source: &str, kind: &str) -> usize {
    let mut count = 0;
    visit(parse(file, source).unwrap().root_node(), |node| {
        count += usize::from(node.kind() == kind);
    });
    count
}

fn imports(file: &str, source: &str) -> Vec<(String, usize, bool)> {
    let review = WebSyntax::default().review(file, source, &Config::default(), None);
    let imports = review.unwrap().imports.into_iter();
    imports.map(|i| (i.name, i.line, i.types)).collect()
}

fn mutations(file: &str, source: &str) -> usize {
    WebSyntax::default().mutations(file, source, 16).unwrap().0
}

#[test]
fn valid_code_is_read_and_every_line_keeps_its_number() {
    for (extensions, code) in VALID {
        for (extension, breaks) in extensions.iter().flat_map(|e| [(e, "\n"), (e, "\r\n")]) {
            let file = format!("a.{extension}");
            let code = code.replace('\n', breaks);
            let mut parser = Parser::new();
            parser
                .set_language(&crate::grammar(&file).unwrap())
                .unwrap();
            let alone = parser.parse(&code, None).unwrap();
            assert!(alone.root_node().has_error(), "{file} {code}");

            // Forty of them, since each must be found together with the others.
            let source = format!("const before = 'Æ';{breaks}")
                + &format!("{code}{breaks}").repeat(40)
                + &format!("debugger;{breaks}");
            let findings = WebSyntax::default().analyze(&file, &source, &Config::default());
            let lines: Vec<_> = findings
                .unwrap_or_else(|_| panic!("{file} {code}"))
                .iter()
                .map(|f| (f.rule_id.clone(), f.location.start_line))
                .collect();
            let last = source.lines().count();
            assert_eq!(lines, [("alchemi.quality.debugger".into(), last)], "{code}");
            Indexer::default().extract(&file, &source).unwrap();

            let broken = source + "const = ;";
            assert!(parse(&file, &broken).is_err(), "{file} {code}");
        }
    }
}

#[test]
fn wrong_code_is_refused() {
    for (extension, code) in BROKEN {
        let file = format!("a.{extension}");
        assert!(parse(&file, code).is_err(), "{file} {code}");
        // Even next to code whose gaps are closed.
        let gap = match *extension {
            "ts" | "tsx" => "using.a();\ntype A<in B> = C;\n",
            _ => "using.a();\n",
        };
        assert!(parse(&file, &format!("{gap}{code}")).is_err(), "{code}");
    }
}

#[test]
fn a_word_in_its_own_role_keeps_it() {
    // The first line makes the parser look for gaps everywhere.
    let source = r#"using.b();
abstract class A { abstract c: D; abstract [e]: F; readonly g = 1; }
const h = "import('./i') abstract & \\x", j = /in: k/;
type L = { in: string } | keyof M;
type N = { readonly [K in O]: P };
interface Q {
  r
  <S>(t: S): U
}
const v = <W>`x`;
"#;
    for (kind, expected) in [
        ("abstract_class_declaration", 1),
        ("public_field_definition", 3),
        ("abstract", 3),
        ("readonly", 2),
        ("string", 2),
        ("regex", 1),
        ("index_type_query", 1),
        ("mapped_type_clause", 1),
        // Without a type, a name and what follows are one member.
        ("method_signature", 1),
        ("call_signature", 0),
        ("type_assertion", 1),
        ("call_expression", 1),
    ] {
        assert_eq!(count("a.ts", source, kind), expected, "{kind}");
        let source = source.replace('\n', "\r\n");
        assert_eq!(count("a.ts", &source, kind), expected, "{kind}");
    }
    assert!(imports("a.ts", source).is_empty());
    // A field with this name, and another one.
    let source = "using.a();\r\nclass B {\r\n  accessor\r\n  c = 1\r\n}\r\n";
    assert_eq!(count("a.js", source, "field_definition"), 2);
    // An apostrophe in a text is not the start of a string.
    let source = "const a = <p>b='c & d</p>;\nconst e = f&g;\nconst h = 'i';\n";
    assert_eq!(count("a.tsx", source, "binary_expression"), 1);
    // Neither is a backtick there the start of a template.
    let source = "const a = <p>`b`</p>;\nconst c = <A<string>>`d`</A>;\n";
    assert_eq!(count("a.tsx", source, "jsx_element"), 2);
}

#[test]
fn a_wrong_guess_does_not_spoil_the_right_ones() {
    // Here "assert" is a name. As the start of attributes it breaks the block
    // with the import.
    let source = "using.a();\n'b'\nassert\n{ f<import('./c').D>(e) }\n";
    let source = format!("{source}const g = h\n  <i>(f<import('./j').K>(l));\n");
    let expected = ["./c", "./j"].map(|name| name.to_owned());
    let names: Vec<_> = imports("a.ts", &source).into_iter().map(|i| i.0).collect();
    assert_eq!(names, expected);
    assert_eq!(mutations("a.ts", &source), 0);
    // In these files it is a comparison with the type in brackets.
    let source = "using.a();\nconst a = b\n  <c>(f<import('./b').C>(d));";
    assert_eq!(imports("a.tsx", source), [("./b".to_owned(), 3, true)]);
    // As the start of an element, the brackets take the rest for text.
    for right in [
        "String.raw`\\x`",
        "'\0'",
        "d<E, import('./f').G[]>(h)",
        "d<E[]>`f`",
        "(d: `\\n${E}`) => f",
    ] {
        let source = format!("const a = b\n  <c>(i\n  <j>({right}));");
        assert!(parse("a.tsx", &source).is_ok(), "{right}");
    }
}

#[test]
fn a_file_without_time_for_a_second_look_stays_readable() {
    let source = String::from("const a = b<C>`d`;\n") + &" ".repeat(BUDGET);
    parse("a.ts", &source).unwrap();
}

#[test]
fn an_import_in_a_type_is_a_link_without_a_call() {
    let source = concat!(
        "const a = f<import('./a').B>(b);\n",
        "let c: import(\"./c\").D[];\n",
        "const text = \"import('./text').E\"; // import('./comment').F\n",
        "export type * from './types';\n",
        "export * from './code';\n",
        "const g = await import('./g');\n",
        "const h = b as import('./h').H satisfies import('./i');\n",
        "const j = import('./j') as K;\n",
    );
    let expected = [
        ("./a", 1, true),
        ("./c", 2, true),
        ("./types", 4, true),
        ("./code", 5, false),
        ("./g", 6, false),
        ("./h", 7, true),
        ("./i", 7, true),
        ("./j", 8, false),
    ];
    let expected = expected.map(|(name, line, types)| (name.to_owned(), line, types));
    for file in ["a.ts", "a.tsx", "a.mts", "a.cts"] {
        assert_eq!(imports(file, source), expected);
        let facts = Indexer::default().extract(file, source).unwrap();
        let calls: Vec<_> = facts.calls.iter().map(|c| (&*c.name, c.line)).collect();
        assert_eq!(calls, [("f", 1)]);
        let all: Vec<_> = facts.imports.iter().map(|i| &*i.name).collect();
        assert_eq!(
            all,
            [
                "./a", "./c", "./types", "./code", "./g", "./h", "./i", "./j"
            ]
        );
        // Only code can lead a test to an implementation.
        let links = Indexer::default().test_links(file, source).unwrap();
        let links: Vec<_> = links.imports.iter().map(|i| &*i.name).collect();
        assert_eq!(links, ["./code", "./g", "./j"]);

        // The grammar alone compares this import with two other values.
        let source = "const a = f<import('./a')>(b);\n";
        assert_eq!(imports(file, source), [("./a".to_owned(), 1, true)]);
        assert_eq!(mutations(file, source), 0);
    }
}

#[test]
fn a_tag_with_types_is_a_call_and_no_comparison() {
    for (tag, name) in [
        ("sql<Row>`a`", "sql"),
        ("styled.div<Props>`a`", "div"),
        ("sql<A | B, (c: D) => E>`${f}`", "sql"),
        ("sql<import('./a').B>`c`", "sql"),
        ("sql<({ a: b }: C) => D>`e`", "sql"),
    ] {
        let source = format!("const a = {tag};");
        assert_eq!(count("a.ts", &source, "binary_expression"), 0, "{tag}");
        assert_eq!(mutations("a.ts", &source), 0, "{tag}");
        let facts = Indexer::default().extract("a.ts", &source).unwrap();
        assert_eq!(facts.calls.len(), 1, "{tag}");
        assert_eq!(facts.calls[0].name, name);
    }
    // These are comparisons in every compiler, and so is a list in a script.
    for (file, source, expected) in [
        ("a.ts", "const a = b > `c`;", 1),
        ("a.ts", "const a = b < c && d > `e`;", 3),
        ("a.ts", "const a = b < c || d > `e`;", 3),
        ("a.ts", "const a = b < 1 + c > `d`;", 3),
        ("a.js", "const a = b < c > `d`;", 2),
    ] {
        assert_eq!(mutations(file, source), expected, "{source}");
    }
}

#[test]
fn names_are_those_of_the_source() {
    let source = "export { a as void, abstract };\nexport const accessor = 1, using = 2;\n";
    let names = WebSyntax::default().surface("a.js", source).unwrap().0;
    let names: Vec<_> = names.into_keys().collect();
    assert_eq!(names, ["abstract", "accessor", "using", "void"]);
}

#[test]
fn elements_are_checked_next_to_what_the_grammar_cannot_read() {
    let source = concat!(
        "const a = <label for=\"b\">R&D</label>;\n",
        "const c = <img class=\"d\" src=\"/e?f=1&g=2\" />;\n",
        "const h = <img class=\"d\" alt=\"I & J\" src=\"k\" />;\n",
    );
    for file in ["a.jsx", "a.js"] {
        let findings = WebSyntax::default().analyze(file, source, &Config::default());
        let lines: Vec<_> = findings
            .unwrap()
            .iter()
            .map(|f| (f.rule_id.clone(), f.location.start_line))
            .collect();
        assert_eq!(lines, [("alchemi.accessibility.img-alt".into(), 2)]);
    }
}

#[test]
fn a_finding_keeps_its_id_when_a_gap_comes_up_elsewhere() {
    let id = |source: &str| {
        let findings = WebSyntax::default().analyze("a.tsx", source, &Config::default());
        findings.unwrap().remove(0).id
    };
    let image = "const a = <img src=\"/b?c=1&amp;d=2\" />;\n";
    assert_eq!(id(image), id(&format!("{image}const e = <p>R&D</p>;\n")));
}

#[test]
fn a_file_full_of_open_gaps_ends_soon() {
    // The proof of each gap would pass all others. The first tree is deep and
    // the second one has them side by side.
    for (file, code) in [("a.tsx", "</p>&"), ("a.ts", "[abstract;")] {
        let source = code.repeat(30_000);
        let start = std::time::Instant::now();
        assert!(parse(file, &source).is_err());
        assert!(start.elapsed() < 2 * TIME);
    }
    // A large file is not full of gaps because it has a lot of such code.
    for code in [
        "b in(c);",
        "const d = e\n  < f;\n",
        "type D = (e: F) =>\n  <G>(h: G) => I;\n",
        "type D = // =\n  <E>(f: E) => G;\n",
        "type D = /* = */\n  <E>(f: E) => G;\n",
    ] {
        let source = String::from("using.a();\n") + &code.repeat(6_000);
        parse("a.ts", &source).unwrap();
    }
    for code in [
        "const b = c & d;\n",
        "const b = <p>C &amp; D</p>;\n",
        "b<C>(d);\n",
    ] {
        let source = String::from("const a = <p>it's R&D</p>;\n") + &code.repeat(12_000);
        parse("a.tsx", &source).unwrap();
    }
}

#[test]
fn deeply_nested_gaps_end_soon() {
    let nested = |levels| {
        let (open, close) = ("import('./a').B<".repeat(levels), ">".repeat(levels));
        format!("let a: {open}C{close};")
    };
    assert!(parse("a.ts", &nested(500)).is_ok());
    // The proof of a gap passes everything that is around it.
    let source = nested(20_000);
    let start = std::time::Instant::now();
    assert!(parse("a.ts", &source).is_err());
    assert!(start.elapsed() < 2 * TIME);
}
