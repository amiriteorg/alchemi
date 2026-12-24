//! Replay recorded team runs with the gate's own code. This needs no
//! repository and runs none of their code.
use super::{
    super::{Baseline, Files, Rules, StaticOptions, Tree, base, review_selection},
    trail::{Base, Commit, Node, Trail},
};
use crate::arena::Hit;
use alchemi_core::{audit::Budgets, plan::Plan};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, rc::Rc};

type Texts = &'static [(&'static str, &'static str)];

struct Recording {
    name: &'static str,
    /// The plan and what the gate has to find.
    run: &'static str,
    /// The files that each step changed: the base, the scaffold, every part and
    /// the step that joined them.
    steps: Texts,
    /// Files of a step with a defect in them.
    seeds: Texts,
}

macro_rules! recording {
    ($name:literal, [$($step:literal),*], [$($seed:literal),*]) => {
        Recording {
            name: $name,
            run: recording!($name, "run.json"),
            steps: &[$(($step, recording!($name, "steps/", $step, ".txt"))),*],
            seeds: &[$(($seed, recording!($name, "seeds/", $seed, ".txt"))),*],
        }
    };
    ($name:literal, $($path:literal),*) => {
        include_str!(concat!("../../../../../../fixtures/arena/parts/", $name, "/", $($path),*))
    };
}

const RECORDINGS: [Recording; 2] = [
    recording!(
        "billing-kit",
        ["base", "scaffold", "calendar", "pricing", "render", "whole"],
        ["pricing", "render", "whole"]
    ),
    recording!(
        "jobwatch",
        [
            "base", "scaffold", "schedule", "history", "runner", "report", "whole"
        ],
        ["history", "runner"]
    ),
];

/// Every text of the corpus with its name.
pub(crate) fn texts() -> impl Iterator<Item = [&'static str; 2]> {
    RECORDINGS.iter().flat_map(|recording| {
        let steps = recording.steps.iter().chain(recording.seeds);
        let steps = steps.map(|&(step, text)| [step, text]);
        [[recording.name, recording.run]].into_iter().chain(steps)
    })
}

/// One recorded run of a team.
pub(crate) struct Run {
    name: &'static str,
    plan: Plan,
    pub expected: Vec<Hit>,
    base: Files,
    steps: Vec<(&'static str, Files)>,
    seeds: BTreeMap<&'static str, Files>,
}

#[derive(Deserialize)]
struct Agreed {
    plan: Plan,
    expected: Vec<Hit>,
}

/// A text archive has each file below a line with its path.
fn unpack(text: &str) -> Result<Files> {
    let mut files = Files::new();
    let mut open = None;
    for line in text.split_inclusive('\n') {
        let path = line.strip_prefix("-- ");
        if let Some(path) = path.and_then(|path| path.strip_suffix(" --\n")) {
            let twice = files.insert(path.to_owned(), String::new());
            ensure!(twice.is_none(), "an archive has {path} twice");
            open = Some(path);
            continue;
        }
        let file = open.and_then(|path| files.get_mut(path));
        file.context("expected a path first")?.push_str(line);
    }
    Ok(files)
}

fn over(files: &Files, more: &Files) -> Files {
    let mut files = files.clone();
    files.extend(more.clone());
    files
}

pub(crate) fn load() -> Result<Vec<Run>> {
    let all = |texts: Texts| {
        let steps = texts.iter();
        steps.map(|&(step, text)| Ok((step, unpack(text)?)))
    };
    let runs = RECORDINGS.iter().map(|recording| {
        let Agreed { plan, expected } = serde_json::from_str(recording.run)?;
        let mut steps = all(recording.steps).collect::<Result<Vec<_>>>()?;
        let (_, base) = steps.remove(0);
        Ok(Run {
            name: recording.name,
            plan,
            expected,
            base,
            steps,
            seeds: all(recording.seeds).collect::<Result<_>>()?,
        })
    });
    runs.collect()
}

impl Run {
    /// The code that the team delivered.
    pub fn delivered(&self) -> impl Iterator<Item = (String, String)> {
        let mut files = self.base.clone();
        for (_, more) in &self.steps {
            files.extend(more.clone());
        }
        files.retain(|path, _| !path.ends_with(".json"));
        let named = |(path, text)| (format!("{}/{path}", self.name), text);
        files.into_iter().map(named)
    }

    /// Ask the gate about each part and about the whole, as the workflow does.
    /// Then put the seeds in place and ask again about each step that they change.
    pub fn replay(&self) -> Result<Vec<Hit>> {
        let mut policy = base::Policy {
            rules: alchemi_compiler::Scanner::new(&[])?,
            config: Default::default(),
        };
        let build = review_selection(None, &policy.rules).build;
        let mut rules = Rules {
            policy: &mut policy,
            budgets: &Budgets::default(),
            scope: &base::Scope::default(),
            build,
        };
        let snapshot = base::Snapshot::from(self.base.clone());
        let base = Base {
            id: "base".into(),
            baseline: Baseline::new(&snapshot, &mut rules)?,
            snapshot,
        };
        let mut read = |step: &str, files: Files| {
            let edits = files.into_iter().map(|(path, text)| (path, Some(text)));
            let next = Tree::edited(&base.snapshot.files, edits.collect());
            let options = StaticOptions {
                plan: Some(&self.plan),
                ..Default::default()
            };
            let next = (next, Default::default());
            let (commit, _) = Commit::new(step, &base, next, &mut rules, options)?;
            if let Some(issue) = commit.issues.iter().find(|i| i.rule == "syntax.parse") {
                bail!("cannot read {} of {step}", issue.file);
            }
            Ok(Rc::new(commit))
        };
        let last = self.steps.len() - 1;
        let (mut commits, mut hits) = (BTreeMap::new(), vec![]);
        for seeded in [false, true] {
            let (mut all, mut seeds) = (Files::new(), Files::new());
            for (n, (step, files)) in self.steps.iter().enumerate() {
                let seed = self.seeds.get(step).filter(|_| seeded);
                let files = over(files, seed.unwrap_or(&Files::new()));
                all.extend(files.clone());
                seeds.extend(seed.cloned().unwrap_or_default());
                if seeded && seed.is_none() && n != last {
                    continue;
                }
                // A part builds on the scaffold. The last step builds on all of
                // them, and nobody repaired a seed there.
                let (owner, files) = if n == last {
                    ("integration", over(&all, &seeds))
                } else {
                    (*step, over(&self.steps[0].1, &files))
                };
                commits.insert(n, (owner, read(step, files)?));
                let nodes = match n {
                    0 => continue,
                    _ if n == last => commits.values().cloned().collect(),
                    _ => vec![commits[&0].clone(), commits[&n].clone()],
                };
                let place = [self.name, if seeded { "seeded" } else { "recorded" }, step];
                let since = (n != last).then_some(0);
                hits.extend(self.ask(&base, place.join("/"), nodes, since));
            }
        }
        Ok(hits)
    }

    /// What the plan's rules ask somebody to repair at the last commit.
    fn ask<'a>(
        &self,
        base: &'a Base,
        place: String,
        nodes: Vec<(&str, Rc<Commit<'a>>)>,
        since: Option<usize>,
    ) -> Vec<Hit> {
        let steps = || self.steps.iter().map(|(step, _)| (*step).to_owned());
        let parts = 1..self.steps.len() - 1;
        let history = steps().enumerate().map(|(n, step)| {
            let below = match n {
                0 => 0..0,
                _ if parts.contains(&n) => 0..1,
                _ => parts.clone(),
            };
            (step, steps().skip(below.start).take(below.len()).collect())
        });
        let listed = nodes
            .iter()
            .rev()
            .skip(1)
            .map(|(owner, _)| *owner)
            .collect();
        let nodes = nodes.iter().map(|(owner, commit)| Node {
            owner: (*owner).into(),
            commit: commit.clone(),
        });
        let mut trail = Trail::new(&history.collect::<Vec<_>>(), nodes.collect(), since);
        trail.assign(&self.plan, &listed, &base.tree());
        let (told, head) = (trail.told(), trail.head());
        let tasks = trail
            .found
            .iter()
            .filter(|(issue, _)| !told.contains_key(issue));
        let tasks = tasks.map(|&(issue, source)| {
            let found = &head.issues[issue];
            Hit {
                file: format!("{place}/{}/{}", trail.owner(source), found.file),
                rule: found.rule.clone(),
                line: found.line,
            }
        });
        tasks.filter(|hit| hit.rule.starts_with("parts.")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_has_each_file_once_below_its_path() {
        let text = "-- src/a.py --\nx = 1\n\n-- b.py --\n-- c.py --\n-- no path\n";
        let files = unpack(text).unwrap();
        let files: Vec<_> = files
            .iter()
            .map(|(path, text)| (&**path, &**text))
            .collect();
        assert_eq!(
            files,
            [
                ("b.py", ""),
                ("c.py", "-- no path\n"),
                ("src/a.py", "x = 1\n\n")
            ]
        );
        for broken in ["x = 1\n-- a.py --\n", "-- a.py --\n-- a.py --\n"] {
            assert!(unpack(broken).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_step_that_nobody_can_read_ends_the_replay() {
        let mut run = load().unwrap().remove(0);
        let (step, files) = &mut run.steps[1];
        assert_eq!(*step, "calendar");
        files.insert("src/period.ts".into(), "const = 1;\n".into());
        let error = run.replay().unwrap_err().to_string();
        assert_eq!(error, "cannot read src/period.ts of calendar");
    }
}
