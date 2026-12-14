use super::*;

const SPEC: &str = "name: P\ntargets:\n  Unit:\n    type: bundle.unit-test\n    platform: macOS\n    sources: [Specs, {path: Lib}]\n";

fn read(spec: &str, budget: usize) -> Result<Targets, &'static str> {
    let files = [
        "app/Specs/OneTests.swift",
        "app/Lib/F.swift",
        "app/Library/G.swift",
        "Lib/H.swift",
        "app/Lib/main.ts",
    ]
    .map(|file| (file.to_string(), String::new()))
    .into();
    let mut targets = Targets::default();
    let mut left = budget;
    targets.add("app/", spec, &files, &mut left)?;
    Ok(targets)
}

#[test]
fn only_manifest_relative_members_within_the_budget() {
    let targets = read(SPEC, 5).unwrap();
    assert_eq!(targets.members.len(), 2);
    assert_eq!(targets.owners("app/Lib/F.swift"), [0]);
    assert_eq!(targets.owners("app/Specs/OneTests.swift"), [0]);
    assert!(read(SPEC, 4).is_err());
    assert!(read(&SPEC.replace("Lib", "./Lib/"), 5).unwrap().members == targets.members);
}

#[test]
fn invalid_or_indirect_sources_cannot_supply_a_partial_target() {
    for entry in [
        "../Lib",
        "/Lib",
        "Lib//F.swift",
        "Lib/../F.swift",
        "*.swift",
        "Lib/*",
        "${SRCROOT}/Lib",
        "C:/Lib",
        "'Lib\\F.swift'",
        "''",
        "!foo Lib",
        "Lib, excludes: [F.swift]",
        "Lib, path: Other.swift",
        "Lib, optional: true",
        "&alias Lib",
    ] {
        let spec = SPEC.replace("path: Lib", &format!("path: {entry}"));
        assert!(read(&spec, 10).unwrap().members.is_empty(), "{entry}");
    }
    for spec in [
        SPEC.replace("unit-test", "ui-testing"),
        SPEC.replace("macOS", "[macOS, iOS]"),
        SPEC.replace("Specs", "&s Specs, *s"),
        format!("{SPEC}    templates: [Common]"),
        format!("{SPEC}    sources: []"),
        format!("{SPEC}include: other.yml"),
        format!("{SPEC}---\n{SPEC}"),
        format!("{SPEC}bad: ["),
        format!("{SPEC}nest: {}1{}", "[".repeat(32), "]".repeat(32)),
        format!("{SPEC}#{}", "x".repeat(256 * 1024)),
        format!("{SPEC}list: [{}]", "1,".repeat(16_384)),
        SPEC.replace("name: P", "name: P\ntargets: {}"),
        SPEC.replace("targets:", "tag: |\n  targets:\ntargets: {}\nmissing:"),
    ] {
        assert!(
            read(&spec, 10).unwrap().members.is_empty(),
            "{}",
            &spec[..spec.len().min(120)]
        );
    }
}

#[test]
fn shared_files_retain_distinct_owners_and_missing_files_are_absent() {
    let extra = "  Unit2: {type: bundle.unit-test, platform: macOS, sources: [Lib/F.swift, missing.swift, Lib/main.ts]}";
    let targets = read(&format!("{SPEC}{extra}"), 8).unwrap();
    assert_eq!(targets.members.len(), 2);
    assert_eq!(targets.owners("app/Lib/F.swift"), [0, 1]);
    assert_eq!(targets.owners("app/Specs/OneTests.swift"), [0]);
}

#[test]
fn project_and_source_limits_accept_the_boundary() {
    let at_limit = format!("{SPEC}#{}", "x".repeat(256 * 1024 - SPEC.len() - 1));
    assert!(project(&at_limit).is_some());
    assert!(project(&format!("{at_limit}x")).is_none());
    for (n, valid) in [(31, true), (32, false)] {
        let doc = format!("{SPEC}nest: {}1{}", "[".repeat(n), "]".repeat(n));
        assert_eq!(project(&doc).is_some(), valid);
    }
    for (n, valid) in [(256, true), (257, false)] {
        let targets = (1..n)
            .map(|i| format!("  Other{i}: {{}}\n"))
            .collect::<String>();
        assert_eq!(project(&format!("{SPEC}{targets}")).is_some(), valid);
        let spec = SPEC.replace("Specs, {path: Lib}", &"Lib,".repeat(n));
        assert_eq!(sources(&project(&spec).unwrap()["Unit"]).is_some(), valid);
    }
    for (n, valid) in [(1024, true), (1025, false)] {
        assert_eq!(source(&Value::Text("x".repeat(n))).is_some(), valid);
    }
}
