//! Each finding names what surrounds it. In nested code every one of them has
//! thousands of levels around it, and a search per level would take minutes.
use alchemi_adapters::{WebSyntax, contracts::Reader, index::Indexer, sites::Locator};
use alchemi_core::Config;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

const LEVELS: usize = 1_000;

fn nested(open: &str, close: &str) -> String {
    open.repeat(LEVELS) + &close.repeat(LEVELS)
}

// Each step takes a second at most, unless other tests keep the machine busy.
fn soon<T>(what: &str, read: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = read();
    let time = start.elapsed();
    assert!(time < Duration::from_secs(60), "{what} took {time:?}");
    result
}

#[test]
fn findings_at_every_level_of_nested_code_are_found_soon() {
    let config = Config::default();
    let code = nested("describe('a',()=>{it.only('b',()=>{});", "});");
    let review = soon("suites", || {
        WebSyntax::default().review("a.test.ts", &code, &config, None)
    });
    assert_eq!(review.unwrap().findings.len(), LEVELS);

    let code = nested("mod a{#[test]fn b(){if c{return;}assert!(d);}", "}");
    let file = soon("modules", || Indexer::default().review_rust("a.rs", &code)).unwrap();
    assert_eq!(file.issues.len(), LEVELS);
}

#[test]
fn deep_lookups_without_a_finding_end_soon() {
    let config = Config::default();
    let chain = format!("import('./a'){};", ".b".repeat(100 * LEVELS));
    let review = soon("chain", || {
        WebSyntax::default().review("a.ts", &chain, &config, None)
    });
    assert!(!review.unwrap().imports[0].types);

    let tokens = format!("fn a(){{b!{};}}", nested(&"(".repeat(20), &")".repeat(20)));
    soon("tokens", || Indexer::default().extract("a.rs", &tokens)).unwrap();
}

#[test]
fn identities_and_placeholders_in_nested_code_are_found_soon() {
    let code = nested("function a(){\nif(b)throw Error('not implemented');\n", "}");
    let shared = soon("placeholders", || Reader::default().shared("a.ts", &code));
    assert_eq!(shared.unwrap().stubs.len(), LEVELS);

    let lines: BTreeSet<_> = (1..=2 * LEVELS).step_by(20).collect();
    let anchors = soon("identities", || {
        Locator::default().anchors("a.ts", &code, &lines)
    });
    assert_eq!(anchors.len(), lines.len());
}

#[test]
fn many_lines_inside_one_statement_are_described_soon() {
    let count = 20 * LEVELS;
    let lines: BTreeSet<_> = (1..=count).collect();
    for code in [
        "a();b();\n".repeat(count),
        format!("x=[\n{}]", "a(),b(),\n".repeat(count)),
    ] {
        let anchors = soon("lines", || {
            Locator::default().anchors("a.ts", &code, &lines)
        });
        assert_eq!(anchors.len(), count);
    }
    // The first lines keep their anchors when a file would take too long.
    let open = "function a(){b();\n".repeat(count / 2);
    let code = format!("{open}{}", "}".repeat(count / 2));
    let anchors = soon("levels", || {
        Locator::default().anchors("a.ts", &code, &lines)
    });
    assert!(anchors.contains_key(&1) && anchors.len() < count / 2);
}
