//! Take the credentials of a change out of a text, such as what its tests
//! print, before anybody keeps that text or sends it on.
use crate::{reading, sources};
use alchemi_adapters::{AnalyzerAdapter, Credential, WebSyntax};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::ExitCode,
};

/// A run keeps far less of a command's output, and no change has as much of
/// credentials.
const TEXT: usize = 1024 * 1024;
/// A program cuts a long value short before it prints it. This much of one is
/// enough to know it.
const PIECE: usize = 16;
/// A shorter value counts only as a word of its own.
const LONG: usize = 8;
/// A search for a shorter value would take ordinary text away.
const SHORT: usize = 4;

#[derive(clap::Args)]
pub struct Args {
    /// The checkout whose command wrote the text.
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Look for credentials in the scripts that differ from this commit.
    #[arg(long)]
    base: String,
    /// Leave out this file or directory. Repeat for more.
    #[arg(long, value_name = "PATH")]
    exclude: Vec<String>,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args
        .path
        .canonicalize()
        .with_context(|| format!("cannot open {}", args.path.display()))?;
    for path in &args.exclude {
        ensure!(
            sources::valid_relative_path(path.strip_suffix('/').unwrap_or(path)),
            "--exclude requires a path relative to the repository root"
        );
    }
    let mut text = Vec::new();
    io::stdin().take(TEXT as u64 + 1).read_to_end(&mut text)?;
    ensure!(text.len() <= TEXT, "the text exceeds 1 MiB");

    let mut adapter = WebSyntax::default();
    let left_out = |path: &str| args.exclude.iter().any(|e| Path::new(path).starts_with(e));
    let mut paths: Vec<_> = sources::changed(&root, &args.base)?
        .into_iter()
        .filter(|path| adapter.supports(path) && !left_out(path))
        .collect();
    paths.sort_unstable();
    let mut values = Values::default();
    for path in paths {
        let file = root.join(&path);
        // It was removed, or it is a link to a file with a path of its own.
        if !file.symlink_metadata().is_ok_and(|entry| entry.is_file()) {
            continue;
        }
        let source = sources::read(&file).with_context(|| format!("cannot read {path:?}"))?;
        let found = reading::reading(&path, || adapter.credentials(&path, &source))
            .with_context(|| format!("cannot analyze {path:?}"))?;
        for credential in &found {
            values.add(&path, credential)?;
        }
    }
    io::stdout().write_all(&values.without(&text))?;
    Ok(ExitCode::SUCCESS)
}

/// What to look for, and what to write in its place.
#[derive(Default)]
struct Values {
    /// Each with the first of the places that have it.
    known: BTreeMap<String, usize>,
    size: usize,
    places: Vec<String>,
}

impl Values {
    fn add(&mut self, path: &str, credential: &Credential) -> Result<()> {
        for value in &credential.values {
            // A report in JSON escapes it once more.
            let quoted = serde_json::to_string(value)?;
            for value in [value, &quoted[1..quoted.len() - 1]].map(str::trim) {
                // A key of several lines can be printed line by line.
                let lines = value.lines().map(str::trim);
                let lines = lines.filter(|line| line.len() >= LONG);
                for part in lines.chain((value.len() >= SHORT).then_some(value)) {
                    if !self.known.contains_key(part) {
                        self.size += part.len();
                        self.known.insert(part.into(), self.places.len());
                    }
                }
            }
        }
        ensure!(self.size <= TEXT, "the credentials exceed 1 MiB");
        self.places.push(if sources::valid_relative_path(path) {
            format!("[credential from {path}:{}]", credential.line)
        } else {
            "[credential]".into()
        });
        Ok(())
    }

    fn without(&self, text: &[u8]) -> Vec<u8> {
        let mut pieces: HashMap<&[u8], usize> = HashMap::new();
        for (value, &place) in &self.known {
            for piece in value.as_bytes().windows(value.len().min(PIECE)) {
                if telling(piece) {
                    let first = pieces.entry(piece).or_insert(place);
                    *first = place.min(*first);
                }
            }
        }
        let lengths: BTreeSet<_> = pieces.keys().map(|piece| piece.len()).collect();
        let mut found: Vec<(Range<usize>, usize)> = Vec::new();
        for start in 0..text.len() {
            let here = lengths.iter().rev().find_map(|length| {
                let range = start..start + length;
                let place = *pieces.get(text.get(range.clone())?)?;
                counts(text, &range).then_some((range, place))
            });
            match (here, found.last_mut()) {
                // Its pieces overlap.
                (Some((range, _)), Some((last, _))) if range.start < last.end => {
                    last.end = last.end.max(range.end);
                }
                (Some(new), _) => found.push(new),
                (None, _) => {}
            }
        }
        let mut clean = Vec::with_capacity(text.len());
        let mut at = 0;
        for (range, place) in found {
            // The space around it says nothing, and the text keeps its lines.
            let value = &text[range.clone()];
            let start = range.end - value.trim_ascii_start().len();
            clean.extend_from_slice(&text[at..start]);
            clean.extend_from_slice(self.places[place].as_bytes());
            at = start + value.trim_ascii().len();
        }
        clean.extend_from_slice(&text[at..]);
        clean
    }
}

/// A line of dashes is no credential, and neither is the space before one.
fn telling(piece: &[u8]) -> bool {
    let kinds = (0..piece.len()).filter(|&at| !piece[..at].contains(&piece[at]));
    kinds.count() > piece.len() / 4
}

/// Whether a value stands in this place, or only the same letters.
fn counts(text: &[u8], range: &Range<usize>) -> bool {
    let value = &text[range.clone()];
    let before = range.start.checked_sub(1).map(|at| text[at]);
    let after = text.get(range.end).copied();
    let letters = value.iter().skip(1).all(u8::is_ascii_lowercase);
    if value.len() <= 12 && letters && value[0].is_ascii_alphabetic() {
        // Ordinary text has this word too. A gap would show which one it is.
        let line = |edge| matches!(edge, None | Some(b'\n' | b'\r'));
        let quote = matches!(before, Some(b'"' | b'\'' | b'`'));
        return quote && (after == before || after == Some(b'\\')) || line(before) && line(after);
    }
    let word = |edge: Option<u8>| edge.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_');
    value.len() >= LONG || !word(before) && !word(after)
}
