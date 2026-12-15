//! Verify an additive test patch on an identical sample of implementation changes.
mod generate;
use super::{
    Files,
    challenge::{self, Experiment},
    edits, execute,
};
use crate::sources;
use alchemi_core::{
    audit::{Check, PythonTests, Status},
    strengthen::{Replay, Report},
};
use anyhow::{Context, Result, ensure};
pub(super) use generate::selected_candidate;
use std::{
    fmt::Write as _,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    selection: challenge::Selection,
    /// Patch output includes test inputs. Review before sharing or applying.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Text,
    Json,
    Html,
    Patch,
}

// Fixed root-level filenames avoid inherited symlinks. Check ignored and dangling entries too.
fn vacant(root: &Path, file: &str) -> Result<()> {
    ensure!(
        matches!(root.join(file).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
        "generated test path already exists or cannot be checked"
    );
    for name in [".gitignore", ".ignore"] {
        let path = root.join(name);
        if path.try_exists()? {
            let text = sources::read(&path)?;
            let mut rules = ignore::gitignore::GitignoreBuilder::new(root);
            for line in text.lines() {
                rules.add_line(None, line)?;
            }
            ensure!(
                !rules.build()?.matched(file, false).is_ignore(),
                "generated test path is ignored"
            );
        }
    }
    Ok(())
}

pub(super) fn patch(tests: &[generate::Candidate]) -> Result<String> {
    let mut out = String::new();
    for test in tests {
        append_patch(&mut out, &test.evidence.file, &test.source)?;
    }
    Ok(out)
}

pub(super) fn append_patch(out: &mut String, file: &str, source: &str) -> Result<()> {
    writeln!(
        out,
        "diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1,{} @@",
        source.lines().count()
    )?;
    for line in source.lines() {
        writeln!(out, "+{line}")?;
    }
    ensure!(
        out.len() <= edits::MAX_PATCH,
        "generated patch exceeds 64 KiB"
    );
    Ok(())
}

fn controls(exp: &Experiment, files: &Files) -> Result<Vec<Check>> {
    let project = &exp.project;
    let inputs = execute::runtime_files(&project.spec, files)?;
    let mut runs = Vec::new();
    for _ in 0..2 {
        let checks = execute::checks(&project.spec, &inputs, project.runner.as_ref())?;
        exp.check_fresh()?;
        ensure!(
            checks
                .iter()
                .all(|c| c.is_test() || c.status == Status::Passed),
            "control build or typecheck unavailable"
        );
        let name = Check::agreed_test(&checks)
            .context("missing or inconsistent control suite")?
            .name;
        let test = checks
            .into_iter()
            .find(|c| c.name == name)
            .context("missing control suite")?;
        ensure!(
            test.status != Status::Unverified,
            "control test run incomplete"
        );
        runs.push(test);
    }
    Ok(runs)
}

// Bind the expanded suite to every original test, not just its collection size.
fn retained_suite(
    exp: &Experiment,
    files: &Files,
    tests: &[generate::Candidate],
    after: &alchemi_core::challenge::Report,
    count: Option<u32>,
) -> Result<Option<String>> {
    if after.python_tests.is_none() && after.node_tests.is_none() {
        return Ok(None);
    }
    let p = &exp.project;
    let inputs = execute::runtime_files(&p.spec, files)?;
    let runner = p.runner.as_ref().context("missing suite runner")?;
    let bytes = if let Some(framework) = after.python_tests {
        let added: Vec<_> = tests
            .iter()
            .map(|t| {
                let file = &t.evidence.file;
                match framework {
                    PythonTests::Unittest => format!(
                        "{}.Regression.test_observed_output",
                        file.trim_end_matches(".py")
                    ),
                    PythonTests::Pytest => format!("{file}::Regression::test_observed_output"),
                }
            })
            .collect();
        let data =
            serde_json::json!({"framework":framework,"files":inputs,"added":added}).to_string();
        runner.python_suite(&data)?
    } else {
        let added: Vec<_> = tests
            .iter()
            .map(|t| (&t.evidence.file, &t.caption))
            .collect();
        let data = serde_json::json!({"files":inputs,"added":added}).to_string();
        runner.node_suite(&data)?
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Collection {
        id: String,
        retained: String,
        collected: u32,
        failed: u32,
        skipped: u32,
    }
    exp.check_fresh()?;
    let result: Collection = serde_json::from_slice(&bytes)
        .ok()
        .context("invalid test collection")?;
    ensure!(
        Some(&result.id) == after.baseline[0].suite_id.as_ref()
            && Some(result.collected) == count
            && result.failed == 0
            && result.skipped == 0
            && result.retained.len() == 64
            && result
                .retained
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')),
        "unstable expanded test suite"
    );
    Ok(Some(result.retained))
}

fn strengthen(exp: &Experiment) -> Result<(Report, Option<String>)> {
    let (before, count) = exp.measure(&exp.original, true)?;
    let mut report = Report::new(before, count);
    if report.before.verdict == "incomplete" {
        report.reason = "The original sample was incomplete.";
        return Ok((report, None));
    }
    if report.before.summary.confirmed_gaps == 0 {
        return Ok((report, None));
    }
    let Some(plans) = generate::select(&exp.project.spec, &report.before) else {
        report.reason = "Cannot cover every gap with up to four exact examples. Use a manual assertion for variable HTTP responses.";
        return Ok((report, None));
    };
    let mut tests = generate::generate(exp, plans)?;
    let patch = patch(&tests)?;
    let mut base = exp.original.clone();
    for test in &tests {
        ensure!(
            base.insert(test.evidence.file.clone(), test.source.clone())
                .is_none(),
            "generated file collision"
        );
    }
    let (after, count) = exp.measure(&base, true)?;
    report.candidate_count = count;
    report.retained_suite_id = retained_suite(exp, &base, &tests, &after, count)?;
    ensure!(
        report.retained_suite_id == report.before.baseline[0].suite_id,
        "generated tests changed the original test collection"
    );
    // Invert one assertion at a time. A green run here means the suite may ignore this test.
    for test in &mut tests {
        let mut inverted = base.clone();
        inverted.insert(test.evidence.file.clone(), test.inverted.clone());
        test.evidence.controls = controls(exp, &inverted)?;
    }
    for (old, new) in report.before.trials.iter().zip(&after.trials) {
        if old.witnesses.is_empty() {
            continue;
        }
        ensure!(old.id == new.id, "changed mutation sample");
        let mut files = exp.replay(&base, new)?;
        for test in &tests {
            if test.evidence.covers(old) {
                files.insert(test.evidence.file.clone(), test.inverted.clone());
            }
        }
        report.replays.push(Replay {
            trial_id: old.id.clone(),
            controls: controls(exp, &files)?,
        });
    }
    report.tests = tests.into_iter().map(|t| t.evidence).collect();
    report.after = Some(after);
    report.prove(&patch);
    let output = report.verified.then_some(patch);
    Ok((report, output))
}

pub fn run(args: Args) -> Result<ExitCode> {
    let exp = challenge::prepare(args.selection)?;
    let (report, patch) = strengthen(&exp)?;
    exp.check_fresh()?;
    for test in &report.tests {
        vacant(&exp.project.root, &test.file)?;
    }
    let mut out = io::stdout().lock();
    match args.format {
        Format::Html => super::render::html(&mut out, include_str!("report.html"), &report)?,
        Format::Patch => {
            if let Some(patch) = patch {
                write!(out, "{patch}")?;
            } else {
                eprintln!("alchemi: {}", report.reason);
            }
        }
        Format::Json => {
            serde_json::to_writer_pretty(&mut out, &report)?;
            writeln!(out)?;
        }
        Format::Text => {
            let state = if report.verified {
                "VERIFIED"
            } else {
                "NO PATCH"
            };
            writeln!(
                out,
                "Alchemi strengthen  /  {state}\n{}\nOriginal snapshot   {}",
                report.reason, report.before.snapshot_id
            )?;
            challenge::print_review(&mut out, &report.before)?;
            if let Some(after) = &report.after {
                writeln!(
                    out,
                    "Detected   {} → {} of {} sampled changes   {} survivors remaining",
                    report.before.summary.detected,
                    after.summary.detected,
                    after.trials.len(),
                    after.summary.survived
                )?;
                writeln!(out, "Candidate snapshot  {}", after.snapshot_id)?;
            }
            if let (Some(original), Some(candidate), Some(_)) = (
                report.original_count,
                report.candidate_count,
                &report.retained_suite_id,
            ) {
                writeln!(out, "Tests   {original} retained   {candidate} total")?;
            }
            for test in &report.tests {
                writeln!(out, "  {}   {}", test.file, test.witnesses.join(", "))?;
            }
            if report.verified {
                writeln!(
                    out,
                    "Use --format patch to export the verified tests. Review their inputs before sharing."
                )?;
            }
        }
    }
    Ok(ExitCode::from(if report.verified {
        0
    } else if report.before.verdict == "incomplete"
        || report
            .after
            .as_ref()
            .is_some_and(|r| r.verdict == "incomplete")
    {
        2
    } else {
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_ignored_occupied_and_dangling_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "alchemi_f00d.test.mjs";
        assert!(vacant(root, name).is_ok());
        std::fs::write(root.join(".gitignore"), "*.test.mjs\n").unwrap();
        assert!(vacant(root, name).is_err());
        std::fs::write(root.join(".gitignore"), "*.test.mjs\n!alchemi*\n").unwrap();
        assert!(vacant(root, name).is_ok());
        std::fs::write(root.join(name), "user work").unwrap();
        assert!(vacant(root, name).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", root.join("test_alchemi.py")).unwrap();
            assert!(vacant(root, "test_alchemi.py").is_err());
        }
    }

    #[test]
    fn unverified_html_has_a_local_policy_and_escaped_data() {
        let mut bytes = Vec::new();
        super::super::render::html(
            &mut bytes,
            include_str!("report.html"),
            &serde_json::json!({"origin":"</script><img src=x>"}),
        )
        .unwrap();
        let html = String::from_utf8(bytes).unwrap();
        assert!(!html.contains("<img") && !html.contains("@DATA@") && !html.contains("@NONCE@"));
        assert!(html.contains("default-src 'none'") && html.contains("Filter changes"));
    }
}
