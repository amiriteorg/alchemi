//! Error handlers without code. Some say why nothing has to happen, and some
//! only name the state that their call wanted anyway.
use alchemi_core::audit::{Issue, Priority};
use tree_sitter::Node;

/// How a comment for a linter, a type checker or a coverage tool starts.
const TOOLS: [&str; 24] = [
    "@ts-",
    "biome-",
    "c8 ",
    "codeql",
    "deno-",
    "eslint",
    "flake8",
    "fmt:",
    "isort",
    "istanbul",
    "jshint",
    "mypy",
    "noqa",
    "nosec",
    "nosemgrep",
    "nosonar",
    "oxlint",
    "pragma",
    "prettier-",
    "pylint",
    "pyright",
    "ruff",
    "tslint",
    "type:",
];

/// Words that only repeat what an empty handler shows, by how they start.
const STEMS: [&str; 6] = ["catch", "fail", "ignor", "skip", "suppress", "swallow"];
const FILLERS: [&str; 58] = [
    "a",
    "all",
    "an",
    "and",
    "any",
    "be",
    "block",
    "care",
    "deliberate",
    "deliberately",
    "do",
    "don",
    "don't",
    "dont",
    "empty",
    "err",
    "error",
    "errors",
    "exception",
    "exceptions",
    "expect",
    "expected",
    "fine",
    "for",
    "here",
    "in",
    "intentional",
    "intentionally",
    "is",
    "it",
    "just",
    "no",
    "noop",
    "now",
    "of",
    "ok",
    "okay",
    "on",
    "op",
    "or",
    "pass",
    "purpose",
    "purposely",
    "quiet",
    "quietly",
    "safe",
    "safely",
    "silent",
    "silently",
    "simply",
    "t",
    "that",
    "the",
    "these",
    "this",
    "to",
    "we",
    "whatever",
];

/// The calls that have nothing left to do when they fail this way.
const SETTLED: [(&str, &[&str]); 4] = [
    ("ChildProcessError", &["wait", "waitpid"]),
    ("FileExistsError", &["makedirs", "mkdir"]),
    (
        "FileNotFoundError",
        &["remove", "rmdir", "rmtree", "unlink"],
    ),
    (
        "ProcessLookupError",
        &[
            "kill",
            "killpg",
            "pidfd_send_signal",
            "send_signal",
            "terminate",
        ],
    ),
];

pub(super) fn issue(file: &str, line: usize, evidence: &str) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        rule: "quality.empty-catch".into(),
        file: file.into(),
        line,
        title: "An error disappears silently".into(),
        evidence: evidence.into(),
        action: "Handle the failure or rethrow it and add a failure-path test.".into(),
    }
}

fn body(handler: Node) -> Option<Node> {
    handler
        .named_children(&mut handler.walk())
        .find(|n| matches!(n.kind(), "block" | "statement_block"))
}

/// The only thing in a node, apart from comments.
fn only(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let mut parts = node.named_children(&mut cursor).filter(|n| !n.is_extra());
    let first = parts.next()?;
    parts.next().is_none().then_some(first)
}

/// Does this handler do nothing? A comment does nothing either.
pub(super) fn empty(handler: Node) -> bool {
    body(handler).is_some_and(|body| {
        body.named_children(&mut body.walk())
            .all(|n| n.is_extra() || n.kind() == "pass_statement")
    })
}

/// Does a comment in this handler or at the end of its last line give the reason
/// for it? Two words that say more than "ignore this error" are enough.
pub(super) fn explained(handler: Node, source: &str) -> bool {
    let Some(body) = body(handler) else {
        return false;
    };
    let mut comments = Vec::new();
    for part in [handler, body] {
        let mut cursor = part.walk();
        let notes = part.named_children(&mut cursor).filter(|n| n.is_extra());
        comments.extend(notes.map(|n| &source[n.byte_range()]));
    }
    // Not every grammar counts what stands behind the closing brace.
    let rest = source[body.end_byte()..].lines().next();
    let rest = rest.unwrap_or_default().trim_start();
    if rest.starts_with("//") || rest.starts_with("/*") {
        comments.extend(rest.split("*/").next());
    }
    let words = comments.iter().flat_map(|text| text.lines()).map(said);
    !comments.iter().any(|text| unfinished(text)) && words.sum::<usize>() > 1
}

/// Does this Python handler name the one failure that leaves its call nothing
/// to do? A file that is gone needs no deletion.
pub(super) fn settled(handler: Node, source: &str) -> bool {
    let name = |node: Node| {
        let last = match node.kind() {
            "attribute" => node.child_by_field_name("attribute"),
            "identifier" => Some(node),
            _ => None,
        };
        last.map(|n| &source[n.byte_range()])
    };
    let error = handler
        .named_children(&mut handler.walk())
        .find(|n| !n.is_extra())
        .and_then(name);
    let call = || {
        let tried = only(handler.parent()?.child_by_field_name("body")?)?;
        let mut call = only(tried).filter(|_| tried.kind() == "expression_statement")?;
        if call.kind() == "await" {
            call = only(call)?;
        }
        name(call.child_by_field_name("function")?)
    };
    SETTLED
        .iter()
        .find(|(failure, _)| error == Some(failure))
        .is_some_and(|(_, calls)| call().is_some_and(|name| calls.contains(&name)))
}

fn unfinished(comment: &str) -> bool {
    comment
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word, "TODO" | "todo" | "FIXME" | "fixme" | "XXX" | "HACK"))
}

/// How many words of this line say something about the failure.
fn said(line: &str) -> usize {
    let line = line.trim_matches(|c: char| c.is_whitespace() || "/*#!".contains(c));
    let start = line.to_lowercase();
    let line = if TOOLS.iter().any(|tool| start.starts_with(tool)) {
        // Linters take a reason after a dash, and Biome after a colon.
        let dash = [" -- ", " - ", " – ", " — "];
        let reason = dash.iter().find_map(|dash| line.split_once(dash));
        let colon = || line.split_once(": ").filter(|_| start.starts_with("biome"));
        reason.or_else(colon).map_or("", |(_, reason)| reason)
    } else {
        line
    };
    if code(line) {
        return 0;
    }
    line.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| word.contains(char::is_alphabetic))
        .map(|word| {
            // Chinese and Japanese put no space between words.
            let joined = |c: &char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}');
            match word.chars().filter(joined).count() {
                0 => usize::from(!filler(&word.to_lowercase())),
                signs => signs / 3,
            }
        })
        .sum()
}

fn filler(word: &str) -> bool {
    FILLERS.binary_search(&word).is_ok() || STEMS.iter().any(|stem| word.starts_with(stem))
}

/// Code that somebody turned off explains nothing.
fn code(line: &str) -> bool {
    let name = |c: char| c.is_alphanumeric() || "_$.".contains(c);
    let call = line
        .split_once('(')
        .is_some_and(|(called, rest)| called.chars().all(name) && rest.ends_with(')'));
    let starts = ["await ", "raise ", "return ", "throw "];
    call || line.ends_with([';', '{', '}'])
        || line.contains(" = ")
        || starts.iter().any(|word| line.starts_with(word))
}

#[cfg(test)]
mod tests {
    use crate::{WebSyntax, python::PythonSyntax};
    use alchemi_core::Config;

    /// The rules that report this code, and the lines that a comment excuses.
    fn found(file: &str, source: &str) -> (Vec<String>, Vec<usize>) {
        let review = if file.ends_with(".py") {
            PythonSyntax::default().review(file, source, None)
        } else {
            WebSyntax::default().review(file, source, &Config::default(), None)
        }
        .unwrap();
        let rules = review.issues.into_iter().map(|issue| issue.rule);
        let excused = review.excused.iter().map(|issue| issue.line);
        (rules.collect(), excused.collect())
    }

    fn reported(file: &str, source: &str) -> bool {
        let (rules, excused) = found(file, source);
        assert_eq!(rules.len() + excused.len(), 1, "{source}");
        assert!(rules.iter().all(|rule| rule == "quality.empty-catch"));
        !rules.is_empty()
    }

    const REASONS: [&str; 24] = [
        "Gone already.",
        "None left.",
        "Not ready yet.",
        "Nothing reads it.",
        "Best effort cleanup",
        "ignored, the body still ends",
        "Ignore storage removal errors.",
        "We don't care: the socket is closed",
        "The file may be gone already.",
        "See https://example.com/issues/12",
        "ENXIO: no reader is waiting.",
        "Return the default, the caller checks it",
        "eslint-disable-next-line no-empty -- the file may be gone",
        "noqa: S110 - the peer hung up",
        "biome-ignore lint/suspicious/noEmptyBlockStatements: the peer hung up",
        "nosec B110 – the peer hung up",
        "noqa: S110\n    # The peer hung up.",
        "TODOS are kept in another file",
        "fs.unlink(path) may lose the race",
        "文件可能已经不存在",
        "ファイルはもう存在しない",
        "파일이 이미 없음",
        "Fichier déjà supprimé",
        "The cache is optional (see README)",
    ];

    const EXCUSES: [&str; 39] = [
        "",
        "ignore",
        "Ignored.",
        "noop",
        "no-op",
        "whatever",
        "Do nothing",
        "do nothing here",
        "expected",
        "expect error",
        "will fail",
        "Intentionally empty",
        "Ignored on purpose",
        "intentionally swallow all errors",
        "Safe to ignore this error.",
        "We don't care.",
        "We don’t care.",
        "It is fine",
        "#123",
        "see #123",
        "----------",
        "eslint-disable-next-line no-empty",
        "eslint-disable-next-line @typescript-eslint/no-unused-vars",
        "@ts-expect-error the types of this package are wrong",
        "istanbul ignore next: covered elsewhere already",
        "noqa: S110",
        "pragma: no cover",
        "type: ignore[attr-defined]",
        "NOSONAR the caller reports it",
        "TODO: tell the caller about it",
        "The file may be gone. FIXME",
        "console.error(\"cannot read the settings\", error);",
        "log.warning(\"cannot read the settings\")",
        "status = failed(reason, message)",
        "return default_value",
        "throw new Error(message)",
        "if (first) { report(second, third) }",
        "忽略错误",
        "無視する",
    ];

    type Form = fn(&str) -> String;

    #[test]
    fn a_reason_in_the_handler_settles_it() {
        let forms: [(&str, Form); 8] = [
            ("a.ts", |s| {
                format!(
                    "try {{ a(); }} catch {{\n  // {}\n}}\n",
                    s.replace('#', "//")
                )
            }),
            ("a.js", |s| {
                format!("try {{ a(); }} catch (error) {{ /* {s} */ }}\n")
            }),
            ("a.tsx", |s| {
                format!("try {{ a(); }} catch {{\n  /**\n   * {s}\n   */\n}}\n")
            }),
            ("a.mjs", |s| {
                format!("try {{ a(); }} catch /* {s} */ {{}}\n")
            }),
            ("a.py", |s| {
                format!("try:\n    a()\nexcept OSError:\n    # {s}\n    pass\n")
            }),
            ("a.py", |s| {
                format!("try:\n    a()\nexcept OSError:  # {s}\n    pass\n")
            }),
            ("a.py", |s| {
                format!("try:\n    a()\nexcept OSError:\n    pass  # {s}\n")
            }),
            ("a.py", |s| {
                let s = s.lines().last().unwrap_or_default();
                format!("try:\n    a()\nexcept OSError: pass  # {s}\nb()\n")
            }),
        ];
        for (file, form) in forms {
            for reason in REASONS {
                assert!(!reported(file, &form(reason)), "{file}: {reason}");
            }
            for excuse in EXCUSES {
                assert!(reported(file, &form(excuse)), "{file}: {excuse}");
            }
        }
    }

    #[test]
    fn only_a_comment_of_the_handler_counts() {
        const WHY: &str = "The file may be gone already.";
        for (file, source) in [
            ("a.ts", format!("// {WHY}\ntry {{ a(); }} catch {{}}\n")),
            (
                "a.ts",
                format!("try {{ a(); }} catch {{}}\n// {WHY}\nb();\n"),
            ),
            ("a.ts", format!("try {{ a(); }} catch {{}} b(); // {WHY}\n")),
            (
                "a.ts",
                format!("try {{\n  // {WHY}\n  a();\n}} catch {{}}\n"),
            ),
            (
                "a.ts",
                format!("try {{ a(); }} catch {{}} finally {{\n  // {WHY}\n  b();\n}}\n"),
            ),
            (
                "a.ts",
                format!("try {{ a(); }} catch {{}} // ignore\n// {WHY}\nb();\n"),
            ),
            (
                "a.ts",
                "try { a(); } catch {} /* ignore */ let first, second\n".into(),
            ),
            (
                "a.py",
                format!("# {WHY}\ntry:\n    a()\nexcept OSError:\n    pass\n"),
            ),
            (
                "a.py",
                format!("try:\n    a()  # {WHY}\nexcept OSError:\n    pass\n"),
            ),
            (
                "a.py",
                format!("try:\n    a()\nexcept OSError:\n    pass\n# {WHY}\nb()\n"),
            ),
            (
                "a.py",
                format!("try:\n    a()\nexcept OSError:\n    pass\n# {WHY}\nfinally:\n    b()\n"),
            ),
        ] {
            assert!(reported(file, &source), "{source}");
        }
        // The first handler has a reason and the second one has none.
        let two = format!(
            "try:\n    a()\nexcept OSError:\n    pass  # {WHY}\nexcept ValueError:\n    pass\n"
        );
        let (rules, excused) = found("a.py", &two);
        assert_eq!((rules.len(), excused), (1, vec![3]));
        // Two comments can say it together, and one can stand after the brace.
        let both = "try { a(); } catch {\n  // Gone\n  // already\n}\n";
        assert!(!reported("a.js", both));
        for file in ["a.js", "a.ts"] {
            for after in [format!("// {WHY}"), format!("/* {WHY} */ b();")] {
                let source = format!("try {{ a(); }} catch {{}} {after}\n");
                assert!(!reported(file, &source), "{source}");
            }
        }
    }

    #[test]
    fn a_handler_can_name_the_state_that_its_call_wanted() {
        let source = |call: &str, error: &str| {
            format!("async def f():\n    try:\n        {call}\n    except {error}:\n        pass\n")
        };
        for (call, error) in [
            ("os.remove(path)", "FileNotFoundError"),
            ("path.unlink()", "FileNotFoundError"),
            ("unlink(path)  # note", "FileNotFoundError"),
            ("await aiofiles.os.rmdir(path)", "FileNotFoundError"),
            ("shutil.rmtree(path)", "FileNotFoundError"),
            ("os.mkdir(path)", "FileExistsError"),
            ("os.makedirs(path)", "builtins.FileExistsError"),
            ("os.killpg(group, 9)", "ProcessLookupError"),
            ("child.terminate()", "ProcessLookupError"),
            ("os.waitpid(pid, 0)", "ChildProcessError"),
        ] {
            let source = source(call, error);
            assert_eq!(found("a.py", &source), (vec![], vec![]), "{source}");
        }
        for (call, error) in [
            ("os.remove(path)", "OSError"),
            ("os.remove(path)", "Exception"),
            ("os.remove(path)", "PermissionError"),
            ("os.remove(path)", "(FileNotFoundError, PermissionError)"),
            ("os.remove(path)", "FileExistsError"),
            ("open(path)", "FileNotFoundError"),
            ("text = path.unlink()", "FileNotFoundError"),
            ("os.symlink(a, b)", "FileExistsError"),
            ("os.remove(a); os.remove(b)", "FileNotFoundError"),
            ("os.remove(find(path))[0]", "FileNotFoundError"),
            ("child.wait()", "ProcessLookupError"),
            ("return os.waitpid(pid, 0)", "ChildProcessError"),
        ] {
            assert!(reported("a.py", &source(call, error)), "{call} {error}");
        }
    }

    #[test]
    fn a_partial_collection_needs_more_than_a_comment() {
        let source = "def f(rows):\n    out = []\n    for row in rows:\n        try:\n            out.append(g(row))\n        except Exception:\n            pass  # A broken row is counted elsewhere.\n    return out\n";
        let (rules, excused) = found("a.py", source);
        assert_eq!(rules, ["quality.partial-collection"]);
        assert!(excused.is_empty());
    }

    #[test]
    fn the_fillers_are_in_order() {
        assert!(super::FILLERS.is_sorted());
        assert!(super::TOOLS.is_sorted());
    }
}
