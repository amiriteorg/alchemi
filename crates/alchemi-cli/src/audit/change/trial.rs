//! Read a single committed mutation baseline without consulting the checkout.
use super::{Files, Project, Selection, base, workspace};
use crate::sources;
use alchemi_core::strengthen::digest;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize)]
pub(in crate::audit) struct Target {
    pub file: String,
    pub line: usize,
}

pub(in crate::audit) fn target(value: &str) -> Result<Target> {
    let (file, line) = value.rsplit_once(':').context("expected FILE:LINE")?;
    let n: usize = line.parse().context("expected a line number")?;
    ensure!(
        super::super::edits::eligible(file) && n > 0 && n.to_string() == line,
        "expected an implementation file and a one-based line number"
    );
    Ok(Target {
        file: file.to_owned(),
        line: n,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::audit) struct Pin {
    pub head_commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_sha256: Option<String>,
    pub contract_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    #[serde(skip)]
    head: String,
    #[serde(skip)]
    diff: Option<String>,
    #[serde(skip)]
    workspace: Option<PathBuf>,
}

pub(in crate::audit) fn external(root: &Path, path: &Path) -> Result<String> {
    ensure!(
        path.is_absolute() && !path.canonicalize()?.starts_with(root),
        "use an absolute operator file outside the checkout"
    );
    Ok(digest(&sources::read(path)?))
}

impl Pin {
    pub fn load(
        project: &mut Project,
        head: String,
        diff: Option<String>,
        workspace: Option<PathBuf>,
        contract_sha256: String,
        target: Option<Target>,
    ) -> Result<(Self, Files, Option<BTreeSet<String>>)> {
        let head_commit = base::resolve(&project.root, &head)?;
        let base_commit = diff
            .as_deref()
            .map(|rev| base::resolve(&project.root, rev))
            .transpose()?;
        let workspace_sha256 = workspace
            .as_deref()
            .map(|path| workspace::configure(project, &head_commit, path))
            .transpose()?;
        let selection = Selection {
            browser: project.has_journeys(),
            ..Selection::default()
        };
        let files = base::load(&project.root, &head_commit, selection)?;
        let scope = if let Some(id) = &base_commit {
            let before = base::load(&project.root, id, selection)?;
            Some(
                files
                    .iter()
                    .filter(|(path, body)| before.get(*path) != Some(*body))
                    .map(|(path, _)| path.clone())
                    .collect::<BTreeSet<_>>(),
            )
        } else {
            None
        };
        if let Some(t) = &target {
            ensure!(
                files
                    .get(&t.file)
                    .is_some_and(|s| s.lines().count() >= t.line)
                    && scope.as_ref().is_none_or(|s| s.contains(&t.file)),
                "target outside the selected commit or changed files"
            );
        }
        let pin = Self {
            head_commit,
            base_commit,
            workspace_sha256,
            contract_sha256,
            target,
            head,
            diff,
            workspace,
        };
        pin.check(project)?;
        Ok((pin, files, scope))
    }

    pub fn check(&self, project: &Project) -> Result<()> {
        let root = &project.root;
        ensure!(
            base::resolve(root, &self.head)? == self.head_commit
                && self
                    .diff
                    .as_deref()
                    .map(|rev| base::resolve(root, rev))
                    .transpose()?
                    == self.base_commit
                && external(
                    root,
                    project.spec_path.as_deref().context("missing contract")?
                )? == self.contract_sha256
                && self
                    .workspace
                    .as_deref()
                    .map(|p| external(root, p))
                    .transpose()?
                    == self.workspace_sha256,
            "committed challenge inputs changed, rerun with stable pins"
        );
        Ok(())
    }
}
