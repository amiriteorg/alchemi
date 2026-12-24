//! Closed benchmarks. Only explicit repair runs execute embedded projects in guests.
use crate::audit::{arena::packages, change::gate::arena as teams};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{Config, fingerprint};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
    time::Instant,
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Benchmark local rules against the embedded, labeled fixture corpus.
    Run {
        /// Check graph passes against labeled sites and paired controls.
        #[arg(long)]
        specialists: bool,
        /// Check native Rust test advisories against paired static controls.
        #[arg(long, conflicts_with_all = ["specialists", "repairs"])]
        rust: bool,
        /// Compare the focused-test rule to eslint-plugin-jest labels. Differences exit 1.
        #[arg(long, conflicts_with_all = ["specialists", "repairs", "rust"])]
        jest: bool,
        /// Check the rules of a team plan against two recorded team runs with seeded defects.
        #[arg(long, conflicts_with_all = ["specialists", "repairs", "rust", "jest"])]
        parts: bool,
        /// Check the rules about Rust packages in a workspace with seeded defects. Differences exit 1.
        #[arg(long, conflicts_with_all = ["specialists", "repairs", "rust", "jest", "parts"])]
        cargo: bool,
        /// Include observed rule IDs, embedded filenames and line numbers.
        #[arg(long, conflicts_with = "repairs")]
        observations: bool,
        /// Generate and replay fixes against additional cases in isolated guests.
        #[arg(long, conflicts_with = "specialists", requires_all = ["node_image", "python_image", "docker_socket"])]
        repairs: bool,
        /// Pinned local Node image for repair cases.
        #[arg(long, requires = "repairs")]
        node_image: Option<String>,
        /// Pinned local Python image for repair cases.
        #[arg(long, requires = "repairs")]
        python_image: Option<String>,
        /// Absolute path to a local Docker socket.
        #[arg(long, requires = "repairs")]
        docker_socket: Option<PathBuf>,
    },
}

const SETTINGS: &str = include_str!("../../../fixtures/arena/project.toml");
const CASES: [(&str, &str); 5] = [
    (
        "checkout/checkout.test.js",
        include_str!("../../../fixtures/checkout/checkout.test.js"),
    ),
    ("math/sum.ts", include_str!("../../../fixtures/math/sum.ts")),
    (
        "profile/avatar.tsx",
        include_str!("../../../fixtures/profile/avatar.tsx"),
    ),
    (
        "arena/policy.ts",
        include_str!("../../../fixtures/arena/policy.ts.txt"),
    ),
    (
        "arena/control.tsx",
        include_str!("../../../fixtures/arena/control.tsx.txt"),
    ),
];
const RUNS: usize = 21;
const FOCUS: &str = "alchemi.quality.focused-test";

#[derive(Clone, Debug, Serialize, Deserialize, Ord, PartialOrd, Eq, PartialEq)]
pub(crate) struct Hit {
    pub file: String,
    pub rule: String,
    pub line: usize,
}

// Expected locations are independent of rule definitions and parser output.
fn expected() -> Vec<Hit> {
    [
        ("checkout/checkout.test.js", "quality.focused-test", 1),
        ("math/sum.ts", "quality.debugger", 3),
        ("profile/avatar.tsx", "accessibility.img-alt", 3),
        ("arena/policy.ts", "security.dynamic-html", 2),
        ("arena/policy.ts", "security.dynamic-html", 3),
        ("arena/policy.ts", "security.dynamic-code", 4),
        ("arena/policy.ts", "security.dynamic-code", 5),
        ("arena/policy.ts", "security.credential-literal", 6),
        ("arena/policy.ts", "security.credential-literal", 7),
        ("arena/policy.ts", "security.legacy-digest", 8),
        ("arena/policy.ts", "security.legacy-digest", 9),
        ("arena/policy.ts", "security.route-guard", 10),
        ("arena/policy.ts", "security.route-guard", 11),
    ]
    .into_iter()
    .map(|(file, rule, line)| Hit {
        file: file.to_owned(),
        rule: format!("alchemi.{rule}"),
        line,
    })
    .collect()
}

fn measure(config: &Config, cases: &[(&str, &str)], only_rule: Option<&str>) -> Result<Vec<Hit>> {
    let mut syntax = WebSyntax::default();
    let mut hits = vec![];
    for &(file, source) in cases {
        for item in syntax.analyze(file, source, config)? {
            // The upstream suite labels focused tests only.
            if only_rule.is_some_and(|rule| item.rule_id != rule) {
                continue;
            }
            hits.push(Hit {
                file: item.location.file,
                rule: item.rule_id,
                line: item.location.start_line,
            });
        }
    }
    hits.sort();
    Ok(hits)
}

/// A text archive has each file below a line with its path.
pub(crate) fn unpack(text: &str) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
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

#[derive(Default)]
struct Counts {
    matched: usize,
    extra: usize,
    missed: usize,
}

impl Counts {
    fn metrics(&self) -> Value {
        let ratio = |total: usize| (total != 0).then(|| self.matched as f64 / total as f64);
        json!({"matched":self.matched,"falsePositives":self.extra,"falseNegatives":self.missed,
               "precision":ratio(self.matched+self.extra),"recall":ratio(self.matched+self.missed)})
    }
}

// Consume each expected hit at most once. Duplicates count as extra reports.
fn score(mut remaining: Vec<Hit>, observed: Vec<Hit>) -> (Counts, Value, Vec<Value>) {
    let mut overall = Counts::default();
    let mut rules = BTreeMap::<String, Counts>::new();
    let mut differences = vec![];
    for item in observed {
        let rule = rules.entry(item.rule.clone()).or_default();
        if let Some(position) = remaining.iter().position(|label| *label == item) {
            remaining.swap_remove(position);
            overall.matched += 1;
            rule.matched += 1;
        } else {
            overall.extra += 1;
            rule.extra += 1;
            differences.push(json!({"unexpected":item}));
        }
    }
    for item in remaining {
        overall.missed += 1;
        rules.entry(item.rule.clone()).or_default().missed += 1;
        differences.push(json!({"missing":item}));
    }
    let rules = rules
        .iter()
        .map(|(key, value)| (key, value.metrics()))
        .collect::<BTreeMap<_, _>>();
    (overall, json!(rules), differences)
}

const RUST: &[(&str, &str)] = &[
    (
        "guards.rs",
        include_str!("../../../fixtures/arena/guards.rs.txt"),
    ),
    (
        "readings.rs",
        include_str!("../../../fixtures/arena/readings.rs.txt"),
    ),
];

fn measure_rust() -> Result<Vec<Hit>> {
    let mut indexer = alchemi_adapters::index::Indexer::default();
    let mut hits = vec![];
    for &(file, source) in RUST {
        for issue in indexer.review_rust(file, source)?.issues {
            hits.push(Hit {
                file: issue.file,
                rule: issue.rule,
                line: issue.line,
            });
        }
    }
    hits.sort();
    Ok(hits)
}

const GRAPH: &[(&str, &str)] = &[
    (
        "prices.py",
        include_str!("../../../fixtures/specialists/prices.py"),
    ),
    (
        "routes.js",
        include_str!("../../../fixtures/specialists/routes.js"),
    ),
    (
        "app.ts",
        include_str!("../../../fixtures/specialists/app.ts"),
    ),
    (
        "logic.ts",
        include_str!("../../../fixtures/specialists/logic.ts"),
    ),
    (
        "View.swift",
        include_str!("../../../fixtures/specialists/View.swift"),
    ),
    (
        "Worker.swift",
        include_str!("../../../fixtures/specialists/Worker.swift"),
    ),
];

pub fn run(command: Command) -> Result<ExitCode> {
    let Command::Run {
        specialists,
        rust,
        jest,
        parts,
        cargo,
        observations,
        repairs,
        node_image,
        python_image,
        docker_socket,
    } = command;
    if repairs {
        let (Some(node), Some(python), Some(socket)) = (node_image, python_image, docker_socket)
        else {
            anyhow::bail!("repair benchmark requires pinned images and a local socket");
        };
        return crate::audit::arena::run(node, python, socket);
    }
    let config = crate::sources::parse_config(SETTINGS)?;
    let runs = if parts { teams::load()? } else { vec![] };
    let delivered: Vec<_> = runs.iter().flat_map(teams::Run::delivered).collect();
    let planted = if cargo { packages::load()? } else { vec![] };
    let jest_rows: Vec<(String, String, Vec<usize>)>;
    let list: Vec<(&str, &str)>;
    let (corpus, cases, labels) = if parts {
        // Lines count once, although each gate that builds on them reads them.
        let files = delivered.iter();
        list = files.map(|(file, text)| (&**file, &**text)).collect();
        let labels = runs.iter().flat_map(|run| run.expected.clone());
        ("team-runs-v1", list.as_slice(), labels.collect())
    } else if cargo {
        // Lines count once, although each defect has a workspace of its own.
        let sources = planted[0].files.iter();
        let sources = sources.filter(|(file, _)| file.ends_with(".rs"));
        list = sources.map(|(file, text)| (&**file, &**text)).collect();
        let labels = planted.iter().flat_map(|case| case.expected.clone());
        ("cargo-seed-v1", list.as_slice(), labels.collect())
    } else if jest {
        // Each upstream snippet is a separate file, including repeated examples.
        jest_rows = serde_json::from_str(include_str!("../../../fixtures/arena/jest/cases.json"))?;
        let mut labels = Vec::new();
        list = jest_rows
            .iter()
            .map(|(file, source, lines)| {
                labels.extend(lines.iter().map(|&line| Hit {
                    file: file.clone(),
                    rule: FOCUS.into(),
                    line,
                }));
                (file.as_str(), source.as_str())
            })
            .collect();
        ("jest-focus-v1", list.as_slice(), labels)
    } else if rust {
        let labels = [
            ("guards.rs", "testing.early-success", 3),
            ("guards.rs", "testing.early-success", 12),
            ("guards.rs", "testing.early-success", 21),
            ("readings.rs", "testing.zero-fallback", 5),
            ("readings.rs", "testing.zero-fallback", 13),
        ]
        .into_iter()
        .map(|(file, rule, line)| Hit {
            file: file.into(),
            rule: rule.into(),
            line,
        })
        .collect();
        ("rust-tests-v1", RUST, labels)
    } else if specialists {
        let labels = [
            ("app.ts", "loop-io", 3),
            ("app.ts", "forwarding-chain", 6),
            ("app.ts", "route-guard", 9),
            ("View.swift", "main-actor-sleep", 3),
            ("Worker.swift", "main-actor-sleep", 13),
            ("prices.py", "loop-io", 6),
            ("prices.py", "forwarding-chain", 12),
            ("routes.js", "route-guard", 2),
        ]
        .into_iter()
        .map(|(file, rule, line)| Hit {
            file: file.into(),
            rule: format!("alchemi.graph.{rule}"),
            line,
        })
        .collect();
        ("specialists-v1", GRAPH, labels)
    } else {
        ("web-seed-v1", &CASES[..], expected())
    };
    let texts: Vec<_> = if parts {
        teams::texts().collect()
    } else if cargo {
        packages::TEXTS.into()
    } else {
        cases.iter().map(|&(name, source)| [name, source]).collect()
    };
    let id = fingerprint(
        [
            if rust || parts || cargo {
                corpus
            } else {
                SETTINGS
            },
            &serde_json::to_string(&labels)?,
        ]
        .into_iter()
        .chain(texts.into_iter().flatten()),
    );
    let lines = cases
        .iter()
        .map(|(_, source)| source.lines().count())
        .sum::<usize>();
    let input = cases
        .iter()
        .map(|&(file, text)| (file.to_owned(), text.to_owned()))
        .collect();
    let run_pass = || -> Result<Vec<Hit>> {
        if rust {
            return measure_rust();
        }
        if parts || cargo {
            let runs = runs.iter().map(teams::Run::replay);
            let hits = runs.chain(planted.iter().map(packages::Case::review));
            let mut hits = hits.collect::<Result<Vec<_>>>()?.concat();
            hits.sort();
            return Ok(hits);
        }
        if !specialists {
            return measure(&config, cases, jest.then_some(FOCUS));
        }
        let mut hits: Vec<_> = crate::inspect::analyze(&input, &config, &Default::default(), None)?
            .into_iter()
            .map(|r| Hit {
                file: r.finding.location.file,
                rule: r.finding.rule_id,
                line: r.finding.location.start_line,
            })
            .collect();
        hits.sort();
        Ok(hits)
    };
    let reference = run_pass()?;
    let mut elapsed = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        let hits = run_pass()?;
        elapsed.push(start.elapsed().as_micros());
        ensure!(hits == reference, "benchmark findings changed across runs");
    }
    elapsed.sort_unstable();
    let percentile = |p: usize| elapsed[(RUNS * p).div_ceil(100) - 1];
    let (counts, rules, differences) = score(labels, reference.clone());
    let mut output = json!({
        "version":1,"toolVersion":env!("CARGO_PKG_VERSION"),"corpus":corpus,"corpusId":id,
        "host":{"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
            "parallelism":std::thread::available_parallelism().ok().map(|n|n.get())},
        "files":cases.len(),"lines":lines,"summary":counts.metrics(),"rules":rules,
        "falsePositivesPerKloc":1000.0*counts.extra as f64/lines as f64,
        "latencyUs":{"runs":RUNS,"p50":percentile(50),"p95":percentile(95)},
        "differences":differences
    });
    if jest {
        output["attribution"] = json!({
            "source": "https://github.com/jest-community/eslint-plugin-jest/blob/0206a8aaa1f8bc31a5bec051cb6c51d043637566/src/rules/__tests__/no-focused-tests.test.ts",
            "license": include_str!("../../../fixtures/arena/jest/LICENSE")
        });
    }
    if observations {
        output["observations"] = json!(reference);
    }
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &output)?;
    writeln!(stdout)?;
    Ok(if differences.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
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
    fn unrelated_reports_do_not_count_against_single_rule_labels() {
        let cases = [("check.test.js", "debugger; test.only()")];
        let config = crate::sources::parse_config(SETTINGS).unwrap();
        assert_eq!(measure(&config, &cases, None).unwrap().len(), 2);
        let focused = measure(&config, &cases, Some(FOCUS)).unwrap();
        assert_eq!(focused.len(), 1);
        assert_eq!(focused[0].rule, FOCUS);
    }

    #[test]
    fn duplicates_wrong_lines_and_wrong_rules_are_never_matches() {
        let labels = expected();
        let mut observed = labels.clone();
        observed[0].line += 1;
        observed[1].rule = "other".into();
        observed.push(observed[2].clone());
        let (counts, rules, differences) = score(labels, observed);
        assert_eq!((counts.matched, counts.missed, counts.extra), (11, 2, 3));
        assert_eq!(differences.len(), 5);
        assert_eq!(rules["other"]["precision"], 0.0);
        assert_eq!(rules["other"]["recall"], Value::Null);
        assert_eq!(rules["alchemi.quality.debugger"]["precision"], Value::Null);
        assert_eq!(rules["alchemi.accessibility.img-alt"]["precision"], 0.5);
    }
}
