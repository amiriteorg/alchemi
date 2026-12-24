//! Compile cited, accepted sites to a closed set of Tree-sitter predicates.
//! No filesystem access, arbitrary query text, project code execution or graph linking.
use alchemi_adapters::{AnalyzerAdapter, WebSyntax, index::Indexer, specialists::Kind};
use alchemi_core::{Category, Config, Finding, Layer, Location, Severity, fingerprint};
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
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    language: Language,
    shape: Shape,
    symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    guard: Option<String>,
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

impl Pattern {
    fn tests(&self) -> Result<Tests> {
        use Language::*;
        use Shape::*;
        let s = &self.symbol;
        let valid = if self.shape == MainActorStaticCall {
            s.split_once('.').is_some_and(|(owner, method)| {
                owner.starts_with(char::is_uppercase)
                    && Config::valid_route_guard(owner)
                    && Config::valid_route_guard(method)
            })
        } else {
            Config::valid_route_guard(s)
        };
        ensure!(valid, "unsupported symbol");
        ensure!(
            self.guard.is_some() == (self.shape == MissingGuard),
            "unexpected guard"
        );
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
    };
    let tests = pattern.tests()?;
    let mut accepted: Vec<_> = sites.iter().map(|s| s.finding.id.clone()).collect();
    accepted.sort();
    let rule = Rule {
        version: 1,
        id: pattern_id(&pattern)?,
        pattern,
        snapshot_id: snapshot.into(),
        accepted,
        postmortem,
        tests,
    };
    rule.validate()?;
    Ok(rule)
}

fn pattern_id(p: &Pattern) -> Result<String> {
    Ok(format!(
        "alchemi.local.{}",
        fingerprint(["pattern-v1", &serde_json::to_string(p)?])
    ))
}

impl Rule {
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
            Language::Web => "test.ts",
            Language::Python => "test.py",
            Language::Swift => "test.swift",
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

#[derive(Default)]
struct Matcher {
    parser: Indexer,
    config: Config,
    // At most one syntax pass per selected source regardless of rule count.
    rules: BTreeMap<(Language, Shape), BTreeMap<String, String>>,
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
            let prior = out
                .rules
                .entry((p.language, p.shape))
                .or_default()
                .insert(p.symbol.clone(), r.id.clone());
            ensure!(prior.is_none(), "duplicate local rule");
        }
        Ok(out)
    }

    fn supports(&self, file: &str) -> bool {
        language(file).is_some_and(|lang| self.rules.keys().any(|(l, _)| *l == lang))
    }

    fn check(&mut self, file: &str, source: &str) -> Result<Vec<Finding>> {
        let lang = language(file).context("unknown language")?;
        let (facts, marks) = self.parser.inspect(file, source, &self.config)?;
        let mut counts = BTreeMap::new();
        let mut out = vec![];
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
            let key = fingerprint([rule, file, &m.owner]);
            let index = counts.entry(key.clone()).or_insert(0usize);
            let id = fingerprint([key.as_str(), &index.to_string()]);
            *index += 1;
            out.push(Finding{
                id,rule_id:rule.clone(),layer:Layer::Deterministic,category,severity:Severity::Medium,confidence:1.0,
                location:Location{file:file.into(),start_line:call.line,end_line:call.line,symbol:Some(m.owner),route:None},
                title,evidence:"The name and syntax match a local rule. The current declaration and runtime behavior are unverified.".into(),
                impact,dependency:None,patch:None,promotable_to_rule:None,
            });
        }
        Ok(out)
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
