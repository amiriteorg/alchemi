use alchemi_adapters::index::Indexer;

const VALUES: &str = include_str!("../../../fixtures/swift-context/Values.swift");
const TESTS: &str = include_str!("../../../fixtures/swift-context/ValuesTests.swift");

#[test]
fn keep_swift_call_sites_and_real_keywords_intact() {
    let source = format!(
        r#"// π 💧
protocol Label {{}}
class Box {{ weak var owner: Box? }}
func label(_ value: any Label) {{}}
let text = "weak.score = nil; yield = readValue(); (any as? NSNumber)"
{VALUES}
{TESTS}"#
    )
    .replace('\n', "\r\n");
    let facts = Indexer::default().extract("Sample.swift", &source).unwrap();
    let calls = facts
        .calls
        .iter()
        .map(|c| (c.name.as_str(), c.line))
        .collect::<Vec<_>>();
    assert_eq!(
        calls,
        [
            ("number", 12),
            ("readValue", 19),
            ("Reading", 27),
            ("XCTAssertNil", 29),
            ("number", 29)
        ]
    );
}

#[test]
fn scope_is_local_and_syntax_errors_still_stop_extraction() {
    for source in [
        VALUES.replace("any: Any?", "any other: Any?"),
        VALUES.replace("var yield:", "var other:"),
        VALUES.replace(
            "func number(_ any: Any?)",
            "func earlier(_ any: Any?) {}\nfunc number(_ other: Any?)",
        ),
        TESTS.replace("var weak =", "var other ="),
        TESTS.replace("var weak = Reading()", "if ready { var weak = Reading() }"),
        TESTS.replace("weak.score = nil", "weak.score = ;"),
        VALUES.replace("readValue(\"PRIVATE_FIELD\")", "readValue("),
        format!("{TESTS}\nfunc broken( {{"),
        format!("{VALUES}\nlet 💧 = ("),
    ] {
        assert!(
            Indexer::default().extract("Test.swift", &source).is_err(),
            "{source}"
        );
    }
}

#[test]
fn limit_recovery_sites_per_source() {
    for count in [256, 257] {
        let body = "weak.score = nil\n".repeat(count);
        let source = format!("func testMany() {{\nvar weak = Reading()\n{body}}}");
        let result = Indexer::default().extract("Test.swift", &source);
        if count == 256 {
            assert!(result.is_ok());
        } else {
            assert_eq!(
                result.err().unwrap().to_string(),
                "too many Swift contextual identifiers to recover"
            );
        }
    }
}

#[test]
fn nested_cast_recovery_has_a_bounded_function_scope() {
    // Five ancestors from the cast tuple to the function, plus the wrapper tuples.
    for depth in [27, 28] {
        let value = format!(
            "{}(any as? NSNumber)?.doubleValue{}",
            "(".repeat(depth),
            ")".repeat(depth)
        );
        let source = format!("func test(_ any: Any?) -> Double? {{ return {value} }}");
        let result = Indexer::default().extract("Nested.swift", &source);
        assert_eq!(result.is_ok(), depth == 27, "depth {depth}");
    }
    let plain = "func test(_ any: Any?) -> Double? { (any as? Double) }";
    assert!(Indexer::default().extract("Plain.swift", plain).is_ok());
}

#[test]
fn products_require_an_earlier_local_in_the_enclosing_function() {
    let source = include_str!("../../../fixtures/swift-products/Scale.swift");
    let parse = |s: &str| Indexer::default().extract("Scale.swift", s);
    let facts = parse(source).unwrap();
    assert!(
        facts
            .calls
            .iter()
            .any(|c| c.name == "square" && c.line == 5)
    );
    assert!(parse(&format!("// π\n{source}\n{VALUES}").replace('\n', "\r\n")).is_ok());
    for bad in [
        source.replace("let each", "let other"),
        source.replace("let each = scale", "if true { let each = scale }"),
        source.replace("let each = scale", "func hidden() { let each = scale }"),
        source
            .replace("let each = scale", "")
            .replace("return square", "let each = scale\nreturn square"),
        source.replace("each * each", "each * ;"),
        source.replace("each * each", "each * other"),
        source.replace("each * each", "each * each *"),
        format!("{source}\nfunc broken("),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
}
