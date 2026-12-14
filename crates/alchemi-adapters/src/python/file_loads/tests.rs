use super::*;
const SCRIPT: &str = include_str!("../../../../../fixtures/python-file-links/tests/test_price.py");

fn links(src: &str, budget: &mut usize) -> Vec<(String, usize)> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .unwrap();
    let tree = parser.parse(src, None).unwrap();
    assert!(!tree.root_node().has_error(), "{src}");
    extract(tree.root_node(), src, budget).files
}

#[test]
fn matches_the_actual_loader_and_limits_shared_path_expansion() {
    let path = "file:../lib/price.py";
    let mut budget = 100;
    assert_eq!(links(SCRIPT, &mut budget), [(path.into(), 5)]);
    assert_eq!(budget, 100 - path.len() - 1);
    assert!(links(SCRIPT, &mut (path.len() + 1)).is_empty());
    let registration = SCRIPT.replace(
        "spec.loader.exec_module",
        "sys.modules[spec.name] = pricing\nspec.loader.exec_module",
    );
    assert_eq!(links(&registration, &mut 100), [(path.into(), 5)]);
    let indirect = SCRIPT.replace(
        "SOURCE = Path(__file__).resolve().parents[1]",
        "ROOT = Path(__file__).parent.parent\nSOURCE = ROOT",
    );
    assert_eq!(links(&indirect, &mut 100), [(path.into(), 6)]);
    let inline = SCRIPT.replace(", SOURCE)", ", Path(__file__).parent / 'another.py')");
    assert_eq!(links(&inline, &mut 100), [("file:another.py".into(), 5)]);
    for n in 0..=33 {
        for root in [format!(".parents[{n}]"), ".parent".repeat(n + 1)] {
            let src = SCRIPT.replace(".parents[1]", &root);
            let actual = links(&src, &mut 1024);
            if n > 32 {
                assert!(actual.is_empty());
            } else {
                assert_eq!(
                    actual,
                    [(format!("file:{}lib/price.py", "../".repeat(n)), 5)]
                );
            }
        }
    }
}

#[test]
fn ignores_partial_dynamic_shadowed_and_mismatched_imports() {
    for (old, new) in [
        ("from pathlib import Path", ""),
        ("import importlib.util", ""),
        ("importlib.util.module_from_spec(spec)", "other(spec)"),
        ("from pathlib import Path", "from other import Path"),
        ("import importlib.util", "import other as importlib"),
        ("SOURCE =", "Path = custom\nSOURCE ="),
        ("SOURCE =", "__file__ = other\nSOURCE ="),
        ("SOURCE =", "from other import *\nSOURCE ="),
        ("SOURCE =", "from other import Path\nSOURCE ="),
        ("SOURCE =", "import other as importlib\nSOURCE ="),
        ("SOURCE =", "if ready:\n    SOURCE ="),
        ("Path(__file__)", "Path(other)"),
        ("parents[1]", "parents[i]"),
        ("parents[1]", "parents[-1]"),
        ("parents[1]", "parents[+1]"),
        ("parents[1]", "other.parent"),
        (" / \"lib\"", " + \"lib\""),
        ("\"lib\"", "part"),
        ("\"lib\"", "\"..\""),
        ("\"lib\"", "\".\""),
        ("\"lib\"", "\"\""),
        ("\"lib\"", "\"/tmp\""),
        ("\"lib\"", "f'{name}'"),
        ("price.py", "price.js"),
        ("spec =", "SOURCE = unknown\nspec ="),
        ("spec =", "del SOURCE\nspec ="),
        ("spec =", "SOURCE, x = unknown\nspec ="),
        ("spec =", "assert (SOURCE := other)\nspec ="),
        ("spec =", "f'{(SOURCE := other)}'\nspec ="),
        (", SOURCE)", ", SOURCE, loader=custom)"),
        ("module_from_spec(spec)", "module_from_spec(other)"),
        (
            "spec.loader.exec_module(pricing)",
            "# spec.loader.exec_module(pricing)",
        ),
        (
            "spec.loader.exec_module(pricing)",
            "'spec.loader.exec_module(pricing)'",
        ),
        (
            "spec.loader.exec_module(pricing)",
            "spec.loader.exec_module(other)",
        ),
        (
            "spec.loader.exec_module(pricing)",
            "other.loader.exec_module(pricing)",
        ),
        (
            "spec.loader.exec_module(pricing)",
            "spec.loader.exec_module(pricing, other)",
        ),
        (
            "spec.loader.exec_module",
            "pricing = other\nspec.loader.exec_module",
        ),
        (
            "spec.loader.exec_module",
            "spec = importlib.util.spec_from_file_location('other', SOURCE)\nspec.loader.exec_module",
        ),
    ] {
        let changed = SCRIPT.replace(old, new);
        assert_ne!(changed, SCRIPT);
        assert!(links(&changed, &mut 4096).is_empty(), "{changed}");
    }
}

#[test]
fn respects_exact_limits_for_path_expressions_segments_identifiers_and_bindings() {
    fn accepts(source: &str) -> bool {
        !links(source, &mut 4096).is_empty()
    }
    let template = "Path(__file__).resolve().parents[1] / \"lib\" / \"price.py\"";
    for size in [1024, 1025] {
        let padding = " ".repeat(size - template.len());
        let src = SCRIPT.replace(
            template,
            &template.replacen(" / ", &format!(" / {padding}"), 1),
        );
        assert_eq!(accepts(&src), size == 1024);
        let prefix = "file:lib/";
        let name = "a".repeat(size - prefix.len() - 3) + ".py";
        let chain = format!("R / '{name}'");
        // Exercise the resulting identifier cap independently of expression length.
        assert!(chain.len() < 1024);
        let src = SCRIPT
            .replace(template, &chain)
            .replace("SOURCE =", "R = Path(__file__).parent / 'lib'\nSOURCE =");
        assert_eq!(accepts(&src), size == 1024);
    }
    for count in [32, 33] {
        let expr = format!(
            "Path(__file__).parent{} / 'price.py'",
            " / 'p'".repeat(count - 1)
        );
        assert_eq!(accepts(&SCRIPT.replace(template, &expr)), count == 32);
    }
    for count in [253, 254] {
        let prelude = (0..count)
            .map(|i| format!("DIR{i} = Path(__file__).parent\n"))
            .collect::<String>();
        assert_eq!(
            accepts(&SCRIPT.replace("SOURCE =", &(prelude + "SOURCE ="))),
            count == 253
        );
    }
}
