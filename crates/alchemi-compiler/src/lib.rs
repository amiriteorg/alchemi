//! Compile cited, accepted sites to a closed set of Tree-sitter predicates.
//! No filesystem access, arbitrary query text, project code execution or graph linking.
use alchemi_adapters::{
    AnalyzerAdapter, WebSyntax,
    contracts::{self, Reader},
    index::{Imports, Indexer},
    specialists::Kind,
};
use alchemi_core::{
    Category, Config, Finding, Layer, Location, Severity, fingerprint, plan::covers,
    valid_relative_path,
};
use alchemi_graph::{Import, build::Build};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Language {
    Web,
    Python,
    Swift,
}

fn language(file: &str) -> Option<Language> {
    if file.ends_with(".swift") {
        Some(Language::Swift)
    } else if file.ends_with(".py") {
        Some(Language::Python)
    } else {
        let web = WebSyntax::default().supports(file);
        web.then_some(Language::Web)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Shape {
    LoopCall,
    ForwardArgument,
    MainActorCall,
    MainActorStaticCall,
    MissingGuard,
    PrivateImport,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    language: Language,
    shape: Shape,
    /// A function, or the path of a private file.
    symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    guard: Option<String>,
    /// The files and folders that may import a private file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    within: Vec<String>,
    /// The private names of that file. All of it is private if there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    names: Vec<String>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tests {
    positive: String,
    negative: String,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    version: u8,
    id: String,
    pattern: Pattern,
    snapshot_id: String,
    accepted: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    postmortem: Option<String>,
    tests: Tests,
}

fn digest(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn ascending(list: &[String]) -> bool {
    list.windows(2).all(|pair| pair[0] < pair[1])
}

impl Pattern {
    /// Can an import name this file by its path alone, and may its own part
    /// import it?
    fn private(&self) -> bool {
        let file = &self.symbol;
        let path = |entry: &str| valid_relative_path(entry.strip_suffix('/').unwrap_or(entry));
        let named = if self.language == Language::Python {
            // Every module in a package runs this file too.
            let package = file.ends_with("__init__.py");
            let path = file.strip_suffix(".py").unwrap_or_default();
            !package && path.split('/').all(Config::valid_route_guard)
        } else {
            let plain = |c: char| c.is_ascii_alphanumeric() || "_-@./$~#".contains(c);
            path(file) && file.chars().all(plain)
        };
        named
            && language(file) == Some(self.language)
            && self.within.iter().all(|entry| path(entry))
            && ascending(&self.within)
            && covers(&self.within, file)
    }

    fn tests(&self) -> Result<Tests> {
        use Language::*;
        use Shape::*;
        let s = &self.symbol;
        let valid = match self.shape {
            MainActorStaticCall => s.split_once('.').is_some_and(|(owner, method)| {
                owner.starts_with(char::is_uppercase)
                    && Config::valid_route_guard(owner)
                    && Config::valid_route_guard(method)
            }),
            PrivateImport => self.private(),
            _ => Config::valid_route_guard(s),
        };
        ensure!(valid, "unsupported symbol");
        ensure!(
            self.names
                .iter()
                .all(|name| Config::valid_route_guard(name))
                && ascending(&self.names),
            "unsupported name"
        );
        ensure!(
            self.guard.is_some() == (self.shape == MissingGuard)
                && self.within.is_empty() == (self.shape != PrivateImport)
                && (self.names.is_empty() || self.shape == PrivateImport),
            "unexpected guard or scope"
        );
        // Nothing in a sorted list comes after its last name.
        let name = self.names.last();
        let other = name.map(|name| format!("{name}_"));
        let (positive, negative) = match (self.language, self.shape) {
            (Web, LoopCall) => (
                format!("function demo(xs) {{ for (const x of xs) {s}(x); }}"),
                format!("function demo(x) {{ {s}(x); }}"),
            ),
            (Python, LoopCall) => (
                format!("def demo(xs):\n    for x in xs:\n        {s}(x)\n"),
                format!("def demo(x):\n    {s}(x)\n"),
            ),
            (Web, ForwardArgument) => (
                format!("function demo(x) {{ return {s}(x); }}"),
                format!("function demo(x) {{ return {s}(x + 1); }}"),
            ),
            (Python, ForwardArgument) => (
                format!("def demo(x):\n    return {s}(x)\n"),
                format!("def demo(x):\n    return {s}(x + 1)\n"),
            ),
            (Swift, MainActorCall | MainActorStaticCall) => (
                format!("@MainActor\nfunc demo() {{ {s}() }}\n"),
                format!("func demo() {{ {s}() }}\n"),
            ),
            (Web, MissingGuard) => {
                let g = self.guard.as_deref().context("missing guard")?;
                ensure!(Config::valid_route_guard(g) && g != s, "invalid guard");
                (
                    format!("app.get('/demo', {s});"),
                    format!("app.get('/demo', {g}, {s});"),
                )
            }
            (Web, PrivateImport) => {
                let line =
                    |kind: &str, name: &str| format!("import {kind}{{ {name} }} from '../../{s}';");
                match (name, other) {
                    (Some(name), Some(other)) => {
                        // A module can export "default" and other reserved words.
                        let name = format!("{name} as demo");
                        let negative = [line("type ", &name), line("", &other)];
                        (line("", &name), negative.join("\n"))
                    }
                    _ => (line("", "demo"), line("type ", "Demo")),
                }
            }
            (Python, PrivateImport) => {
                let module = s.trim_end_matches(".py").replace('/', ".");
                let line = |name: &str| format!("from {module} import {name}\n");
                let whole = format!("import {module}\n");
                match (name, other) {
                    (Some(name), Some(other)) => (
                        line(name),
                        format!(
                            "{whole}{}if TYPE_CHECKING:\n    {}",
                            line(&other),
                            line(name)
                        ),
                    ),
                    _ => (whole.clone(), format!("if TYPE_CHECKING:\n    {whole}")),
                }
            }
            _ => bail!("unsupported rule language"),
        };
        Ok(Tests { positive, negative })
    }
}

pub struct Site<'a> {
    pub finding: &'a Finding,
    pub target_file: &'a str,
    pub target_line: usize,
    pub symbol: &'a str,
}

pub fn compile(
    snapshot: &str,
    sites: &[Site<'_>],
    guard: Option<String>,
    postmortem: Option<String>,
) -> Result<Rule> {
    let first = sites.first().context("no accepted sites")?;
    let finding = first.finding;
    let lang = language(&finding.location.file).context("unsupported language")?;
    let mut locations = BTreeSet::new();
    for site in sites {
        let f = site.finding;
        ensure!(
            f.rule_id == finding.rule_id
                && language(&f.location.file) == Some(lang)
                && (site.symbol, site.target_file, site.target_line)
                    == (first.symbol, first.target_file, first.target_line),
            "accept findings for the same rule and target declaration"
        );
        ensure!(
            locations.insert((&f.location.file, f.location.start_line)),
            "accept distinct source sites"
        );
    }
    let shape = match finding.rule_id.as_str() {
        "alchemi.graph.loop-io" => Shape::LoopCall,
        "alchemi.graph.forwarding-chain" => Shape::ForwardArgument,
        "alchemi.graph.main-actor-sleep" if first.symbol.contains('.') => {
            Shape::MainActorStaticCall
        }
        "alchemi.graph.main-actor-sleep" => Shape::MainActorCall,
        "alchemi.graph.route-guard" => Shape::MissingGuard,
        _ => bail!("unsupported finding"),
    };
    let pattern = Pattern {
        language: lang,
        shape,
        symbol: first.symbol.into(),
        guard,
        within: vec![],
        names: vec![],
    };
    let accepted = sites.iter().map(|s| s.finding.id.clone());
    Rule::new(snapshot, pattern, accepted.collect(), postmortem)
}

/// An accepted import of a file that belongs to one part of the code.
pub struct Crossing<'a> {
    pub id: &'a str,
    pub file: &'a str,
    pub line: usize,
    pub target: &'a str,
    /// The private names that it takes. All of the file is private if there are none.
    pub names: &'a [String],
    /// The files and folders of that part. A folder ends in a slash.
    pub within: &'a [String],
}

/// Keep a file private to its part.
pub fn boundary(
    snapshot: &str,
    crossings: &[Crossing<'_>],
    postmortem: Option<String>,
) -> Result<Rule> {
    let first = crossings.first().context("no accepted imports")?;
    let lang = language(first.target).context("unsupported language")?;
    let mut places = BTreeSet::new();
    for one in crossings {
        ensure!(
            one.target == first.target
                && one.within == first.within
                && language(one.file) == Some(lang),
            "accept imports of the same file"
        );
        ensure!(
            places.insert((one.file, one.line)),
            "accept distinct source sites"
        );
    }
    let all = crossings.iter().any(|one| one.names.is_empty());
    let names = crossings.iter().filter(|_| !all).flat_map(|one| one.names);
    let sorted = |list: BTreeSet<&String>| list.into_iter().cloned().collect();
    let pattern = Pattern {
        language: lang,
        shape: Shape::PrivateImport,
        symbol: first.target.into(),
        guard: None,
        within: sorted(first.within.iter().collect()),
        names: sorted(names.collect()),
    };
    let accepted = crossings.iter().map(|one| one.id.to_owned()).collect();
    Rule::new(snapshot, pattern, accepted, postmortem)
}

fn pattern_id(p: &Pattern) -> Result<String> {
    Ok(format!(
        "alchemi.local.{}",
        fingerprint(["pattern-v1", &serde_json::to_string(p)?])
    ))
}

impl Rule {
    fn new(
        snapshot: &str,
        pattern: Pattern,
        mut accepted: Vec<String>,
        postmortem: Option<String>,
    ) -> Result<Self> {
        accepted.sort();
        let rule = Self {
            version: 1,
            id: pattern_id(&pattern)?,
            tests: pattern.tests()?,
            pattern,
            snapshot_id: snapshot.into(),
            accepted,
            postmortem,
        };
        rule.validate()?;
        Ok(rule)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn parse(text: &str) -> Result<Self> {
        let rule: Self =
            serde_json::from_str(text).map_err(|_| anyhow::anyhow!("invalid local rule"))?;
        rule.validate()?;
        Ok(rule)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.id == pattern_id(&self.pattern)? && digest(&self.snapshot_id),
            "invalid rule identity"
        );
        ensure!(
            self.postmortem
                .as_ref()
                .is_none_or(|s| (1..=64).contains(&s.len())
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))),
            "invalid incident reference"
        );
        ensure!(
            (1..=32).contains(&self.accepted.len())
                && (self.accepted.len() >= 2 || self.postmortem.is_some())
                && self.accepted.iter().all(|s| digest(s))
                && self.accepted.windows(2).all(|p| p[0] < p[1]),
            "require two distinct acceptances or a postmortem reference"
        );
        ensure!(
            self.tests == self.pattern.tests()?,
            "unexpected rule controls"
        );
        let file = match self.pattern.language {
            Language::Web => ".alchemi/rules/test.ts",
            Language::Python => ".alchemi/rules/test.py",
            Language::Swift => ".alchemi/rules/test.swift",
        };
        let mut matcher = Matcher::new(std::iter::once(self))?;
        ensure!(
            matcher.check(file, &self.tests.positive)?.len() == 1
                && matcher.check(file, &self.tests.negative)?.is_empty(),
            "local rule failed its controls"
        );
        Ok(())
    }
}

/// Who may import a private file, or some names of it.
struct Boundary {
    rule: String,
    within: Vec<String>,
    names: BTreeSet<String>,
}

#[derive(Default)]
struct Matcher {
    parser: Indexer,
    reader: Reader,
    config: Config,
    languages: BTreeSet<Language>,
    // At most one syntax pass per selected source regardless of rule count.
    rules: BTreeMap<(Language, Shape), BTreeMap<String, String>>,
    private: BTreeSet<String>,
    boundaries: BTreeMap<String, Vec<Boundary>>,
}

impl Matcher {
    fn new<'a>(rules: impl Iterator<Item = &'a Rule>) -> Result<Self> {
        let mut out = Self::default();
        for r in rules {
            let p = &r.pattern;
            if p.guard.is_some() {
                ensure!(
                    out.config.required_route_guard.is_none()
                        || out.config.required_route_guard == p.guard,
                    "local route rules must share one middleware name"
                );
                out.config.required_route_guard.clone_from(&p.guard);
            }
            out.languages.insert(p.language);
            let (symbol, id) = (p.symbol.clone(), r.id.clone());
            let fresh = if p.shape == Shape::PrivateImport {
                out.private.insert(symbol.clone());
                let known = out.boundaries.entry(symbol).or_default();
                let fresh = known.iter().all(|one| one.rule != id);
                known.push(Boundary {
                    rule: id,
                    within: p.within.clone(),
                    names: p.names.iter().cloned().collect(),
                });
                fresh
            } else {
                let known = out.rules.entry((p.language, p.shape)).or_default();
                known.insert(symbol, id).is_none()
            };
            ensure!(fresh, "duplicate local rule");
        }
        Ok(out)
    }

    fn supports(&self, file: &str) -> bool {
        language(file).is_some_and(|lang| self.languages.contains(&lang))
    }

    fn check(&mut self, file: &str, source: &str) -> Result<Vec<Finding>> {
        let lang = language(file).context("unknown language")?;
        let (facts, marks) = self
            .parser
            .inspect(file, source, &self.config, Imports::Loaded)?;
        let mut counts = BTreeMap::new();
        let mut out = vec![];
        let mut add = |rule: &String, owner: Option<String>, line, text, evidence: &str| {
            let (category, title, impact) = text;
            let key = fingerprint([rule, file, owner.as_deref().unwrap_or_default()]);
            let index = counts.entry(key.clone()).or_insert(0usize);
            let id = fingerprint([key.as_str(), &index.to_string()]);
            *index += 1;
            out.push(Finding {
                id,
                rule_id: rule.clone(),
                layer: Layer::Deterministic,
                category,
                severity: Severity::Medium,
                confidence: 1.0,
                location: Location {
                    file: file.into(),
                    start_line: line,
                    end_line: line,
                    symbol: owner,
                    route: None,
                },
                title,
                evidence: evidence.into(),
                impact,
                dependency: None,
                patch: None,
                promotable_to_rule: None,
            });
        };
        for m in marks {
            let call = &facts.calls[m.call];
            let (shape, category, title, impact) = match m.kind {
                Kind::Loop => (
                    Shape::LoopCall,
                    Category::Efficiency,
                    "Review a repeated helper call",
                    "Measure per-item work and consider a batch operation.",
                ),
                Kind::Forward => (
                    Shape::ForwardArgument,
                    Category::Quality,
                    "Review a forwarding wrapper",
                    "Check API compatibility before removing a layer.",
                ),
                Kind::MainActor => (
                    if call.swift_receiver.is_some() {
                        Shape::MainActorStaticCall
                    } else {
                        Shape::MainActorCall
                    },
                    Category::Concurrency,
                    "Review a main actor call",
                    "Check the helper for blocking work on the main actor.",
                ),
                Kind::Guard => (
                    Shape::MissingGuard,
                    Category::Security,
                    "Review handler middleware",
                    "Check the required middleware before this handler.",
                ),
                _ => continue,
            };
            let qualified;
            let symbol = if let Some(owner) = &call.swift_receiver {
                qualified = format!("{owner}.{}", call.name);
                &qualified
            } else {
                &call.name
            };
            let Some(rule) = self.rules.get(&(lang, shape)).and_then(|r| r.get(symbol)) else {
                continue;
            };
            let evidence = "The name and syntax match a local rule. The current declaration and runtime behavior are unverified.";
            let text = (category, title, impact);
            add(rule, Some(m.owner), call.line, text, evidence);
        }
        for (rule, line, evidence) in self.crossings(file, source, &facts.imports) {
            let text = (
                Category::Quality,
                "Review an import of a private file",
                "Use what its part offers to others, or retire the rule if that part changed.",
            );
            add(&rule, None, line, text, &evidence);
        }
        Ok(out)
    }

    /// The imports that a rule keeps to the part of the file they lead to. No
    /// other file or setting of the project is known here, so a path shows it.
    fn crossings(
        &mut self,
        file: &str,
        source: &str,
        imports: &[Import],
    ) -> Vec<(String, usize, String)> {
        let build = Build::default();
        let lead = |name: &str| build.resolve(file, name, &self.private);
        let leads = imports.iter();
        let leads = leads.filter_map(|import| Some((import.line, lead(&import.name)?)));
        let leads: BTreeSet<_> = leads.collect();
        let mut out = vec![];
        for (line, target) in leads {
            let rules = self.boundaries[&target].iter();
            for one in rules.filter(|one| !covers(&one.within, file)) {
                let evidence = if one.names.is_empty() {
                    format!("This leads to {target}. A local rule keeps it to its own part.")
                } else {
                    let taken = if file.ends_with(".py") {
                        let here = imports.iter().filter(|import| import.line == line);
                        let here: Vec<_> = here.map(|import| import.name.as_str()).collect();
                        contracts::members(&here, &target, lead)
                    } else {
                        let module = |name: &str| lead(name).as_ref() == Some(&target);
                        self.reader.taken(file, source, line, module)
                    };
                    let taken = taken.unwrap_or_default();
                    let names: Vec<_> = taken.intersection(&one.names).map(|s| &**s).collect();
                    if names.is_empty() {
                        continue;
                    }
                    let names = names.join(", ");
                    format!(
                        "This takes {names} from {target}. A local rule keeps that to its own part."
                    )
                };
                out.push((one.rule.clone(), line, evidence));
            }
        }
        out
    }
}

pub struct Scanner {
    builtin: WebSyntax,
    matcher: Matcher,
    pub policy: Option<String>,
}

impl Scanner {
    pub fn new(rules: &[Rule]) -> Result<Self> {
        let policy = if rules.is_empty() {
            None
        } else {
            Some(fingerprint(["rules-v1", &serde_json::to_string(rules)?]))
        };
        Ok(Self {
            builtin: WebSyntax::default(),
            matcher: Matcher::new(rules.iter())?,
            policy,
        })
    }
    pub fn local(&mut self, file: &str, source: &str) -> Result<Vec<Finding>> {
        if self.matcher.supports(file) {
            self.matcher.check(file, source)
        } else {
            Ok(vec![])
        }
    }
}

impl AnalyzerAdapter for Scanner {
    fn supports(&self, file: &str) -> bool {
        self.builtin.supports(file) || self.matcher.supports(file)
    }
    fn analyze(&mut self, file: &str, source: &str, config: &Config) -> Result<Vec<Finding>> {
        let mut out = if self.builtin.supports(file) {
            self.builtin.analyze(file, source, config)?
        } else {
            vec![]
        };
        out.extend(self.local(file, source)?);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = "2222222222222222222222222222222222222222222222222222222222222222";
    const ID: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    /// A rule about one accepted import in a file outside of the part.
    fn keep(target: &str, names: &[&str], within: &[&str]) -> Result<Rule> {
        let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let one = Crossing {
            id: ID,
            file: if target.ends_with(".py") {
                "x.py"
            } else {
                "x.ts"
            },
            line: 1,
            target,
            names: &owned(names),
            within: &owned(within),
        };
        boundary(RUN, &[one], Some("run-7".into()))
    }

    fn evidence(rules: &[Rule], file: &str, source: &str) -> Vec<(usize, String)> {
        let mut scanner = Scanner::new(rules).unwrap();
        let found = scanner.local(file, source).unwrap().into_iter();
        found.map(|f| (f.location.start_line, f.evidence)).collect()
    }

    #[test]
    fn a_rule_of_an_earlier_version_keeps_its_id_and_its_text() {
        let text = r#"{"version":1,"id":"alchemi.local.804a858f2df9ca336e6e136cde2f1d64c1b94e9170fb26fae58ae99d234da44e","pattern":{"language":"web","shape":"loop-call","symbol":"loadStock"},"snapshotId":"eb00fa7ed5e12ecf10663170f96601472f2ff74bef0d9031d2db8a6262d914bc","accepted":["8a96d885be4d500e3b33aa93a385ac798a133a5e5fcf787c8b2a73e2b1db0366","9cf0b9050790fc87bf2e50ce39cdc1198b712abe49897197bab7a3837015dc06"],"tests":{"positive":"function demo(xs) { for (const x of xs) loadStock(x); }","negative":"function demo(x) { loadStock(x); }"}}"#;
        let rule = Rule::parse(text).unwrap();
        assert_eq!(serde_json::to_string(&rule).unwrap(), text);
    }

    #[test]
    fn a_rule_about_a_private_file_reads_back_as_it_was() {
        for (target, names, within) in [
            ("src/days.ts", &[][..], &["src/days.ts"][..]),
            ("src/$id.route.tsx", &["default", "day"], &["src/"]),
            (
                "app/days.py",
                &["day", "_hour"],
                &["tests/", "app/", "app/"],
            ),
        ] {
            let rule = keep(target, names, within).unwrap();
            let text = serde_json::to_string(&rule).unwrap();
            assert!(Rule::parse(&text).unwrap() == rule);
            let sorted = |list: &[&str]| {
                let list: BTreeSet<_> = list.iter().map(|s| (*s).to_owned()).collect();
                list.into_iter().collect::<Vec<_>>()
            };
            assert_eq!(rule.pattern.names, sorted(names));
            assert_eq!(rule.pattern.within, sorted(within));
        }
    }

    #[test]
    fn a_rule_needs_a_path_that_an_import_can_show() {
        let symbol = "unsupported symbol";
        for (target, names, within, reason) in [
            // Python runs a package before each of its modules.
            ("app/__init__.py", &[][..], &["app/"][..], symbol),
            ("app/my-days.py", &[], &["app/"], symbol),
            ("app.v2/days.py", &[], &["app.v2/"], symbol),
            ("src/two words.ts", &[], &["src/"], symbol),
            ("src/quote'.ts", &[], &["src/"], symbol),
            ("src/tag\u{e4}.ts", &[], &["src/"], symbol),
            ("../days.ts", &[], &["../"], symbol),
            ("src/days.ts", &[], &["src/../"], symbol),
            ("src/days.ts", &[], &["/src/"], symbol),
            ("src/days.ts", &[], &["/abs/", "src/"], symbol),
            ("src/../days.ts", &[], &["src/"], symbol),
            // Its own part has to keep the file.
            ("src/days.ts", &[], &["src/calendar/"], symbol),
            ("src/days.ts", &[], &[], symbol),
            ("src/days.ts", &["a-b"], &["src/"], "unsupported name"),
            ("src/days.ts", &[""], &["src/"], "unsupported name"),
            ("src/days.css", &[], &["src/"], "unsupported language"),
        ] {
            let error = keep(target, names, within).err().map(|e| e.to_string());
            assert_eq!(
                error.as_deref(),
                Some(reason),
                "{target} {names:?} {within:?}"
            );
        }
    }

    /// Someone can edit a rule file and give it the ID of its new pattern.
    #[test]
    fn every_field_of_a_pattern_is_checked_when_a_rule_is_read() {
        let list = |words: &[&str]| words.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let import = || Pattern {
            language: Language::Web,
            shape: Shape::PrivateImport,
            symbol: "src/days.ts".into(),
            guard: None,
            within: list(&["src/", "test/"]),
            names: list(&["day", "hour"]),
        };
        let call = || Pattern {
            shape: Shape::LoopCall,
            symbol: "load".into(),
            within: vec![],
            names: vec![],
            ..import()
        };
        let read = |pattern| {
            let ids = vec![ID.to_owned()];
            let rule = Rule::new(RUN, pattern, ids, Some("run-7".into()));
            rule.map(|_| ()).map_err(|e| e.to_string())
        };
        assert_eq!(read(import()), Ok(()));
        assert_eq!(read(call()), Ok(()));
        let field = "unexpected guard or scope";
        for (pattern, reason) in [
            (
                Pattern {
                    within: list(&["test/", "src/"]),
                    ..import()
                },
                "unsupported symbol",
            ),
            (
                Pattern {
                    within: list(&["src/", "src/"]),
                    ..import()
                },
                "unsupported symbol",
            ),
            (
                Pattern {
                    symbol: "src/days.py".into(),
                    ..import()
                },
                "unsupported symbol",
            ),
            (
                Pattern {
                    language: Language::Python,
                    ..import()
                },
                "unsupported symbol",
            ),
            (
                Pattern {
                    names: list(&["hour", "day"]),
                    ..import()
                },
                "unsupported name",
            ),
            (
                Pattern {
                    names: list(&["day", "day"]),
                    ..import()
                },
                "unsupported name",
            ),
            (
                Pattern {
                    guard: Some("auth".into()),
                    ..import()
                },
                field,
            ),
            (
                Pattern {
                    within: list(&["src/"]),
                    ..call()
                },
                field,
            ),
            (
                Pattern {
                    names: list(&["day"]),
                    ..call()
                },
                field,
            ),
        ] {
            assert_eq!(read(pattern), Err(reason.to_owned()));
        }
        let text = serde_json::to_string(&keep("src/days.ts", &["day"], &["src/"]).unwrap());
        let text = text.unwrap();
        for (from, to) in [
            (r#""names":["day"]"#, r#""names":["hour"]"#),
            ("import { day as demo }", "import { hour as demo }"),
            (r#""names":["day"]"#, r#""names":["day"],"more":1"#),
        ] {
            assert!(text.contains(from), "{from}");
            assert!(Rule::parse(&text.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn a_rule_only_reports_what_the_import_shows() {
        let whole =
            |file: &str| format!("This leads to {file}. A local rule keeps it to its own part.");
        let some = |file: &str, names: &str| {
            format!("This takes {names} from {file}. A local rule keeps that to its own part.")
        };
        let web = "src/days.ts";
        let part = &["src/days.ts", "test/"];
        let all = [keep(web, &[], part).unwrap()];
        let named = [keep(web, &["day", "default", "hour"], part).unwrap()];
        for (file, line, wide, names) in [
            ("src/a.ts", "import { day } from './days';", true, "day"),
            (
                "src/a.ts",
                "import { day as d, week, hour } from './days.js';",
                true,
                "day, hour",
            ),
            ("src/a.ts", "import { week } from './days';", true, ""),
            (
                "src/a.ts",
                "import { default as d } from './days';",
                true,
                "default",
            ),
            ("src/a.ts", "import d from './days';", true, ""),
            ("src/a.ts", "import * as d from './days';", true, ""),
            ("src/a.ts", "export { hour } from './days';", true, "hour"),
            ("src/a.ts", "import type { day } from './days';", false, ""),
            (
                "src/a.ts",
                "import { type day, week } from './days';",
                true,
                "",
            ),
            ("src/a.ts", "import { day } from './day';", false, ""),
            ("src/a.ts", "import { day } from 'days';", false, ""),
            (
                "src/a.ts",
                "import { week } from './days'; import { day } from './day';",
                true,
                "",
            ),
            (
                "src/deep/a.jsx",
                "import { day } from '../days';",
                true,
                "day",
            ),
            (
                "test/days.ts",
                "import { day } from '../src/days';",
                false,
                "",
            ),
            ("src/days.ts", "import { day } from './days';", false, ""),
        ] {
            let source = format!("run();\n{line}\n");
            let found = |text: String, is: bool| Vec::from_iter(is.then_some((2, text)));
            assert_eq!(
                evidence(&all, file, &source),
                found(whole(web), wide),
                "{line}"
            );
            let wanted = found(some(web, names), !names.is_empty());
            assert_eq!(evidence(&named, file, &source), wanted, "{line}");
        }
        let days = "app/days.py";
        let part = &["app/calendar/", "app/days.py"];
        let all = [keep(days, &[], part).unwrap()];
        let named = [keep(days, &["day", "hour"], part).unwrap()];
        for (file, line, wide, names) in [
            ("app/a.py", "from .days import day", true, "day"),
            (
                "app/a.py",
                "from app.days import hour as h, week, day",
                true,
                "day, hour",
            ),
            ("app/a.py", "from app.days import week", true, ""),
            ("app/a.py", "from app import days", true, ""),
            ("app/a.py", "import app.days as d", true, ""),
            ("app/a.py", "from app.day import day", false, ""),
            ("app/a.py", "from days import day", false, ""),
            (
                "app/a.py",
                "from .days import week; from .day import day",
                true,
                "",
            ),
            ("app/api/a.py", "from ..days import day", true, "day"),
            ("app/calendar/a.py", "from ..days import day", false, ""),
        ] {
            let source =
                format!("run()\n{line}\nif TYPE_CHECKING:\n    from app.days import day\n");
            let found = |text: String, is: bool| Vec::from_iter(is.then_some((2, text)));
            assert_eq!(
                evidence(&all, file, &source),
                found(whole(days), wide),
                "{line}"
            );
            let wanted = found(some(days, names), !names.is_empty());
            assert_eq!(evidence(&named, file, &source), wanted, "{line}");
        }
        // Every line answers for its own names.
        let source = "from .days import week\nfrom .days import day\n";
        let wanted = [(2, some(days, "day"))];
        assert_eq!(evidence(&named, "app/a.py", source), wanted);
        let lines: Vec<_> = evidence(&all, "app/a.py", source)
            .iter()
            .map(|x| x.0)
            .collect();
        assert_eq!(lines, [1, 2]);
    }

    #[test]
    fn several_rules_can_speak_about_one_file() {
        let day = || keep("src/days.ts", &["day"], &["src/days.ts"]).unwrap();
        let hour = keep("src/days.ts", &["hour"], &["src/days.ts"]).unwrap();
        let api = keep("src/days.ts", &["day"], &["src/api/", "src/days.ts"]).unwrap();
        assert!(Scanner::new(&[day(), day()]).is_err());
        let rules = [day(), hour, api];
        let source = "import { day, hour } from '../days';\n";
        let found = evidence(&rules, "src/api/a.ts", source);
        let names: Vec<_> = found.iter().map(|one| one.1.split(' ').nth(2)).collect();
        assert_eq!(names, [Some("day"), Some("hour")]);
        assert_eq!(evidence(&rules, "src/web/a.ts", source).len(), 3);
        // A rule about TypeScript says nothing about Python.
        let scanner = Scanner::new(&rules).unwrap();
        assert!(scanner.matcher.supports("a.js") && !scanner.matcher.supports("a.py"));
    }

    #[test]
    fn accepted_imports_have_to_agree() {
        let part = ["src/days.ts".to_owned()];
        let (day, hour) = (["day".to_owned()], ["hour".to_owned()]);
        let one = |id, file, target, names| Crossing {
            id,
            file,
            line: 1,
            target,
            names,
            within: &part,
        };
        let first = || one(ID, "src/a.ts", "src/days.ts", &day);
        let wider = ["src/".to_owned()];
        let names = |second| {
            let rule = boundary(RUN, &[first(), second], None);
            rule.map(|rule| rule.pattern.names)
                .map_err(|e| e.to_string())
        };
        let file = "src/b.ts";
        let days = "src/days.ts";
        assert_eq!(names(one(RUN, file, days, &hour)).unwrap(), ["day", "hour"]);
        // One import of a private file makes all of it private.
        assert_eq!(names(one(RUN, file, days, &[])).unwrap(), [""; 0]);
        let same = "accept imports of the same file";
        assert_eq!(
            names(one(RUN, file, "src/weeks.ts", &day)).unwrap_err(),
            same
        );
        assert_eq!(names(one(RUN, "src/b.py", days, &day)).unwrap_err(), same);
        let other = Crossing {
            within: &wider,
            ..one(RUN, file, days, &day)
        };
        assert_eq!(names(other).unwrap_err(), same);
        let sites = "accept distinct source sites";
        assert_eq!(names(one(RUN, "src/a.ts", days, &day)).unwrap_err(), sites);
    }
}
