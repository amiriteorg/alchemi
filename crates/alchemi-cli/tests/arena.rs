use serde_json::Value;
use std::process::Command;

#[test]
fn embedded_arena_is_independent_of_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".alchemi.toml"), "malformed").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(dir.path())
        .args(["arena", "run"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let data: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(data["corpus"], "web-seed-v1");
    assert_eq!(data["summary"]["matched"], 13);
    assert_eq!(data["summary"]["precision"], 1.0);
    assert_eq!(data["summary"]["recall"], 1.0);
    assert_eq!(data["falsePositivesPerKloc"], 0.0);
    assert_eq!(data["rules"].as_object().unwrap().len(), 8);
    assert_eq!(data["files"], 5);
    assert_eq!(
        data["corpusId"],
        "53a753108b66a3f377f97dafc374d50347046dd5c181cfe40468011056081f0b"
    );
    assert_eq!(data["lines"], 43);
    assert_eq!(data["latencyUs"]["runs"], 21);
    assert!(data["differences"].as_array().unwrap().is_empty());
    assert!(
        data["latencyUs"]["p95"].as_u64().unwrap() >= data["latencyUs"]["p50"].as_u64().unwrap()
    );
    assert!(
        !String::from_utf8(result.stdout)
            .unwrap()
            .contains("PRIVATE_")
    );
}
