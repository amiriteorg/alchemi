//! Decide on one commit. Everything is read from Git again on every run. An
//! earlier decision only names the findings to follow, never their outcome.
#[cfg(unix)]
pub mod serve;
mod tamper;
mod trail;

use super::{
    Baseline, Rules, base, identity,
    parts::{self, About, Duty},
    review_selection,
};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{
    audit::{Budgets, Issue, Status},
    fingerprint,
    gate::{
        After, Before, Closed, Coverage, Decision, Earlier, Known, Place, Prior, Stale, State,
        Task, VERSION, Verdict,
    },
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    str::FromStr,
    sync::Arc,
};
use tamper::Changes;
use trail::{Base, Commit, MAX_NODES, Node, Paths, Reader, Source, Trail};

const SCANNER: &str = env!("ALCHEMI_SCANNER");

#[derive(Clone, Copy, clap::ValueEnum, Serialize, Deserialize)]
enum Output {
    Text,
    Json,
}

#[derive(clap::Args, Serialize, Deserialize)]
pub struct Args {
    /// Repository root.
    #[arg(default_value = ".")]
    #[serde(skip)]
    path: PathBuf,
    /// Commit this work started from. Its rules apply and its findings never count.
    #[arg(long)]
    base: String,
    /// Commit to decide on. Edits in the working tree are not read.
    #[arg(long, default_value = "HEAD")]
    head: String,
    /// Who answers for every finding that no listed commit introduced.
    #[arg(long, default_value = "change", value_parser = owner)]
    owner: String,
    /// A commit in this range and who delivered it. Repeat for each part.
    #[arg(long, value_name = "OWNER=COMMIT")]
    origin: Vec<Origin>,
    /// Like --origin, for a step that already passed. Its findings do not decide again.
    #[arg(long, value_name = "OWNER=COMMIT")]
    since: Option<Origin>,
    /// What the parts agreed on, as JSON or a JSON file outside the project. Adds the rules about parts.
    #[arg(long, value_name = "PLAN")]
    plan: Option<String>,
    /// Follow the findings of this earlier JSON decision. Use - for standard input.
    #[arg(long, value_name = "FILE")]
    #[serde(skip)]
    prior: Option<PathBuf>,
    /// Let one finding through by ID. For a person, never for the author of the change.
    #[arg(long, value_name = "ID")]
    accept: Vec<String>,
    /// Report this rule without failing. Repeat for more.
    #[arg(long, value_name = "RULE")]
    advisory: Vec<String>,
    /// Refuse a repair that changes this file or directory. Repeat for more.
    #[arg(long, value_name = "PATH")]
    protect: Vec<String>,
    /// Decide on this one finding only. It names the line at the --from commit.
    #[arg(long, value_name = "RULE:FILE:LINE", requires = "from",
        conflicts_with_all = ["prior", "since", "origin", "advisory"])]
    recheck: Option<Spot>,
    /// The commit whose line a --recheck names.
    #[arg(long, value_name = "COMMIT", requires = "recheck")]
    from: Option<String>,
    #[command(flatten)]
    scope: base::Scope,
    /// Take the base from the server on this Unix socket. Without it, read the base here.
    #[arg(long, value_name = "SOCKET")]
    #[serde(skip)]
    server: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "text")]
    format: Output,
}

pub(super) fn owner(name: &str) -> Result<String> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._/-".contains(&b);
    ensure!(
        name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.len() <= 100
            && name.bytes().all(plain),
        "expected an owner of up to 100 letters, digits, dots, slashes, dashes or underscores"
    );
    Ok(name.into())
}

#[derive(Clone, Serialize, Deserialize)]
struct Origin {
    owner: String,
    revision: String,
}

impl FromStr for Origin {
    type Err = anyhow::Error;
    fn from_str(text: &str) -> Result<Self> {
        let (name, revision) = text.split_once('=').context("expected OWNER=COMMIT")?;
        Ok(Self {
            owner: owner(name)?,
            revision: revision.into(),
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Spot {
    rule: String,
    file: String,
    line: usize,
}

impl FromStr for Spot {
    type Err = anyhow::Error;
    fn from_str(text: &str) -> Result<Self> {
        let parts = text
            .split_once(':')
            .and_then(|(rule, rest)| Some((rule, rest.rsplit_once(':')?)));
        let (rule, (file, line)) = parts.context("expected RULE:FILE:LINE")?;
        Ok(Self {
            rule: rule.into(),
            file: file.into(),
            line: line.parse().context("expected a line number")?,
        })
    }
}

/// A finding that an earlier decision or the operator asks about.
struct Followed {
    id: String,
    site: String,
    rule: String,
    digest: String,
    owner: String,
    /// The commit that showed it. A repair is measured from here.
    seen: Place,
    /// Its position in that commit.
    issue: usize,
    /// Where the last decision saw it.
    last: Option<Place>,
    /// Its positions at the head, compared with the last decision and with `seen`.
    ends: [Option<usize>; 2],
    /// Its position at the head, if it is still there.
    now: Option<usize>,
}

impl Followed {
    /// The failing side of the evidence. Somebody may have added equal code
    /// after `seen`, and only the last decision can tell the two apart.
    fn before(&self) -> &Place {
        match &self.last {
            Some(last) if self.ends[1].is_some() => last,
            _ => &self.seen,
        }
    }
}

/// A finding at the head continues at most one earlier one, which is gone only
/// if neither comparison finds it. The last decision comes first, because small
/// steps are easier to recognize than one long one.
fn settle(list: &mut [Followed], found: &[(usize, Source)]) {
    let mut free: BTreeSet<_> = found.iter().map(|(j, _)| *j).collect();
    for step in 0..2 {
        for item in list.iter_mut().filter(|item| item.now.is_none()) {
            item.now = item.ends[step].filter(|j| free.remove(j));
        }
    }
}

/// Equal code from one owner makes equal sites, so an ID also has a number.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    /// The first ID that no other finding of this decision has.
    fn next(&mut self, owner: &str, site: &str) -> String {
        let mut number = 1;
        loop {
            let id = fingerprint(["finding/v1", owner, site, &number.to_string()]);
            if self.0.insert(id.clone()) {
                return id;
            }
            number += 1;
        }
    }
}

/// The settings of this run that every reproduction needs again.
struct Gate<'a> {
    args: &'a Args,
    /// The earlier decision as text.
    prior: Option<&'a str>,
    reader: Reader<'a>,
    policy: String,
    /// Digest of the plan.
    plan: Option<String>,
    /// Commits between the base and the head.
    range: BTreeSet<String>,
}

/// What one run prints and its exit code.
#[derive(Serialize, Deserialize)]
struct Answer {
    code: u8,
    out: String,
}

pub fn run(mut args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize().context("cannot open project")?;
    if let Some(plan) = &mut args.plan {
        *plan = agreed(&root, plan)?;
    }
    let prior = args
        .prior
        .as_deref()
        .map(|path| read(path, "the earlier decision", 32 * 1024))
        .transpose()?;
    let prior = prior.as_deref();
    let asked = args
        .server
        .as_deref()
        .map(|socket| ask(socket, &root, &args, prior));
    let (answer, problem) = match asked {
        Some(Ok(answer)) => (answer, None),
        Some(Err(problem)) => (answer(&root, &args, prior, None)?, Some(problem)),
        None => (answer(&root, &args, prior, None)?, None),
    };
    let mut out = io::stdout().lock();
    out.write_all(answer.out.as_bytes())?;
    out.flush()?;
    if let Some(problem) = problem {
        eprintln!("alchemi: this run did not use the server: {problem:#}");
    }
    Ok(ExitCode::from(answer.code))
}

#[cfg(unix)]
use serve::{Shared, ask};

#[cfg(not(unix))]
enum Shared {}

#[cfg(not(unix))]
fn ask(_: &Path, _: &Path, _: &Args, _: Option<&str>) -> Result<Answer> {
    bail!("this system has no Unix sockets")
}

/// Decide on one commit. The base comes from the server if one runs this.
fn answer(
    root: &Path,
    args: &Args,
    prior: Option<&str>,
    shared: Option<&Shared>,
) -> Result<Answer> {
    let base = base::resolve(root, &args.base).context("--base")?;
    let head = base::resolve(root, &args.head).context("--head")?;
    for id in &args.accept {
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "--accept expects the ID of a finding"
        );
    }
    let plan = args.plan.as_deref().map(parts::parse).transpose()?;
    let history = base::descent(root, &base, &head)?;
    ensure!(
        base == head || history.last().is_some_and(|(id, _)| *id == head),
        "the head does not descend from the base"
    );
    let mut policy = base::policy(root, &base)?;
    let digest = fingerprint([
        "policy/v1",
        policy.rules.policy.as_deref().unwrap_or_default(),
        &policy.config.jest_identity().unwrap_or_default(),
    ]);
    let selection = review_selection(None, &policy.rules);
    let (skipped, excluded) = args.scope.excluded(root, &base, Some(&head), selection)?;
    let mut load = || {
        let snapshot = base::Snapshot::load(root, &base, selection, &args.scope)?;
        let mut rules = Rules {
            policy: &mut policy,
            budgets: &Budgets::default(),
            scope: &args.scope,
            build: selection.build,
        };
        Ok(Base {
            baseline: Baseline::new(&snapshot, &mut rules)?,
            id: base.clone(),
            snapshot,
        })
    };
    let origin = match shared {
        Some(shared) => shared.base(root, &base, args.scope.flags(), load)?,
        None => Arc::new(load()?),
    };
    let _turn = shared.map(Shared::turn);
    let mut gate = Gate {
        reader: Reader {
            root,
            base: &origin,
            policy,
            selection,
            scope: &args.scope,
            excluded,
            plan,
            commits: BTreeMap::new(),
            head: &head,
            graph: None,
        },
        policy: digest,
        plan: args
            .plan
            .as_ref()
            .map(|plan| fingerprint(["plan/v1", plan])),
        range: history.iter().map(|(id, _)| id.clone()).collect(),
        args,
        prior,
    };
    let mut trail = gate.trail(&history)?;
    gate.assign(&mut trail);
    gate.protected(&trail)?;
    let mut decision = gate.decide(&trail)?;
    decision.excluded = skipped;
    ensure!(
        base::resolve(root, &args.base)? == base && base::resolve(root, &args.head)? == head,
        "review inputs changed, run the gate again"
    );
    let code = decision.decide();
    let mut out = Vec::new();
    match args.format {
        Output::Json => {
            serde_json::to_writer_pretty(&mut out, &decision)?;
            writeln!(out)?;
        }
        Output::Text => text(&mut out, &decision)?,
    }
    let out = String::from_utf8(out)?;
    Ok(Answer { code, out })
}

impl<'a> Gate<'a> {
    fn trail(&mut self, history: &[(String, Vec<String>)]) -> Result<Trail<'a>> {
        let mut nodes = vec![];
        for origin in self.args.origin.iter().chain(&self.args.since) {
            let id = base::resolve(self.reader.root, &origin.revision)
                .with_context(|| format!("commit of {:?}", origin.owner))?;
            // A part that delivered nothing introduced nothing.
            if id == self.reader.base.id {
                continue;
            }
            ensure!(
                self.range.contains(&id),
                "the commit of {:?} is not between the base and the head",
                origin.owner
            );
            nodes.push(Node {
                owner: origin.owner.clone(),
                commit: self.reader.commit(&id)?,
            });
        }
        nodes.push(Node {
            owner: self.args.owner.clone(),
            commit: self.reader.commit(self.reader.head)?,
        });
        ensure!(nodes.len() <= MAX_NODES, "too many listed commits");
        Ok(Trail::new(history, nodes))
    }

    /// Settle who answers for what the plan's own rules found, and leave out
    /// what is no defect. A recheck asks its owner about one finding only.
    fn assign(&self, trail: &mut Trail) {
        let Some(plan) = &self.reader.plan else {
            return;
        };
        if self.args.recheck.is_some() {
            return;
        }
        let args = self.args;
        let listed = |part: &str| {
            let steps = args.origin.iter().chain(&args.since);
            args.owner == part || steps.into_iter().any(|step| step.owner == part)
        };
        let joined = plan.part(&args.owner).is_none() && plan.parts.iter().all(|p| listed(&p.id));
        let base = self.reader.base.tree();
        let head = trail.head().clone();
        for (j, source) in std::mem::take(&mut trail.found) {
            let Some(duty) = head.duties.get(&j) else {
                trail.found.push((j, source));
                continue;
            };
            let author = trail.author(source).to_owned();
            let part = plan.part(&author).is_some();
            let due = duty.part.as_deref().map_or(joined, listed);
            // A part answers for its own code, and so does whoever joins them.
            let own = part || trail.last(source) && due;
            let owner = match &duty.about {
                // A common step before the parts can share a new file, and
                // the one after them has to join them.
                About::Import(file) => {
                    let common = |node: &Node| {
                        plan.part(&node.owner).is_none()
                            && node.commit.files.contains_key(file)
                            && !base.contains_key(file)
                    };
                    let steps = &trail.nodes[..trail.nodes.len() - 1];
                    let others = duty.part.as_ref() != Some(&author);
                    (part && others && !steps.iter().any(common)).then_some(author)
                }
                About::Failure if own => None,
                _ if own => Some(author),
                _ if due => Some(duty.part.as_ref().unwrap_or(&args.owner).clone()),
                _ => {
                    let left = duty.part.clone().unwrap_or(author);
                    *trail.waiting.entry(left).or_default() += 1;
                    trail.left.insert(j);
                    None
                }
            };
            if let Some(owner) = owner {
                trail.answers.insert(source, owner);
                trail.found.push((j, source));
            }
        }
    }

    /// A protected path that never existed is a typo, not a protection.
    fn protected(&self, trail: &Trail) -> Result<()> {
        if self.args.protect.is_empty() {
            return Ok(());
        }
        let mut paths = String::new();
        let ids: BTreeSet<_> = trail.nodes.iter().map(|n| n.commit.id.as_str()).collect();
        for id in ids.into_iter().chain([self.reader.base.id.as_str()]) {
            let args = ["ls-tree", "-rz", "--name-only", id];
            paths.push_str(&base::listing(self.reader.root, &args)?);
        }
        for prefix in &self.args.protect {
            ensure!(
                paths.split('\0').any(|path| base::covers(prefix, path)),
                "--protect {prefix:?} matches no file"
            );
        }
        Ok(())
    }

    fn digest(&self, rule: &str) -> String {
        fingerprint(["rule/v1", rule, SCANNER, &self.policy])
    }

    /// The findings to follow, and those that this run can't follow.
    fn followed(&mut self, trail: &Trail) -> Result<(Vec<Followed>, Vec<Stale>)> {
        let head = trail.head().clone();
        let mut paths = Paths::new(&head);
        if let Some(spot) = &self.args.recheck {
            let from = self.args.from.as_deref().context("missing --from")?;
            let id = base::resolve(self.reader.root, from).context("--from")?;
            let mut list = self.spot(spot, &id, &mut paths)?;
            settle(&mut list, &trail.found);
            return Ok((list, vec![]));
        }
        let Some(prior) = self.prior else {
            return Ok(Default::default());
        };
        let prior = earlier(prior)?;
        ensure!(
            prior.base_commit == self.reader.base.id,
            "the earlier decision has another base"
        );
        // A decision about the whole can also hold findings of other parts.
        let owners: BTreeSet<_> = trail.nodes.iter().map(|n| n.owner.as_str()).collect();
        let mut taken = [BTreeSet::new(), BTreeSet::new()];
        let (mut list, mut stale) = (vec![], vec![]);
        let replanned = prior.plan != self.plan;
        for item in prior.tasks.into_iter().chain(prior.accepted) {
            if !owners.contains(item.owner.as_str()) {
                continue;
            }
            let head = &prior.head_commit;
            match self.earlier(&item, head, replanned, &mut paths, &mut taken)? {
                Ok(followed) => list.push(followed),
                Err(why) => stale.push(Stale {
                    id: item.id,
                    rule: item.rule,
                    rule_digest: item.rule_digest,
                    owner: item.owner,
                    why,
                }),
            }
        }
        settle(&mut list, &trail.found);
        // One that is still there, but no longer up to its owner, is not repaired.
        let why = |item: &Followed| {
            let left = item.ends.iter().flatten().any(|j| trail.left.contains(j));
            match item.now {
                None if left && replanned => Some("the plan changed"),
                None if left => Some("it waits for a part that this run does not list"),
                None if item.seen.commit == trail.head().id => Some("it is not new in this run"),
                _ => None,
            }
        };
        let mut kept = vec![];
        for item in list {
            match why(&item) {
                None => kept.push(item),
                Some(why) => stale.push(Stale {
                    id: item.id,
                    rule: item.rule,
                    rule_digest: item.digest,
                    owner: item.owner,
                    why,
                }),
            }
        }
        Ok((kept, stale))
    }

    fn spot(&mut self, spot: &Spot, from: &str, paths: &mut Paths) -> Result<Vec<Followed>> {
        let commit = self.reader.commit(from)?;
        let line = |i: usize| commit.issues[i].line;
        let mut peers: Vec<_> = commit
            .fresh
            .iter()
            .copied()
            .filter(|&i| commit.issues[i].rule == spot.rule && commit.issues[i].file == spot.file)
            .collect();
        peers.sort_by_key(|&i| line(i));
        ensure!(
            peers.iter().any(|&i| line(i) == spot.line),
            "no new {} finding at {}:{} in {from}",
            spot.rule,
            spot.file,
            spot.line
        );
        let wanted = peers.iter().copied().collect();
        let before = self.reader.base.tree();
        let sites = identity::sites(&commit.issues, &wanted, &before, &commit.files);
        let mut names = Names::default();
        Ok(peers
            .into_iter()
            .map(|i| (i, names.next(&self.args.owner, &sites[&i])))
            .filter(|(i, _)| line(*i) == spot.line)
            .map(|(issue, id)| Followed {
                id,
                site: sites[&issue].clone(),
                rule: spot.rule.clone(),
                digest: self.digest(&spot.rule),
                owner: self.args.owner.clone(),
                seen: commit.place(issue),
                issue,
                last: None,
                ends: [None, paths.end(&commit, issue)],
                now: None,
            })
            .collect())
    }

    /// Find an earlier task again, or say why this run can't follow it.
    fn earlier(
        &mut self,
        item: &Earlier,
        head: &str,
        replanned: bool,
        paths: &mut Paths,
        taken: &mut [BTreeSet<(String, usize)>; 2],
    ) -> Result<Result<Followed, &'static str>> {
        // Another branch can bring its owner's findings back. Measure the
        // repair from the commit that this branch contains.
        let seen = match &item.origin {
            Some(origin) if !self.range.contains(&item.seen.commit) => origin,
            _ => &item.seen,
        };
        let last = Place {
            commit: head.into(),
            file: item.file.clone(),
            line: item.line,
        };
        // A refused repair left nothing behind at the last decision.
        let places = [(item.state == State::Open).then_some(&last), Some(seen)];
        let digest = self.digest(&item.rule);
        let mut ends = [None, None];
        let mut issue = 0;
        for (n, place) in places.into_iter().enumerate() {
            let Some(place) = place else { continue };
            let id = base::resolve(self.reader.root, &place.commit)?;
            let commit = self.reader.commit(&id)?;
            let found = commit
                .at(&item.rule, &place.file, place.line)
                .find(|&i| taken[n].insert((id.clone(), i)));
            let Some(i) = found else {
                if digest != item.rule_digest {
                    return Ok(Err("its rule changed"));
                }
                if self.args.scope.excludes(&place.file) {
                    return Ok(Err("its file is excluded"));
                }
                if replanned && parts::planned(&item.rule) {
                    return Ok(Err("the plan changed"));
                }
                bail!(
                    "the earlier decision does not match its commit: no {} finding at {}:{}",
                    item.rule,
                    place.file,
                    place.line
                );
            };
            ends[n] = paths.end(&commit, i);
            issue = i;
        }
        Ok(Ok(Followed {
            id: item.id.clone(),
            site: item.site.clone(),
            rule: item.rule.clone(),
            digest,
            owner: item.owner.clone(),
            seen: seen.clone(),
            issue,
            last: (item.state == State::Open).then_some(last),
            ends,
            now: None,
        }))
    }

    fn check(
        &self,
        owner: &str,
        rule: &str,
        place: &Place,
        duty: Option<&Duty>,
    ) -> Result<Vec<String>> {
        let spot = format!("{rule}:{}:{}", place.file, place.line);
        let mut command: Vec<String> = [
            "alchemi",
            "gate",
            ".",
            "--base",
            &self.reader.base.id,
            "--head",
            "HEAD",
            "--owner",
            owner,
            "--recheck",
            &spot,
            "--from",
            &place.commit,
        ]
        .map(str::to_owned)
        .into();
        for path in &self.args.protect {
            command.extend(["--protect".into(), path.clone()]);
        }
        command.extend(self.args.scope.flags());
        // What the plan leaves to an ordinary rule depends on all of it.
        let whole = self.reader.plan.as_ref().filter(|_| parts::planned(rule));
        if let Some(plan) = duty.map(|duty| &duty.plan).or(whole) {
            command.extend(["--plan".into(), serde_json::to_string(plan)?]);
        }
        Ok(command)
    }

    fn decide(&mut self, trail: &Trail) -> Result<Decision> {
        let head = trail.head().clone();
        let (followed, stale) = self.followed(trail)?;
        let sites = trail.sites(&self.reader.base.tree());
        let known = self.known(trail)?;
        let edits = base::differing(self.reader.root, &self.reader.base.id, &head.id)?;
        let mut decision = Decision {
            version: VERSION,
            decision: Verdict::Broken,
            reason: String::new(),
            base_commit: self.reader.base.id.clone(),
            head_commit: head.id.clone(),
            scanner: SCANNER.into(),
            policy: self.policy.clone(),
            plan: self.plan.clone(),
            owner: self.args.owner.clone(),
            behavior: Status::Unverified,
            owners: self
                .args
                .origin
                .iter()
                .chain(&self.args.since)
                .map(|origin| &origin.owner)
                .chain([&self.args.owner])
                .map(|owner| (owner.clone(), 0))
                .collect(),
            waiting: trail.waiting.clone(),
            tasks: vec![],
            closed: vec![],
            changed: vec![],
            accepted: vec![],
            advisories: vec![],
            stale,
            weakened: vec![],
            existing: head.existing + trail.inherited,
            coverage: self.coverage(&head, edits.iter().map(|(path, _)| path.as_str())),
            unchecked: vec![],
            excluded: vec![],
        };
        decision.unchecked = edits
            .iter()
            .filter(|(path, _)| {
                head.unreadable(path) && head.at("syntax.parse", path, 1).next().is_none()
            })
            .map(|(path, _)| path.clone())
            .collect();
        let mut tasks = vec![];
        let mut names = Names(followed.iter().map(|f| f.id.clone()).collect());
        // Equal findings are numbered from the top.
        let mut found = trail.found.clone();
        found.sort_by_key(|(j, _)| (&head.issues[*j].file, head.issues[*j].line));
        for (j, source) in found {
            let earlier = followed.iter().find(|f| f.now == Some(j));
            if earlier.is_none() && self.args.recheck.is_some() {
                continue;
            }
            let id = match earlier {
                Some(finding) => finding.id.clone(),
                None => names.next(trail.owner(source), &sites[&source]),
            };
            // The step that passed never answered for what it left to a part.
            let owner = trail.owner(source);
            let told = owner == trail.author(source)
                || self.args.since.as_ref().is_some_and(|s| s.owner == owner);
            if let Some(change) = known.get(&j).filter(|_| told) {
                if *change != identity::Change::Same {
                    let place = head.place(j);
                    decision.changed.push(Known {
                        id,
                        rule: head.issues[j].rule.clone(),
                        owner: trail.owner(source).into(),
                        file: place.file,
                        line: place.line,
                        change: if *change == identity::Change::Moved {
                            "moved"
                        } else {
                            "edited"
                        },
                    });
                }
                continue;
            }
            tasks.push(self.open(trail, j, source, id, &sites[&source], earlier)?);
        }
        let settings = self.repairs(&followed, &head, &mut tasks, &mut decision)?;
        for task in &mut tasks {
            // Loosening the review itself never helps, but it is worth naming.
            if let Some(changes) = settings.get(&task.seen.commit)
                && task.state == State::Open
                && !changes.always.is_empty()
                && task.seen.commit != head.id
            {
                task.state = State::Refused;
                task.tampered = changes.always.clone();
            }
        }
        tasks.sort_by(|a, b| {
            (&a.priority, &a.file, a.line, &a.rule).cmp(&(&b.priority, &b.file, b.line, &b.rule))
        });
        for task in tasks {
            if self.args.accept.contains(&task.id) {
                decision.accepted.push(task);
            } else if task.state == State::Open && self.args.advisory.contains(&task.rule) {
                decision.advisories.push(task);
            } else {
                decision.tasks.push(task);
            }
        }
        Ok(decision)
    }

    fn known(&self, trail: &Trail) -> Result<BTreeMap<usize, identity::Change>> {
        let Some(since) = &self.args.since else {
            return Ok(BTreeMap::new());
        };
        let id = base::resolve(self.reader.root, &since.revision)?;
        let Some(commit) = self.reader.commits.get(&id) else {
            return Ok(BTreeMap::new());
        };
        Ok(commit
            .follow(trail.head())
            .into_iter()
            .filter(|(i, _)| commit.fresh.contains(i))
            .map(|(_, found)| found)
            .collect())
    }

    fn coverage<'p>(
        &self,
        head: &Commit,
        changed: impl ExactSizeIterator<Item = &'p str>,
    ) -> Coverage {
        let web = WebSyntax::default();
        let base::Snapshot { files, links, .. } = &self.reader.base.snapshot;
        let rules = &self.reader.policy.rules;
        let total = changed.len();
        let mut skipped: Vec<_> = changed
            .filter(|path| {
                let read = match head.links.get(*path) {
                    Some(end) => head.read(end),
                    None => {
                        head.files.contains_key(path)
                            || files.contains_key(*path)
                            || links.contains_key(*path)
                    }
                };
                let rules = web.supports(path)
                    || path.ends_with(".py")
                    || path.ends_with(".rs")
                    || rules.supports(path);
                !(read && rules)
            })
            .map(str::to_owned)
            .collect();
        let reviewed = total - skipped.len();
        skipped.truncate(100);
        Coverage {
            changed: total,
            reviewed,
            skipped,
        }
    }

    fn open(
        &self,
        trail: &Trail,
        j: usize,
        source: Source,
        id: String,
        site: &str,
        earlier: Option<&Followed>,
    ) -> Result<Task> {
        let head = trail.head();
        let place = head.place(j);
        let owner = trail.owner(source);
        let seen = earlier.map_or_else(|| place.clone(), |f| f.seen.clone());
        let origin = trail.origin(source).filter(|origin| *origin != seen);
        let issue = &head.issues[j];
        let graph = self.reader.graph.as_ref();
        let mut scope = vec![place.file.clone()];
        let tests = graph.map(|graph| graph.nearest_tests(&place.file));
        let tests = tests.into_iter().flatten();
        scope.extend(tests.filter(|t| *t != place.file).take(5));
        let changed = BTreeSet::from([place.file.clone()]);
        let mut affected = graph.map_or_else(Vec::new, |graph| graph.affected(changed).dependents);
        affected.truncate(20);
        let from = origin.as_ref().unwrap_or(&seen);
        let duty = head.duties.get(&j);
        Ok(Task {
            id,
            site: site.into(),
            check: self.check(owner, &issue.rule, from, duty)?,
            owner: owner.into(),
            state: State::Open,
            scope,
            affected,
            seen,
            origin,
            ..self.describe(issue, place)
        })
    }

    fn describe(&self, issue: &Issue, place: Place) -> Task {
        Task {
            id: String::new(),
            site: String::new(),
            rule: issue.rule.clone(),
            rule_digest: self.digest(&issue.rule),
            owner: String::new(),
            state: State::Refused,
            priority: issue.priority.clone(),
            file: place.file.clone(),
            line: place.line,
            title: issue.title.clone(),
            evidence: identity::evidence(issue).into(),
            action: issue.action.clone(),
            seen: place,
            origin: None,
            scope: vec![],
            affected: vec![],
            check: vec![],
            tampered: vec![],
        }
    }

    /// Close each finding that is gone, unless its own check was loosened.
    fn repairs(
        &mut self,
        followed: &[Followed],
        head: &Rc<Commit>,
        tasks: &mut Vec<Task>,
        decision: &mut Decision,
    ) -> Result<BTreeMap<String, Changes>> {
        let mut settings = BTreeMap::<String, Changes>::new();
        let mut weakened = BTreeSet::new();
        for finding in followed {
            let commit = &finding.seen.commit;
            if settings.contains_key(commit) || *commit == head.id {
                continue;
            }
            let own = followed
                .iter()
                .filter(|f| f.seen.commit == *commit && tamper::about_tests(&f.rule, &f.seen.file))
                .map(|f| (f.seen.file.as_str(), f.seen.line))
                .collect();
            let id = base::resolve(self.reader.root, commit)?;
            let seen = self.reader.commit(&id)?;
            let changes = tamper::since(self.reader.root, &seen, head, &self.args.protect, &own)?;
            settings.insert(commit.clone(), changes);
        }
        for finding in followed.iter().filter(|f| f.now.is_none()) {
            let place = &finding.seen;
            let seen = self
                .reader
                .commit(&base::resolve(self.reader.root, &place.commit)?)?;
            let changes = settings.get(&place.commit).context("missing comparison")?;
            let mut tampered = changes.always.clone();
            tampered.extend(changes.hidden.get(&place.file).cloned());
            if head.unreadable(&place.file) {
                tampered.push(alchemi_core::gate::Tampered {
                    file: place.file.clone(),
                    line: None,
                    what: "no longer parses".into(),
                });
            }
            if finding.rule == "change.removed-test" {
                let before = self.reader.base.tree();
                tampered.extend(tamper::restored(&place.file, &before, &head.files));
            }
            let plan = self.reader.plan.as_ref();
            if finding.rule == parts::STUB
                && plan.is_some_and(|p| p.contract(&place.file).is_some())
            {
                tampered.extend(tamper::dropped(&place.file, &seen.files, &head.files));
            }
            if tamper::about_tests(&finding.rule, &place.file) {
                tampered.extend(changes.tests.iter().cloned());
            } else {
                weakened.extend(changes.tests.iter().cloned());
            }
            tampered.sort();
            tampered.dedup();
            if tampered.is_empty() {
                decision.closed.push(Closed {
                    id: finding.id.clone(),
                    rule: finding.rule.clone(),
                    rule_digest: finding.digest.clone(),
                    owner: finding.owner.clone(),
                    before: Before {
                        place: finding.before().clone(),
                        result: "failed",
                    },
                    after: After {
                        commit: head.id.clone(),
                        result: "passed",
                    },
                });
                continue;
            }
            let mut scope = vec![place.file.clone()];
            scope.extend(tampered.iter().map(|t| t.file.clone()));
            scope.dedup();
            scope.truncate(20);
            let duty = seen.duties.get(&finding.issue);
            tasks.push(Task {
                id: finding.id.clone(),
                site: finding.site.clone(),
                owner: finding.owner.clone(),
                action: "Restore what the refusal names, then repair the finding itself.".into(),
                check: self.check(&finding.owner, &finding.rule, place, duty)?,
                scope,
                tampered,
                ..self.describe(&seen.issues[finding.issue], place.clone())
            });
        }
        decision.weakened = weakened.into_iter().collect();
        Ok(settings)
    }
}

fn read(path: &Path, what: &str, kib: u64) -> Result<String> {
    let mut bytes = Vec::new();
    let input: Box<dyn Read> = if path == Path::new("-") {
        Box::new(io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(path).with_context(|| format!("cannot open {what}"))?)
    };
    input.take(kib * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= kib * 1024, "{what} exceeds {kib} KiB");
    String::from_utf8(bytes).with_context(|| format!("{what} is not UTF-8 text"))
}

/// The plan as short text. A file inside the project is refused, because the
/// work that the plan judges could edit it.
fn agreed(root: &Path, source: &str) -> Result<String> {
    // Linux takes no longer argument than this.
    const KIB: u64 = 128;
    let plan = if source.trim_start().starts_with('{') {
        ensure!(
            source.len() as u64 <= KIB * 1024,
            "the plan exceeds {KIB} KiB"
        );
        parts::parse(source)?
    } else {
        let path = Path::new(source)
            .canonicalize()
            .context("cannot open the plan")?;
        ensure!(
            !path.starts_with(root),
            "the plan is inside the project, where the change can edit it"
        );
        parts::parse(&read(&path, "the plan", KIB)?)?
    };
    Ok(serde_json::to_string(&plan)?)
}

fn earlier(text: &str) -> Result<Prior> {
    let prior: Prior =
        serde_json::from_str(text).context("the earlier decision is not a gate decision")?;
    if prior.version != VERSION {
        bail!("the earlier decision has version {}", prior.version);
    }
    Ok(prior)
}

fn quoted(command: &[String]) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._/:=-".contains(&b);
    let mut words = command.iter().map(|word| {
        if !word.is_empty() && word.bytes().all(plain) {
            word.clone()
        } else {
            format!("'{}'", word.replace('\'', r"'\''"))
        }
    });
    let first = words.next().unwrap_or_default();
    words.fold(first, |all, word| format!("{all} {word}"))
}

fn text(out: &mut impl Write, d: &Decision) -> Result<()> {
    writeln!(
        out,
        "Alchemi gate  /  {:?}  /  base {}  /  head {}",
        d.decision,
        &d.base_commit[..12],
        &d.head_commit[..12]
    )?;
    writeln!(out, "{}", d.reason)?;
    for task in &d.tasks {
        writeln!(
            out,
            "\n{}  {}:{}  {}  {}\n  {}\n  {}",
            task.owner, task.file, task.line, task.rule, task.title, task.evidence, task.action
        )?;
        for item in &task.tampered {
            writeln!(out, "  Refused  {item}")?;
        }
        writeln!(out, "  Check  {}", quoted(&task.check))?;
    }
    for item in &d.closed {
        writeln!(
            out,
            "\nClosed  {}  {}  failed at {} ({}:{}), passed at {}",
            item.owner,
            item.rule,
            &item.before.place.commit[..12],
            item.before.place.file,
            item.before.place.line,
            &item.after.commit[..12]
        )?;
    }
    for item in &d.changed {
        writeln!(
            out,
            "Already known  {}  {}:{}  {}  {}",
            item.owner, item.file, item.line, item.rule, item.change
        )?;
    }
    for (part, count) in &d.waiting {
        writeln!(out, "Left to  {part}  {count}")?;
    }
    for (name, list) in [("Accepted", &d.accepted), ("Advisory", &d.advisories)] {
        for task in list {
            writeln!(
                out,
                "{name}  {}  {}:{}  {}",
                task.owner, task.file, task.line, task.rule
            )?;
        }
    }
    for item in &d.weakened {
        writeln!(out, "Changed during a repair  {item}")?;
    }
    for item in &d.stale {
        writeln!(
            out,
            "Not followed  {}  {}  {}",
            item.owner, item.rule, item.why
        )?;
    }
    if !d.coverage.skipped.is_empty() {
        writeln!(out, "Not reviewed  {}", d.coverage.skipped.join(", "))?;
    }
    writeln!(
        out,
        "Static review only. It does not show how the code behaves."
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_name_owners_commits_and_places() {
        let origin: Origin = "part/2.b=main~1".parse().unwrap();
        assert_eq!(
            (origin.owner.as_str(), origin.revision.as_str()),
            ("part/2.b", "main~1")
        );
        for bad in ["", "=x", "a b=x", "-a=x", "a"] {
            assert!(bad.parse::<Origin>().is_err(), "{bad}");
        }
        let spot: Spot = "quality.stub:src/odd:name.ts:12".parse().unwrap();
        assert_eq!((spot.file.as_str(), spot.line), ("src/odd:name.ts", 12));
        for bad in ["", "rule", "rule:file", "rule:file:x"] {
            assert!(bad.parse::<Spot>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_finding_continues_one_earlier_finding_and_the_last_decision_goes_first() {
        let item = |ends| Followed {
            id: String::new(),
            site: String::new(),
            rule: String::new(),
            digest: String::new(),
            owner: String::new(),
            seen: Place {
                commit: String::new(),
                file: String::new(),
                line: 1,
            },
            issue: 0,
            last: None,
            ends,
            now: None,
        };
        let found = [3, 4].map(|issue| (issue, Source { node: 0, issue }));
        let run = |ends: &[[Option<usize>; 2]]| {
            let mut list: Vec<_> = ends.iter().map(|ends| item(*ends)).collect();
            settle(&mut list, &found);
            list.iter().map(|f| f.now).collect::<Vec<_>>()
        };
        // The second one was there a moment ago, so the first one is gone.
        assert_eq!(run(&[[None, Some(3)], [Some(3), Some(4)]]), [None, Some(3)]);
        assert_eq!(run(&[[None, Some(4)], [Some(3), None]]), [Some(4), Some(3)]);
        // Position 9 is a finding of the base again.
        assert_eq!(run(&[[Some(9), Some(4)]]), [Some(4)]);
        assert_eq!(run(&[[Some(9), None]]), [None]);
    }

    #[test]
    fn an_id_is_used_once() {
        let mut names = Names::default();
        let first = names.next("a", "site");
        let second = names.next("a", "site");
        assert_ne!(first, second);
        assert_ne!(names.next("b", "site"), first);
        // The first number that nobody holds, whatever happened before.
        let mut later = Names([second].into());
        assert_eq!(later.next("a", "site"), first);
    }

    #[test]
    fn a_plan_has_a_limit() {
        let plan = |padding: usize| {
            let padding = " ".repeat(padding);
            format!(r#"{{"parts":[{{"id":"a","scope":["x/"]}}]{padding}}}"#)
        };
        let short = agreed(Path::new("/"), &plan(0)).unwrap();
        assert_eq!(agreed(Path::new("/"), &plan(1000)).unwrap(), short);
        let error = agreed(Path::new("/"), &plan(128 * 1024)).unwrap_err();
        assert_eq!(error.to_string(), "the plan exceeds 128 KiB");
    }

    #[test]
    fn a_printed_command_survives_a_shell() {
        let command = ["alchemi", "src/a b.ts", "it's", ""].map(str::to_owned);
        assert_eq!(quoted(&command), r"alchemi 'src/a b.ts' 'it'\''s' ''");
    }
}
