//! Contract-free smoke checks for a local, already-built website.
use super::{Format, browser, execute::Files, render};
use crate::{sandbox::Runner, sources};
use alchemi_core::{
    audit::Status,
    explore::{Action, Effect, Reading, Report, View},
    fingerprint,
    journey::Viewport,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    /// Directory containing the static site. Point directly at the built output.
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Relative HTML path. Repeat for up to eight pages. Defaults to all pages.
    #[arg(long)]
    page: Vec<String>,
    /// Maximum interactive controls per page and viewport.
    #[arg(long,default_value_t=4,value_parser=clap::value_parser!(u8).range(1..=8))]
    limit: u8,
    /// Require the snapshot ID from a previous exploration with the same options.
    #[arg(long)]
    snapshot: Option<String>,
    /// Immutable local image ID with Chromium, Playwright and axe.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute socket path of the Linux engine.
    #[arg(long, visible_alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

fn assets(root: &Path) -> Result<Files> {
    let mut files = Files::new();
    let mut size = 0;
    for name in sources::inventory(root)?
        .into_iter()
        .filter(|n| browser::available(n))
    {
        ensure!(sources::valid_relative_path(&name), "unsupported site path");
        let body = browser::read(&root.join(&name), &name)?;
        size += name.len() + body.len();
        ensure!(
            size <= 8 * 1024 * 1024 && files.len() < 1000,
            "site exceeds 8 MiB or 1000 assets"
        );
        files.insert(name, body);
    }
    Ok(files)
}

fn valid(reading: &Reading, limit: u8, viewport: Viewport) -> bool {
    let mut stops = BTreeSet::new();
    reading
        .controls
        .iter()
        .filter_map(|c| c.tab_stop)
        .all(|n| matches!(viewport, Viewport::Desktop) && n <= 32 && stops.insert(n))
        && reading.load_ms <= 10000
        && reading.lcp_ms.is_none_or(|v| v <= 10000)
        && reading
            .layout_shift
            .is_none_or(|v| v.is_finite() && v >= 0.0)
        && reading.total <= 2000
        && reading.excluded_links <= 2000 - reading.total
        && reading.controls.len() == reading.total.min(limit.into())
        && reading
            .controls
            .iter()
            .all(|c| (1..=64).contains(&c.path.len()) && !c.path.contains(&0))
        && reading
            .controls
            .windows(2)
            .all(|pair| pair[0].path < pair[1].path)
        && reading.violations.len() <= 256
        && reading.violations.iter().all(|v| {
            v.nodes > 0
                && (1..=80).contains(&v.rule.len())
                && v.rule
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    effect: Effect,
}

fn exercise(runner: &Runner, files: &Files, page: &str, viewport: Viewport, limit: u8) -> View {
    let run = |options| {
        let data = json!({"files":files,"page":page,"viewport":viewport,"explore":options});
        runner.journey(&data.to_string()).ok()
    };
    let reading = run(json!({"limit":limit}))
        .and_then(|bytes| serde_json::from_slice::<Reading>(&bytes).ok())
        .filter(|r| valid(r, limit, viewport));
    let mut actions = vec![];
    if let Some(r) = &reading {
        for (i, c) in r.controls.iter().enumerate() {
            let activate = || {
                run(json!({"limit":limit,"pick":i,"path":c.path,"kind":c.kind}))
                    .and_then(|bytes| serde_json::from_slice::<Reply>(&bytes).ok())
                    .map_or(Effect::Unavailable, |reply| reply.effect)
            };
            let first = activate();
            // Reproduce apparent failures and silent clicks from clean state.
            let repeat =
                (first.status() == Status::Failed || first == Effect::Unchanged).then(activate);
            actions.push(Action::new(first, repeat));
        }
    }
    View {
        page: page.to_string(),
        viewport,
        status: Status::Unverified,
        reading,
        actions,
    }
}

fn print(report: &Report, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Html => return render::html(&mut out, include_str!("report.html"), report),
        Format::Json => serde_json::to_writer_pretty(&mut out, report)?,
        Format::Text => {
            let s = &report.summary;
            writeln!(out, "Alchemi explore  /  {}", report.verdict.to_uppercase())?;
            writeln!(
                out,
                "{} of {} pages   {} views passed   {} failed   {} incomplete",
                report.views.len() / 2,
                report.pages_available,
                s.passed,
                s.failed,
                s.unverified
            )?;
            writeln!(
                out,
                "{} controls sampled   {} beyond limit   {} links excluded",
                s.actions, s.skipped, s.excluded_links
            )?;
            for v in &report.views {
                writeln!(out, "\n{:?}   {} / {:?}", v.status, v.page, v.viewport)?;
                let Some(r) = &v.reading else {
                    writeln!(
                        out,
                        "  No browser reading. Check the image, socket, site and deadline."
                    )?;
                    continue;
                };
                writeln!(
                    out,
                    "  {} ms load   {} px overflow   {} page errors   {} blocked requests",
                    r.load_ms, r.overflow_px, r.page_errors, r.blocked_requests
                )?;
                if r.blank {
                    writeln!(out, "  Blank page. Check startup and rendering.")?;
                }
                for violation in &r.violations {
                    writeln!(
                        out,
                        "  axe.{}   {:?}   {} nodes",
                        violation.rule, violation.impact, violation.nodes
                    )?;
                }
                for (target, action) in r.controls.iter().zip(&v.actions) {
                    let path = target
                        .path
                        .iter()
                        .map(|n| format!(" > :nth-child({n})"))
                        .collect::<String>();
                    writeln!(
                        out,
                        "  {:?}   {:?}   :root{path}\n    {}",
                        target.kind, action.effect, action.advice
                    )?;
                    if matches!(v.viewport, Viewport::Desktop) {
                        if let Some(n) = target.tab_stop {
                            writeln!(out, "    Reached after {n} Tab presses.")?;
                        } else {
                            writeln!(
                                out,
                                "    Focus did not reach this control within 32 Tab presses."
                            )?;
                        }
                    }
                }
            }
            writeln!(out, "\nSnapshot   {}", report.snapshot_id)?;
            write!(
                out,
                "These are browser observations. Supply acceptance journeys to verify intended behavior."
            )?;
        }
    }
    writeln!(out)?;
    Ok(())
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize().context("cannot open site")?;
    ensure!(root.is_dir(), "expected a site directory");
    ensure!(
        !matches!(args.sandbox_backend, Some(crate::sandbox::Backend::MacosVm)),
        "browser exploration requires a Linux guest"
    );
    let runner = Runner::new(
        args.sandbox_image,
        args.docker_socket,
        args.sandbox_backend.unwrap_or_default(),
    )?;
    let files = assets(&root)?;
    let available: BTreeSet<_> = files
        .keys()
        .filter(|name| name.ends_with(".html"))
        .cloned()
        .collect();
    ensure!(
        !available.is_empty(),
        "no HTML pages found. Point at the built static site directory"
    );
    let selection = if args.page.is_empty() {
        available.clone()
    } else {
        let selected: BTreeSet<_> = args.page.iter().cloned().collect();
        ensure!(
            selected.len() == args.page.len() && selected.is_subset(&available),
            "expected unique relative HTML paths in this site"
        );
        selected
    };
    ensure!(selection.len() <= 8, "select up to eight pages with --page");
    let options = serde_json::to_string(&(args.limit, &selection))?;
    let id = fingerprint(
        ["explore/v1", &runner.identity, &options]
            .into_iter()
            .chain(
                files
                    .iter()
                    .flat_map(|(name, data)| [name.as_str(), data.as_str()]),
            ),
    );
    ensure!(
        args.snapshot.is_none_or(|s| s == id),
        "stale exploration snapshot"
    );
    let mut report = Report {
        version: 1,
        snapshot_id: id,
        image: runner.image.clone(),
        limit: args.limit,
        pages_available: available.len(),
        views: vec![],
        summary: Default::default(),
        verdict: "incomplete",
    };
    for page in selection {
        for viewport in [Viewport::Mobile, Viewport::Desktop] {
            report
                .views
                .push(exercise(&runner, &files, &page, viewport, args.limit));
        }
    }
    ensure!(assets(&root)? == files, "site changed during exploration");
    report.finish();
    print(&report, args.format)?;
    Ok(ExitCode::from(match report.verdict {
        "clear" => 0,
        "failed" => 1,
        _ => 2,
    }))
}
