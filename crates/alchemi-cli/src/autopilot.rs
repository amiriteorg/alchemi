//! Local operator controls for the GitHub fix publisher. Never contact a forge.
use alchemi_core::strengthen::digest;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const MARKER: &[u8] = b"alchemi-fix-paused/v1\n";

#[derive(Clone, Copy, clap::ValueEnum)]
enum Action {
    Status,
    Pause,
    Resume,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_enum)]
    action: Action,
    /// Dedicated external directory shared by all fix jobs.
    #[arg(long)]
    state: PathBuf,
    /// Limit this operation to one organization or owner.
    #[arg(long, conflicts_with = "repo")]
    org: Option<String>,
    /// Limit this operation to one OWNER/REPO.
    #[arg(long)]
    repo: Option<String>,
    /// Limit this operation to one PR in --repo.
    #[arg(long,requires="repo",value_parser=clap::value_parser!(u64).range(1..=999_999_999_999_999))]
    pr: Option<u64>,
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    ensure!(
        args.state.is_absolute() && fs::symlink_metadata(&args.state)?.is_dir(),
        "expected an absolute operator directory"
    );
    let dir = args.state.canonicalize()?;
    let mut scopes = vec![("global", dir.join("PAUSED"))];
    let mut attempts = None;
    if let Some(value) = args.repo.as_ref().or(args.org.as_ref()) {
        let slug = value.to_ascii_lowercase();
        let owner = if args.repo.is_some() {
            let Some((owner, name)) = slug.split_once('/') else {
                anyhow::bail!("expected OWNER/REPO")
            };
            ensure!(
                !name.trim_matches('.').is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
                "invalid repository name"
            );
            owner
        } else {
            &slug
        };
        ensure!(
            !owner.is_empty()
                && owner
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "invalid owner"
        );
        scopes.push((
            "organization",
            dir.join(format!("org-{}.paused", digest(owner))),
        ));
        if args.repo.is_some() {
            let repo = digest(&slug);
            scopes.push(("repository", dir.join(format!("{repo}.paused"))));
            if let Some(pr) = args.pr {
                let key = format!("{repo}-{pr}");
                scopes.push(("pull-request", dir.join(format!("{key}.paused"))));
                let mut count = 0;
                for i in 1..=3 {
                    count += u8::from(present(&dir.join(format!("{key}-{i}.json")))?);
                }
                attempts = Some(count);
            }
        }
    }
    let (scope, path) = scopes.last().unwrap();
    match args.action {
        Action::Pause if !present(path)? => {
            let mut file = tempfile::NamedTempFile::new_in(&dir)?;
            file.write_all(MARKER)?;
            file.as_file().sync_all()?;
            file.persist_noclobber(path)?;
        }
        Action::Resume if present(path)? => {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                meta.is_file() && meta.len() == MARKER.len() as u64 && fs::read(path)? == MARKER,
                "refusing to remove an unrecognized pause marker"
            );
            fs::remove_file(path)?;
        }
        _ => {}
    }
    let mut paused_by = vec![];
    for (name, file) in &scopes {
        if present(file)? {
            paused_by.push(name);
        }
    }
    let result = json!({"version":1,"scope":scope,"paused":!paused_by.is_empty(),
        "pausedBy":paused_by,"reservedAttempts":attempts});
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(ExitCode::SUCCESS)
}
