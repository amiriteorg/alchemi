//! Operator-managed, create-only tracking notes outside the candidate checkout.
use super::super::{execute, suite};
use super::{Files, Project, Runtime, Selection, base, replay, spec};
use alchemi_core::{
    audit::TestSuite,
    fingerprint,
    quarantine::{LABEL, Note, SAMPLES, sole_failure},
    review::{Report, Trial},
    strengthen::digest,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Location {
    /// Local repository root.
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Dedicated, existing operator directory outside the checkout.
    #[arg(long)]
    store: PathBuf,
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Run six fresh collections at a fixed commit. Track a repeated single-test flip.
    Add {
        #[command(flatten)]
        location: Location,
        #[arg(long, default_value = "HEAD")]
        head: String,
        #[command(flatten)]
        runtime: Runtime,
    },
    /// Show active and released tracking notes.
    List(Location),
    /// Restore ordinary gating immediately and retain the original evidence.
    Release {
        #[command(flatten)]
        location: Location,
        #[arg(long)]
        id: String,
    },
}

struct Store {
    dir: PathBuf,
    notes: BTreeMap<String, Note>,
    released: BTreeSet<String>,
}

impl Store {
    fn open(root: &Path, dir: &Path) -> Result<Self> {
        ensure!(
            fs::symlink_metadata(dir)?.is_dir(),
            "use a dedicated operator directory"
        );
        let dir = dir.canonicalize()?;
        ensure!(
            !dir.starts_with(root.canonicalize()?),
            "keep quarantine state outside the checkout"
        );
        let mut notes = BTreeMap::new();
        let mut released = BTreeSet::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            ensure!(
                entry.file_type()?.is_file() && notes.len() + released.len() < 1024,
                "invalid or oversized quarantine store"
            );
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid tracking filename"))?;
            let mut raw = String::new();
            fs::File::open(entry.path())?
                .take(16385)
                .read_to_string(&mut raw)?;
            ensure!(raw.len() <= 16384, "oversized quarantine entry");
            if let Some(id) = name.strip_suffix(".released") {
                ensure!(raw == format!("{id}\n"), "invalid release marker");
                released.insert(id.to_owned());
            } else {
                let id = name
                    .strip_suffix(".json")
                    .context("unexpected file in quarantine store")?;
                ensure!(id == digest(&raw), "tracking note digest mismatch");
                let note: Note = serde_json::from_str(&raw).context("invalid tracking note")?;
                ensure!(
                    note.failure_id().is_some(),
                    "insufficient quarantine evidence"
                );
                notes.insert(id.to_owned(), note);
            }
        }
        ensure!(
            notes.len() <= 512 && released.iter().all(|id| notes.contains_key(id)),
            "orphan release or too many quarantine notes"
        );
        let mut active = BTreeSet::new();
        for (id, n) in &notes {
            ensure!(
                released.contains(id)
                    || active.insert((&n.scope_id, &n.attempts[0].suite_id, n.failure_id())),
                "duplicate active tracking notes"
            );
        }
        Ok(Self {
            dir,
            notes,
            released,
        })
    }

    fn publish(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(self.dir.join(name))
            .context("cannot publish a new tracking record")?;
        Ok(())
    }

    fn listing(&self) -> Value {
        let entries = self
            .notes
            .iter()
            .map(|(id, n)| {
                json!({
                    "id":id,"label":n.label,"framework":n.framework,"commit":n.commit,
                    "failureId":n.failure_id(),"suiteId":n.attempts[0].suite_id,
                    "failures":n.attempts.iter().filter(|a|a.failed==1).count(),
                    "released":self.released.contains(id)
                })
            })
            .collect::<Vec<_>>();
        json!({"version":1,"entries":entries})
    }
}

fn framework(p: &Project) -> Result<&'static str> {
    if p.spec.node_tests.is_some() {
        return Ok("node:test");
    }
    Ok(p.spec
        .python_tests
        .context("configure nodeTests or pythonTests in the trusted contract")?
        .label())
}

// A change to the test inputs, operator contract or runner requires fresh admission.
fn scope(p: &Project, files: &Files) -> Result<String> {
    let selected = execute::runtime_files(&p.spec, files)?;
    let spec = serde_json::to_string(&p.spec)?;
    let runner = p.runner.as_ref().context("missing runner")?;
    let tests: Vec<_> = selected
        .iter()
        .filter(|(k, _)| replay::test(k) || matches!(**k, "package.json" | "tsconfig.json"))
        .collect();
    ensure!(
        tests.iter().any(|(k, _)| replay::test(k)),
        "no recognized native test inputs"
    );
    Ok(fingerprint(
        ["quarantine/v1", &runner.identity, &spec]
            .into_iter()
            .chain(tests.into_iter().flat_map(|(&k, &v)| [k, v])),
    ))
}

fn add(location: Location, head: String, runtime: Runtime) -> Result<(Value, u8)> {
    let root = location.path.canonicalize()?;
    let store = Store::open(&root, &location.store)?;
    let commit = base::resolve(&root, &head)?;
    let p = super::load_project(&root, runtime, true)?
        .context("supply --spec, sandbox image and endpoint")?;
    let label = framework(&p)?;
    let runner = p.runner.as_ref().context("missing runner")?;
    let files = base::load(
        &root,
        &commit,
        Selection {
            browser: p.has_journeys(),
            ..Default::default()
        },
    )?;
    let scope_id = scope(&p, &files)?;
    let selected = execute::runtime_files(&p.spec, &files)?;
    let mut trials = Vec::new();
    for _ in 0..SAMPLES {
        let Some(t) = suite::replay(&p.spec, &selected, runner) else {
            return Ok((
                json!({"version":1,"status":"incomplete","attempts":trials}),
                2,
            ));
        };
        trials.push(t);
    }
    let path = p.spec_path.as_deref().context("missing contract")?;
    ensure!(
        base::resolve(&root, &head)? == commit
            && !path.canonicalize()?.starts_with(&root)
            && serde_json::to_string(
                &spec::load(&root, Some(path), None, None, &p.documents, false)?.spec
            )? == serde_json::to_string(&p.spec)?,
        "quarantine inputs changed"
    );
    let note = Note {
        version: 1,
        label: LABEL.into(),
        framework: label.into(),
        commit,
        snapshot_id: p.snapshot_id(&files)?,
        scope_id,
        attempts: trials
            .try_into()
            .map_err(|_| anyhow::anyhow!("incomplete sample"))?,
    };
    let Some(failure) = note.failure_id() else {
        return Ok((
            json!({"version":1,"status":"not-admitted","attempts":note.attempts}),
            1,
        ));
    };
    ensure!(store.notes.len() < 512, "quarantine store is full");
    ensure!(
        !store
            .notes
            .iter()
            .any(|(id, n)| !store.released.contains(id)
                && n.scope_id == note.scope_id
                && n.attempts[0].suite_id == note.attempts[0].suite_id
                && n.failure_id() == Some(failure)),
        "test already has an active tracking note"
    );
    let raw = serde_json::to_string_pretty(&note)?;
    let id = digest(&raw);
    store.publish(&format!("{id}.json"), raw.as_bytes())?;
    Ok((json!({"version":1,"status":"added","id":id,"note":note}), 0))
}

pub fn run(cmd: Command) -> Result<ExitCode> {
    let (value, code) = match cmd {
        Command::List(l) => (Store::open(&l.path, &l.store)?.listing(), 0),
        Command::Release { location: l, id } => {
            let store = Store::open(&l.path, &l.store)?;
            ensure!(
                store.notes.contains_key(&id) && !store.released.contains(&id),
                "unknown or released note"
            );
            store.publish(&format!("{id}.released"), format!("{id}\n").as_bytes())?;
            (json!({"version":1,"status":"released","id":id}), 0)
        }
        Command::Add {
            location,
            head,
            runtime,
        } => add(location, head, runtime)?,
    };
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &value)?;
    writeln!(out)?;
    Ok(ExitCode::from(code))
}

pub(super) struct Gate {
    store: Store,
    first: Option<Trial>,
    matched: Option<String>,
    retries: Vec<Option<Trial>>,
    excluded: bool,
}

impl Gate {
    pub fn open(root: &Path, dir: &Path, output: &Path) -> Result<Self> {
        let store = Store::open(root, dir)?;
        ensure!(
            !output.starts_with(&store.dir),
            "keep CI output outside the tracking directory"
        );
        Ok(Self {
            store,
            first: None,
            matched: None,
            retries: vec![],
            excluded: false,
        })
    }

    pub fn observe(
        &mut self,
        p: &Project,
        report: &Report,
        before: &Files,
        after: &Files,
        collection: Option<&TestSuite>,
    ) -> Result<()> {
        let label = framework(p)?;
        let Some(suite) = collection else {
            return Ok(());
        };
        let first = suite::observation(suite);
        self.first = Some(first.clone());
        if !sole_failure(report, label)
            || first.failed != 1
            || self.store.notes.len() == self.store.released.len()
        {
            return Ok(());
        }
        let current = scope(p, after)?;
        if scope(p, before)? != current {
            return Ok(());
        }
        let Some((id, note)) = self.store.notes.iter().find(|(id, n)| {
            !self.store.released.contains(*id)
                && n.scope_id == current
                && n.framework == label
                && n.matches_failure(&first)
        }) else {
            return Ok(());
        };
        // A PR cannot authorize itself. Only history reachable from its base qualifies.
        if base::merge_base(&p.root, &note.commit, &report.base_commit)? != note.commit {
            return Ok(());
        }
        let admitted = base::load(
            &p.root,
            &note.commit,
            Selection {
                browser: p.has_journeys(),
                ..Default::default()
            },
        )?;
        ensure!(
            p.snapshot_id(&admitted)? == note.snapshot_id && scope(p, &admitted)? == note.scope_id,
            "tracking note does not match the admission snapshot"
        );
        let runner = p.runner.as_ref().context("missing runner")?;
        let files = execute::runtime_files(&p.spec, after)?;
        let retries = std::array::from_fn(|_| suite::replay(&p.spec, &files, runner));
        self.matched = Some(id.clone());
        self.excluded = note.confirmed(&first, &retries);
        self.retries = retries.into();
        Ok(())
    }

    pub fn decision(&self, root: &Path, raw: u8) -> Result<(Value, u8)> {
        let current = Store::open(root, &self.store.dir)?;
        ensure!(
            self.store.notes.keys().eq(current.notes.keys())
                && self.store.released == current.released,
            "quarantine state changed during CI"
        );
        let excluded = self.excluded && raw == 1;
        let code = if excluded { 0 } else { raw };
        Ok((
            json!({"version":1,"label":LABEL,"noteId":self.matched,"first":self.first,
            "retries":self.retries,"excluded":excluded,"rawExit":raw,"gateExit":code}),
            code,
        ))
    }
}
