//! A command prints what its program holds. The credentials of the change are
//! taken out of that text, and nothing else is.
mod parts;

use parts::{Repo, command};
use std::{fs, io::Write, process::Stdio};

const VALUE: &str = "synthetic-4f1c9a7e52b8";

fn ask(repo: &Repo, args: &[&str], text: &[u8]) -> (i32, Vec<u8>, String) {
    let mut child = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"))
        .arg("redact")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may give up before it has read everything.
    let _ = child.stdin.take().unwrap().write_all(text);
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    (out.status.code().unwrap(), out.stdout, said)
}

/// The text without the credentials that differ from the first commit.
fn redact(repo: &Repo, text: &str) -> String {
    let base = repo.git(&["rev-list", "--max-parents=0", "HEAD"]);
    let (code, clean, said) = ask(repo, &["--base", &base], text.as_bytes());
    assert_eq!((code, said.as_str()), (0, ""));
    String::from_utf8(clean).unwrap()
}

fn base() -> Repo {
    let old = "export const password = 'it was here before';\n";
    Repo::new(&[("src/a.ts", "export {};\n"), ("src/old.ts", old)])
}

#[test]
fn a_text_loses_the_credentials_of_the_change_and_nothing_else() {
    let repo = base();
    repo.commit(&[("src/a.ts", &format!("// one\nconst apiKey = '{VALUE}';\n"))]);
    let at = "[credential from src/a.ts:2]";
    let text = |value: &str| {
        format!(
            "not ok 1 - sends it\r\n  2 | const apiKey = '{value}';\n\tGET /v1?key={value}&n=1{value}{value}x\n\u{1b}[31m{{\"key\":\"{value}\"}}\u{1b}[0m\n password it was here before, synthetic-4f1c, no end"
        )
    };
    assert_eq!(redact(&repo, &text(VALUE)), text(at));
    assert_eq!(redact(&repo, ""), "");
    // A command can print anything.
    let base = repo.git(&["rev-parse", "HEAD~"]);
    let mut bytes = vec![0, 0xff, 0xc3];
    bytes.extend(VALUE.as_bytes());
    bytes.extend([0xe2, 0x82, b'\n']);
    let (code, clean, _) = ask(&repo, &["--base", &base], &bytes);
    let expected = [&[0, 0xff, 0xc3], at.as_bytes(), &[0xe2, 0x82, b'\n']].concat();
    assert_eq!((code, clean), (0, expected));
}

#[test]
fn a_credential_is_known_in_each_way_a_program_prints_it() {
    let repo = base();
    // A scanner must not take this test for a leaked key.
    let private = |text: &str| text.replace("KIND", "PRIVATE");
    let source = private(
        r#"export const settings = {
  "api-key": "tab\there \"and\" \u0041 back\\slash \x7a\u{7a} go\
es on",
  privateKey: `-----BEGIN KIND KEY-----
    c3ludGhldGljLWtleS1vbmU=
    dHdvLXR3bw==
    b25l
    -----END KIND KEY-----
`,
};
"#,
    );
    repo.commit(&[("src/a.ts", &source)]);
    let (one, two) = (
        "[credential from src/a.ts:2]",
        "[credential from src/a.ts:4]",
    );
    let seen = "tab\there \"and\" A back\\slash zz goes on";
    assert_eq!(redact(&repo, &format!("<{seen}>")), format!("<{one}>"));
    let quoted = serde_json::to_string(seen).unwrap();
    assert_eq!(redact(&repo, &quoted), format!("\"{one}\""));
    // A key is printed whole, as JSON or line by line. The line that is too
    // short to look for says nothing without the others.
    let key = private(
        "-----BEGIN KIND KEY-----\n    c3ludGhldGljLWtleS1vbmU=\n    dHdvLXR3bw==\n    b25l\n    -----END KIND KEY-----\n",
    );
    assert_eq!(redact(&repo, &key), format!("{two}\n"));
    let quoted = serde_json::to_string(&key).unwrap();
    assert_eq!(redact(&repo, &quoted), format!("\"{two}\""));
    let lines = key.replace("    ", "+");
    assert_eq!(
        redact(&repo, &lines),
        format!("{two}\n+{two}\n+{two}\n+b25l\n+{two}\n")
    );
    // Each line of the source as well, as a tool shows it around an error.
    for line in source.lines() {
        let clean = redact(&repo, line);
        for part in ["and", "slash", "BEGIN", "END", "c3lud", "dHdv"] {
            assert!(!clean.contains(part), "{clean}");
        }
    }
}

#[test]
fn a_value_cut_short_is_known_by_a_piece_of_it() {
    let repo = base();
    let key = "sk-synthetic-0f9d1c7b5a3e8642-äöü-0f9d1c7b5a3e8642";
    let source = format!("const apiKey = '{key}';\nconst privateKey = `\n{key}+{key}\n`;\n");
    repo.commit(&[("src/a.ts", &source)]);
    let at = "[credential from src/a.ts:1]";
    let text = |start: &str, end: &str| {
        format!(
            "expected '{start}…' to equal '…{end}'\n│ {start} │\n│ {end} │\nsk-synthetic, 1c7b5a3e8642\n"
        )
    };
    for length in [16, 17, 29, 40, 53] {
        let start: String = key.chars().take(length).collect();
        let end = key.chars().rev().take(length).collect::<Vec<_>>();
        let end: String = end.into_iter().rev().collect();
        let clean = redact(&repo, &text(&start, &end));
        assert_eq!(clean, text(at, at), "{length}");
    }
    // Fifteen letters of it could be anything.
    let short = text(&key[..15], &key[key.len() - 15..]);
    assert_eq!(redact(&repo, &short), short);
}

#[test]
fn an_ordinary_word_goes_only_where_it_is_a_value() {
    let repo = base();
    let source = "export const settings = { password: 'Password', apiKey: 'opensesame', authToken: 'correcthorsebattery' };\n";
    repo.commit(&[("src/a.ts", source)]);
    let text = |a: &str, b: &str, c: &str| {
        format!(
            "✖ opensesame (Password reset) opensesame-door\n{b}\nopensesame opens\n{b}\r\nexpected '{b}' to equal \"{a}\"\r\n{{\\\"key\\\":\\\"{b}\\\"}} `{a}`\n  'Password reset' it's opensesame' {c}\n{a}"
        )
    };
    let at = "[credential from src/a.ts:1]";
    let written = text("Password", "opensesame", "correcthorsebattery");
    assert_eq!(redact(&repo, &written), text(at, at, at));
}

#[test]
fn a_value_that_starts_like_another_goes_whole() {
    let repo = base();
    let source = "const apiKey = 'token-12';\nconst authToken = ' token-12-b ';\nconst password = '0011223344001122';\n";
    repo.commit(&[("src/a.ts", source)]);
    assert_eq!(
        redact(&repo, "[token-12-b] [token-12-c] 0011223344001122"),
        "[[credential from src/a.ts:2]] [[credential from src/a.ts:1]-c] [credential from src/a.ts:3]"
    );
}

#[test]
fn a_filler_is_no_credential() {
    let repo = base();
    let source = "const password = '****************************';\nconst apiKey = '--------';\nconst authToken = 'abababab';\nconst privateKey = `\n                        c3ludGhldGljLWtleS1vbmU=\n                        c3ludGhldGljLWtleS10d28=\n`;\n";
    repo.commit(&[("src/a.ts", source)]);
    let table = "****************************\n-------- ------------------------\nabababab\n                        indented\n";
    assert_eq!(redact(&repo, table), table);
    let key = "                        c3ludGhldGljLWtleS10d28=\n";
    let clean = "                        [credential from src/a.ts:4]\n";
    assert_eq!(redact(&repo, key), clean);
}

#[test]
fn a_short_value_is_a_word_of_its_own() {
    let repo = base();
    let source = "const password = 'test1';\nconst apiKey = 'a1b';\nconst authToken = '....';\nconst clientSecret = `\n  x9y8\n`;\n";
    repo.commit(&[("src/a.ts", source)]);
    let text = |value: &str| format!("npm {value} (test12, atest1, _test1) \"{value}\"={value};");
    let at = "[credential from src/a.ts:1]";
    assert_eq!(redact(&repo, &text("test1")), text(at));
    assert_eq!(redact(&repo, "+x9y8."), "+[credential from src/a.ts:4].");
    // Without three letters or dots the text would only be hard to read.
    assert_eq!(redact(&repo, "a1b a.b.c ..."), "a1b a.b.c ...");
}

#[test]
fn it_reads_the_checkout_as_the_command_saw_it() {
    let repo = base();
    let write = |file: &str, value: &str| {
        let text = format!("export const apiKey = '{value}';\n");
        fs::write(repo.path().join(file), text).unwrap();
    };
    repo.commit(&[
        (".gitignore", "local.ts\n"),
        ("src/gone.ts", "export const apiKey = 'removed-again';\n"),
    ]);
    fs::remove_file(repo.path().join("src/gone.ts")).unwrap();
    write("src/a.ts", "not-committed");
    write("src/new.ts", "not-tracked");
    write("local.ts", "ignored-file");
    write("src/broken.ts", "in-broken-code");
    let broken = "export const apiKey = 'in-broken-code';\nfunction (\n";
    fs::write(repo.path().join("src/broken.ts"), broken).unwrap();
    let text = "not-committed not-tracked in-broken-code removed-again ignored-file";
    let clean = "[credential from src/a.ts:1] [credential from src/new.ts:1] [credential from src/broken.ts:1] removed-again ignored-file";
    assert_eq!(redact(&repo, text), clean);
    #[cfg(unix)]
    {
        // The file that a link leads to has a path of its own.
        std::os::unix::fs::symlink("new.ts", repo.path().join("src/link.ts")).unwrap();
        std::os::unix::fs::symlink("nowhere.ts", repo.path().join("src/lost.ts")).unwrap();
        assert_eq!(redact(&repo, text), clean);
    }
    #[cfg(unix)]
    {
        // Such a name could say anything.
        write("src/odd\n[ok]:.ts", "in-an-odd-file");
        assert_eq!(redact(&repo, "in-an-odd-file"), "[credential]");
    }
    let base = repo.git(&["rev-list", "--max-parents=0", "HEAD"]);
    let args = ["--base", &base, "--exclude", "src/a", "--exclude", "src/n"];
    assert_eq!(ask(&repo, &args, text.as_bytes()).1, clean.as_bytes());
    let args = ["--base", &base, "--exclude", "src/", "--exclude", "none"];
    assert_eq!(
        ask(&repo, &args, text.as_bytes()),
        (0, text.into(), String::new())
    );
}

#[test]
fn a_text_that_cannot_be_cleaned_is_not_given_back() {
    let repo = base();
    repo.commit(&[("src/a.ts", &format!("const apiKey = '{VALUE}';\n"))]);
    let base = repo.git(&["rev-parse", "HEAD~"]);
    let refused = |args: &[&str], text: &[u8], why: &str| {
        let (code, clean, said) = ask(&repo, args, text);
        assert_eq!((code, clean.len()), (2, 0), "{said}");
        assert!(said.contains(why) && !said.contains(VALUE), "{said}");
    };
    let long = format!("{VALUE}{}", " ".repeat(1024 * 1024 - VALUE.len()));
    let (code, clean, _) = ask(&repo, &["--base", &base], long.as_bytes());
    assert_eq!(code, 0);
    assert!(clean.starts_with(b"[credential from src/a.ts:1] "));
    refused(
        &["--base", &base],
        format!("{long} ").as_bytes(),
        "exceeds 1 MiB",
    );
    refused(&["--base", "none"], VALUE.as_bytes(), "rev-parse");
    refused(&["--base=-p"], VALUE.as_bytes(), "Git revision");
    refused(&[], VALUE.as_bytes(), "--base");
    refused(&["src", "--base", &base], b"", "repository root");
    for path in ["", "/", "../src", "./src"] {
        let args = ["--base", &base, "--exclude", path];
        refused(&args, VALUE.as_bytes(), "--exclude requires");
    }
    // The search has a limit too.
    let many = format!("const apiKey = '{}';\n", "0123456789abcdef".repeat(40_000));
    fs::write(repo.path().join("src/many.ts"), many.repeat(2)).unwrap();
    assert_eq!(ask(&repo, &["--base", &base], VALUE.as_bytes()).0, 0);
    fs::write(repo.path().join("src/more.ts"), many.replace("def", "fed")).unwrap();
    refused(&["--base", &base], VALUE.as_bytes(), "credentials exceed");
    fs::remove_file(repo.path().join("src/more.ts")).unwrap();
    let large = format!("const apiKey = '{VALUE}';{}", " ".repeat(2 * 1024 * 1024));
    fs::write(repo.path().join("src/large.ts"), large).unwrap();
    refused(&["--base", &base], VALUE.as_bytes(), "src/large.ts");
    let without = ["--base", &base, "--exclude", "src/large.ts"];
    assert_eq!(ask(&repo, &without, VALUE.as_bytes()).0, 0);
}

#[test]
fn every_credential_that_the_gate_reports_is_found() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let values: Vec<_> = (0..9).map(|n| format!("value-{n}-of-nine")).collect();
    let v = |n: usize| values[n].as_str();
    let script = format!(
        "const apiKey = '{}';\nlet api_key: string = \"{}\", clientSecret = `{}`;\nsend({{\n  accessToken:\n    '{}',\n  'auth-token': '{}',\n  PRIVATE_KEY: `\n{}\n`,\n}});\nconst other = '{}';\n",
        v(0),
        v(1),
        v(2),
        v(3),
        v(4),
        v(5),
        v(6),
    );
    let view = format!(
        "export const View = () => <Form options={{{{ password: \"{}\" }}}}>{{() => {{ const apiKey = '{}'; }}}}</Form>;\n",
        v(7),
        v(8),
    );
    repo.commit(&[("src/a.ts", &script), ("src/view.tsx", &view)]);
    let report = repo.gate(&["--base", &base, "--head", "HEAD"]);
    let found: Vec<_> = report["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|task| task["rule"] == "alchemi.security.credential-literal")
        .map(|task| {
            format!(
                "[credential from {}:{}]",
                task["file"].as_str().unwrap(),
                task["line"]
            )
        })
        .collect();
    assert_eq!(found.len(), 8, "{report:#}");
    let clean = redact(&repo, &format!("{script}{view}"));
    for place in &found {
        assert!(clean.contains(place), "{place} is not in {clean}");
    }
    let left: Vec<_> = values.iter().filter(|v| clean.contains(*v)).collect();
    assert_eq!(left, [v(6)]);
}
