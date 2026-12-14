use alchemi_adapters::index::Indexer;
use alchemi_graph::{Files, link};

fn graph(library: &str, caller: &str) -> Files {
    let mut indexer = Indexer::default();
    let mut files = Files::new();
    for (name, src) in [("API.swift", library), ("APITests.swift", caller)] {
        files.insert(
            name.to_owned(),
            indexer
                .extract(name, src)
                .unwrap_or_else(|e| panic!("{src}: {e}")),
        );
    }
    link(&mut files).unwrap();
    files
}

const API: &str = "enum Box { static func open() {} }";
const CALL: &str = "func test() { Box.open() }";

#[test]
fn explicit_static_receivers_resolve_the_method_declaration() {
    for source in [
        "struct Box {\n public static func open(_ n: Int) {}\n}",
        "final class Box {\n @MainActor static func open<T>(_ arg: T) {}\n}",
        "enum Box {}\nextension Box { static func open(_ n: Int) {} }",
    ] {
        let files = graph(source, "// π\r\nfunc test() {\r\n Box.open(1)\r\n}");
        let c = &files["APITests.swift"].calls[0];
        assert!(!c.direct);
        assert_eq!(c.swift_receiver.as_deref(), Some("Box"));
        assert_eq!(c.name, "open");
        assert_eq!(c.line, 3);
        let target = c.target.as_ref().unwrap();
        assert_eq!(target.file, "API.swift");
        assert_eq!(target.line, 2);
    }
}

#[test]
fn do_not_guess_at_value_bindings_or_chained_receivers() {
    for caller in [
        "func test() { box.open() }",
        "func test() { let Box = obj; Box.open() }",
        "func test(_ Box: Other) { Box.open() }",
        "func test<Box>() { Box.open() }",
        "typealias Box = Other\nfunc test() { Box.open() }",
        "func test() { list.map { Box in Box.open() } }",
        "func test() { if let Box = obj { Box.open() } }",
        "func test() { obj.Box.open() }",
        "func test() { Box?.open() }",
        "func test() { Box!.open() }",
        "func test() { (Box).open() }",
        "func test() { Box().open() }",
        "func test() { Box.shared.open() }",
        "func test() { Box.openOther() }",
    ] {
        let files = graph(API, caller);
        let calls = &files["APITests.swift"].calls;
        assert!(calls.iter().any(|c| c.name.starts_with("open")), "{caller}");
        assert!(
            !calls
                .iter()
                .any(|c| c.name.starts_with("open") && c.target.is_some()),
            "{caller}"
        );
    }
}

#[test]
fn require_one_visible_type_and_one_static_method() {
    for source in [
        "struct Box { func open() {} }",
        "class Box { class func open() {} }",
        "enum Box { private static func open() {} }",
        "enum Box { fileprivate static func open() {} }",
        "private enum Box { static func open() {} }",
        "enum Box {}\nprivate extension Box { static func open() {} }",
        "struct Box {}\nextension Other { static func open() {} }",
        "extension Box { static func open() {} }",
        "func Box() {}\nextension Box { static func open() {} }",
        "struct Outer {}\nextension Outer.Box { static func open() {} }",
        "struct Box {}\nextension Outer.Box { static func open() {} }",
        "struct Outer { enum Box { static func open() {} } }",
        "enum Box { static func open() {} }\nclass Box {}",
        "enum Box { static func open() {} }\nextension Box { static func open(_ n: Int) {} }",
        "struct Box {}\nstruct Outer { struct Box { static func open() {} } }",
        "func open() {}\nstruct Box {}",
    ] {
        assert!(
            graph(source, CALL)["APITests.swift"].calls[0]
                .target
                .is_none(),
            "{source}"
        );
    }
}

#[test]
fn keep_module_visibility_separate_from_member_visibility() {
    let source = "struct Outer { enum Inner { static func nested() {} } }\nprivate func local() {}\nstruct Visible { static func run() {} }\nprotocol API {}";
    let files = graph(source, "");
    let symbols = &files["API.swift"].symbols;
    let modules = symbols
        .iter()
        .filter(|s| s.swift_module)
        .map(|s| s.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(modules, ["Outer", "Visible"]);
    let methods = symbols
        .iter()
        .filter_map(|s| s.swift_method.as_ref())
        .map(|m| m.owner.as_str())
        .collect::<Vec<_>>();
    assert_eq!(methods, ["Visible"]);
}
