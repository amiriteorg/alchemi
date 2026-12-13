#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixListener,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn invoke(root: &Path, flags: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("inspect")
        .current_dir(root)
        .args(flags)
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_"));
    }
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if output.stdout.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture() -> tempfile::TempDir {
    let root = tempdir().unwrap();
    std::fs::write(
        root.path().join("app.ts"),
        r#"
        function loadSecret(id) { return fetch("PRIVATE_VALUE"); }
        function iterateSecret(ids){ for (const id of ids) loadSecret(id); }
        function again(ids){ for (const id of ids) loadSecret(id); }
    "#,
    )
    .unwrap();
    root
}

fn serve(reply: Value, code: i32) -> Value {
    let root = fixture();
    let dir = tempdir().unwrap();
    let path = dir.path().join("test.sock");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        let start = Instant::now();
        let mut socket = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(5) =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("missing local request {e}"),
            }
        };
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut input = BufReader::new(&socket);
        let mut len = None;
        for line in input.by_ref().lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some(size) = line.strip_prefix("Content-Length: ") {
                len = Some(size.parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; len.unwrap()];
        input.read_exact(&mut body).unwrap();
        let text = String::from_utf8(body).unwrap();
        for forbidden in [
            "PRIVATE_",
            "app.ts",
            "iterateSecret",
            "loadSecret",
            "again",
            "ids",
        ] {
            assert!(!text.contains(forbidden));
        }
        let request: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(request["n_predict"], 64);
        assert_eq!(request["stream"], false);
        let answer=json!({"content":reply.to_string(),"stop":true,"stop_type":"eos","truncated":false,"tokens_predicted":17,"tokens_evaluated":120}).to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            answer.len(),
            answer
        )
        .unwrap();
    });
    let config = format!("efficiency={}", path.display());
    let result = invoke(
        root.path(),
        &["--model", &config, "--max-model-calls", "1"],
        code,
    );
    handle.join().unwrap();
    result
}

#[test]
fn scoped_requests_can_only_choose_a_host_action() {
    let report = serve(json!({"action":"measure","sites":[1,2]}), 1);
    assert_eq!(report["modelCalls"], 1);
    assert_eq!(report["findings"].as_array().unwrap().len(), 2);
    for f in report["findings"].as_array().unwrap() {
        assert_eq!(f["triage"]["status"], "accepted");
        assert_eq!(f["triage"]["action"], "measure");
        assert!(f.get("patch").is_none());
    }
}

#[test]
fn invented_sites_prose_and_unrelated_actions_never_change_the_findings() {
    for reply in [
        json!({"action":"measure","sites":[1,3]}),
        json!({"action":"measure","sites":[1,1]}),
        json!({"action":"measure","sites":[1,2],"patch":"PRIVATE_RESPONSE"}),
        json!({"action":"PRIVATE_RESPONSE","sites":[1,2]}),
    ] {
        let report = serve(reply, 2);
        assert_eq!(report["findings"].as_array().unwrap().len(), 2);
        assert_eq!(report["findings"][0]["triage"]["status"], "unavailable");
        assert_eq!(report["modelCalls"], 1);
    }
}

#[test]
fn reject_checkout_sockets_and_allow_a_zero_call_cap() {
    let root = fixture();
    let dir = tempdir().unwrap();
    for path in [
        "efficiency=https://example.invalid",
        "efficiency=relative.sock",
        "unknown=/tmp/model.sock",
    ] {
        assert_eq!(invoke(root.path(), &["--model", path], 2), Value::Null);
    }
    let inside = root.path().join("model.sock");
    let _inside = UnixListener::bind(&inside).unwrap();
    let arg = format!("efficiency={}", inside.display());
    assert_eq!(invoke(root.path(), &["--model", &arg], 2), Value::Null);
    let outside = dir.path().join("model.sock");
    let listener = UnixListener::bind(&outside).unwrap();
    listener.set_nonblocking(true).unwrap();
    let alias = dir.path().join("alias.sock");
    std::os::unix::fs::symlink(&outside, &alias).unwrap();
    let alias_arg = format!("efficiency={}", alias.display());
    assert_eq!(
        invoke(root.path(), &["--model", &alias_arg], 2),
        Value::Null
    );
    let arg = format!("efficiency={}", outside.display());
    assert_eq!(
        invoke(root.path(), &["--model", &arg, "--model", &arg], 2),
        Value::Null
    );
    assert_eq!(
        invoke(root.path(), &["--model", &arg, "--pass", "apple"], 2),
        Value::Null
    );
    let report = invoke(root.path(), &["--model", &arg, "--max-model-calls", "0"], 2);
    assert_eq!(report["modelCalls"], 0);
    assert_eq!(report["findings"][0]["triage"]["status"], "budget");
    assert!(listener.accept().is_err());
}
