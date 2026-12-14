//! Compile only the fixed synthetic app. Never accept a project, scheme or source argument.
use super::*;
use std::{fs, path::Path, process::Command};

#[test]
#[ignore = "requires Xcode, XcodeGen and an iOS simulator runtime"]
fn synthetic_ios_journeys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("sample");
    fs::create_dir_all(root.join("App"))?;
    fs::create_dir(root.join("Checks"))?;
    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../../../fixtures/ios-journeys/", $name))
        };
    }
    fs::write(root.join("App/App.swift"), fixture!("App/App.swift"))?;
    fs::write(
        root.join("Checks/Alchemi.swift"),
        fixture!("Checks/Alchemi.swift"),
    )?;
    fs::write(root.join("project.yml"), fixture!("project.yml"))?;
    let contract = dir.path().join("contract.json");
    fs::write(&contract, fixture!("contract.json"))?;
    assert!(
        Command::new("xcodegen")
            .arg("generate")
            .current_dir(&root)
            .status()?
            .success()
    );
    let mut files = swift_sources(&root)?;
    let plan = journeys::Plan::load(&contract, &root, "Aurum.xcodeproj", &files)?;
    let lines = plan.swift.lines().collect::<Vec<_>>();
    files.insert(plan.source.clone(), plan.swift.as_bytes().to_vec());
    let files = files
        .iter()
        .map(|(key, value)| Ok((key.as_str(), encode(value)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let output = Command::new("xcrun")
        .args(["simctl", "list", "runtimes", "-j"])
        .output()?;
    assert!(output.status.success());
    let list: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let (runtime, phones) = list["runtimes"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|r| {
            if r["isAvailable"] != true || !r["identifier"].as_str()?.contains(".iOS-") {
                return None;
            }
            let devices = r["supportedDeviceTypes"]
                .as_array()?
                .iter()
                .filter_map(|d| d["identifier"].as_str())
                .filter(|s| s.contains(".iPhone-"))
                .collect::<Vec<_>>();
            let small = devices
                .iter()
                .find(|s| s.ends_with('e') || s.contains("-SE-"))?;
            let large = devices.iter().find(|s| s.ends_with("-Max"))?;
            Some((r["identifier"].as_str()?, [*small, *large]))
        })
        .context("requires compatible compact and Max iPhones")?;
    let worker = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/macos-vm");
    let mut swift = String::from("import Foundation\n");
    let mut expected = vec![];
    for (i, device) in phones.iter().enumerate() {
        let simulator = Simulator {
            device: device.to_string(),
            runtime: runtime.to_string(),
            appearance: if i == 0 { "light" } else { "dark" },
            content_size: "accessibility-extra-extra-extra-large",
        };
        let input = serde_json::to_string(&Request {
            files: &files,
            scheme: "Aurum",
            project: Some("Aurum.xcodeproj"),
            simulator: Some(&simulator),
            attempt: 1,
        })?;
        // No command-line input to this temporary worker. Include only a literal
        // synthetic request and run the real guest parser and simulator lifecycle.
        assert!(!input.contains(['\\', '#', '\n']));
        swift.push_str(&format!(
            r##"
do {{
    let work = URL(fileURLWithPath: "work{i}", isDirectory: true).standardizedFileURL
    try FileManager.default.createDirectory(at: work, withIntermediateDirectories: false)
    let input = Data(#"{input}"#.utf8)
    let reply = try XcodeTest.execute(input, work: work)
    try reply.write(to: URL(fileURLWithPath: "reply{i}"))
}}
"##
        ));
        expected.push(source_sha256(input.as_bytes()));
    }
    fs::write(dir.path().join("main.swift"), swift)?;
    let mut compiler = Command::new("xcrun");
    compiler.current_dir(dir.path()).args([
        "swiftc",
        "-swift-version",
        "6",
        "-warnings-as-errors",
        "-O",
    ]);
    for file in [
        "Wire.swift",
        "SwiftBuild.swift",
        "SwiftDiagnostics.swift",
        "XcodeTest.swift",
    ] {
        compiler.arg(worker.join(file));
    }
    assert!(
        compiler
            .args(["main.swift", "-o", "probe"])
            .status()?
            .success()
    );
    assert!(
        Command::new(dir.path().join("probe"))
            .current_dir(dir.path())
            .status()?
            .success()
    );
    for (i, digest) in expected.iter().enumerate() {
        let data = fs::read(dir.path().join(format!("reply{i}")))?;
        let text = std::str::from_utf8(&data)?;
        for hidden in [
            "testProbe",
            "AlchemiJourney",
            "refunded",
            "Text clipped",
            "synthetic checkout",
        ] {
            assert!(!text.contains(hidden));
        }
        let rows = validate(
            &data,
            digest,
            &BTreeMap::from([(plan.source.as_str(), lines.len())]),
        )?;
        assert_eq!(rows.len(), 5);
        for ((key, _), failure) in plan.probes.iter().zip([
            None,
            None,
            None,
            Some("XCTFail(\"Expected transition missing\")"),
            Some("performAccessibilityAudit(for: .textClipped)"),
        ]) {
            let row = rows
                .iter()
                .find(|row| row.ui && row.id == *key)
                .context("missing generated UI test")?;
            if let Some(expected) = failure {
                assert!(row.status == Status::Failed);
                let location = row.location.as_ref().context("missing failure location")?;
                assert_eq!(location.file, plan.source);
                assert!(lines[location.line - 1].contains(expected));
            } else {
                assert!(row.status == Status::Passed);
            }
        }
        println!(
            "{} matched both controls, the working tap, dead button and clipping failure",
            phones[i]
        );
    }
    Ok(())
}
