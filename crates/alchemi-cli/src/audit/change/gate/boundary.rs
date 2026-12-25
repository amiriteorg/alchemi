//! Read the private imports of a decision again, so that a local rule can keep
//! each file private when the plan is long gone.
use super::{
    super::parts::About, Base, Reader, agreed, base, earlier, load, parts, read, review_selection,
};
use alchemi_core::{fingerprint, gate::Private};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Findings that somebody confirmed.
#[derive(clap::Args)]
pub struct Accepted {
    /// JSON decision of the gate with the findings. Use - for standard input.
    #[arg(long, value_name = "FILE")]
    decision: PathBuf,
    /// The plan that the gate used.
    #[arg(long, value_name = "PLAN")]
    plan: String,
    /// Accept a finding of the decision by ID. Repeat for distinct sites.
    #[arg(long, required = true, value_name = "ID")]
    accept: Vec<String>,
    #[command(flatten)]
    scope: base::Scope,
}

/// An import of a file that belongs to another part.
pub struct Crossing {
    pub id: String,
    pub file: String,
    pub line: usize,
    /// The text of the file with the import.
    pub source: String,
    /// What the import may not use.
    pub private: Private,
    /// The files and folders of the part that owns the target.
    pub within: Vec<String>,
}

impl Accepted {
    /// The findings as their commit shows them, and a digest of what they were
    /// read from. The decision only names them.
    pub fn crossings(&self, root: &Path) -> Result<(String, Vec<Crossing>)> {
        let plan = agreed(root, &self.plan)?;
        let prior = earlier(&read(&self.decision, "the decision", 32 * 1024)?)?;
        let digest = fingerprint(["plan/v1", &plan]);
        ensure!(
            prior.plan.as_ref() == Some(&digest),
            "the decision is about another plan"
        );
        let base = base::resolve(root, &prior.base_commit)?;
        let head = base::resolve(root, &prior.head_commit)?;
        let mut policy = base::policy(root, &base)?;
        let selection = review_selection(None, &policy.rules);
        let (_, excluded) = self.scope.excluded(root, &base, Some(&head), selection)?;
        let base: Base = load(root, &base, &mut policy, selection, &self.scope)?;
        let mut reader = Reader {
            root,
            base: &base,
            policy,
            selection,
            scope: &self.scope,
            excluded,
            plan: Some(parts::parse(&plan)?),
            commits: BTreeMap::new(),
            head: &head,
            graph: None,
            away: Default::default(),
            beside: BTreeMap::new(),
        };
        let mut found = vec![];
        for id in &self.accept {
            let mut tasks = prior.tasks.iter().chain(&prior.accepted);
            let task = tasks.find(|task| task.id == *id);
            let task = task.with_context(|| format!("the decision has no finding {id}"))?;
            ensure!(
                task.rule == parts::PRIVATE,
                "a boundary needs a finding of {}, not of {}",
                parts::PRIVATE,
                task.rule
            );
            // A refused repair has no import left, and an import of a whole
            // file does not show which of its names it uses.
            let place = format!("{}:{}", task.file, task.line);
            let private = task.private.clone().with_context(|| {
                format!("the decision does not say which names are private at {place}")
            })?;
            let commit = reader.commit(&head)?;
            let takes = |about: &About| match about {
                About::Import(file, names) => {
                    let known = |name| names.as_ref().is_some_and(|names| names.contains(name));
                    *file == private.file && private.names.iter().all(known)
                }
                _ => false,
            };
            let mut issues = commit.at(&task.rule, &task.file, task.line);
            let duty = issues.find_map(|issue| {
                let duty = commit.duties.get(&issue)?;
                takes(&duty.about).then_some(duty)
            });
            let duty = duty.with_context(|| {
                format!("the decision does not match its commit: no private import at {place}")
            })?;
            let source = commit.files.get(&task.file).context("missing source")?;
            found.push(Crossing {
                id: id.clone(),
                file: task.file.clone(),
                line: task.line,
                source: source.clone(),
                private,
                within: duty.plan.parts[0].scope.clone(),
            });
        }
        let from = ["decision/v1", &base.id, &head, &digest];
        Ok((fingerprint(from), found))
    }
}
