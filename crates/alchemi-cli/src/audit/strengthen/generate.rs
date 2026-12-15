//! Build a native snapshot assertion only from an independently checked observation.
use super::super::{api, challenge::Experiment, edits, execute, spec::Contract};
use alchemi_core::{
    api::{Expected, Scenario},
    audit::{Case, Runtime},
    challenge::Report,
    fingerprint,
    strengthen::{Test, digest},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

enum Subject<'a> {
    Function(&'a Case<Value>),
    Http(&'a Scenario<Value>),
}

pub struct Plan<'a> {
    subject: Subject<'a>,
    keys: Vec<String>,
}

pub struct Candidate {
    pub caption: String,
    pub evidence: Test,
    pub source: String,
    pub inverted: String,
}

// Prefer a single scenario accounting for several changes. Keep contract order for ties.
pub fn select<'a>(spec: &'a Contract, before: &Report) -> Option<Vec<Plan<'a>>> {
    let mut plans = vec![];
    for req in &spec.requirements {
        for (i, c) in req.cases.iter().enumerate() {
            if c.scaling.is_none() && edits::eligible(&c.module) {
                plans.push(Plan {
                    subject: Subject::Function(c),
                    keys: {
                        let key = format!("{} case {}", req.id, i + 1);
                        if c.preserve_args {
                            vec![format!("{key} inputs"), key]
                        } else {
                            vec![key]
                        }
                    },
                });
            }
        }
        for (i, s) in req.api.iter().enumerate() {
            // Snapshot assertions must never freeze a response allowed to vary.
            if edits::eligible(&s.module)
                && !s
                    .steps
                    .iter()
                    .any(|step| matches!(step.expect, Expected::Schema { json: None, .. }))
            {
                let keys = (0..s.steps.len())
                    .map(|j| alchemi_core::api::key(&req.id, i, j))
                    .collect();
                plans.push(Plan {
                    subject: Subject::Http(s),
                    keys,
                });
            }
        }
    }
    let mut pending: Vec<_> = before
        .trials
        .iter()
        .filter(|t| !t.witnesses.is_empty())
        .collect();
    let mut selected = vec![];
    while !pending.is_empty() {
        let covers =
            |keys: &[String], witnesses: &[String]| keys.iter().any(|k| witnesses.contains(k));
        let (index, count) = plans
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    i,
                    pending
                        .iter()
                        .filter(|t| covers(&p.keys, &t.witnesses))
                        .count(),
                )
            })
            .rev()
            .max_by_key(|(_, n)| *n)?;
        if count == 0 || selected.len() >= edits::MAX_FILES {
            return None;
        }
        let mut plan = plans.remove(index);
        plan.keys
            .retain(|k| before.trials.iter().any(|t| t.witnesses.contains(k)));
        pending.retain(|t| !covers(&plan.keys, &t.witnesses));
        selected.push(plan);
    }
    Some(selected)
}

impl Subject<'_> {
    fn inputs(&self) -> (&str, &str, Value) {
        match self {
            Self::Function(c) => (&c.module, &c.export, json!(c.args)),
            Self::Http(s) => (&s.module, &s.export, Value::Array(api::inputs(s))),
        }
    }

    fn accepts(&self, observed: &Value) -> bool {
        let matches = |c: &Case<Value>, value: &Value| match &c.expect {
            Some(expected) => execute::matches_value(value, expected),
            None => c.expect_error.is_some_and(|e| value == e.label()),
        };
        match self {
            Self::Function(c) if c.preserve_args || c.expect_error.is_some() => {
                observed.as_array().is_some_and(|pair| {
                    pair.len() == 2
                        && matches(c, &pair[0])
                        && (!c.preserve_args || execute::matches_value(&pair[1], &json!(c.args)))
                })
            }
            Self::Function(c) => matches(c, observed),
            Self::Http(s) => observed.as_array().is_some_and(|rows| {
                rows.len() == s.steps.len()
                    && rows.iter().zip(&s.steps).all(|(row, step)| {
                        let Some(cells) = row.as_array() else {
                            return false;
                        };
                        cells.len() == 3
                            && cells[0] == step.expect.code()
                            && match &step.expect {
                                Expected::Schema { schema, json, .. } => {
                                    cells[1] == "json"
                                        && json
                                            .as_ref()
                                            .is_some_and(|v| execute::matches_value(&cells[2], v))
                                        && alchemi_adapters::schema::check(schema, &cells[2])
                                            .is_ok()
                                }
                                Expected::Json { json, .. } => {
                                    cells[1] == "json" && execute::matches_value(&cells[2], json)
                                }
                                Expected::Empty { .. } => cells[1] == "empty" && cells[2].is_null(),
                            }
                    })
            }),
        }
    }

    fn program(&self, runtime: Runtime) -> Result<String> {
        let (module, export, inputs) = self.inputs();
        ensure!(edits::eligible(module), "unsupported example module");
        // Interpolate data only as quoted strings. Never use contract text as source.
        let args = quoted(&inputs.to_string());
        let key = quoted(export);
        Ok(match runtime {
            Runtime::Node => {
                let source = quoted(&format!("./{module}"));
                let observe = match self {
                    Self::Function(c) if c.expect_error.is_some() => &include_str!("reject.mjs.in")
                        .replace("@INPUTS@", if c.preserve_args { "args" } else { "null" }),
                    Self::Function(c) if c.preserve_args => {
                        "const observe = async (target, args) => [await target(...args), args];\n"
                    }
                    Self::Function(_) => "const observe = (target, args) => target(...args);\n",
                    Self::Http(_) => include_str!("http.mjs"),
                };
                let record = include_str!("record.mjs");
                format!(
                    "import assert from \"node:assert/strict\";\nimport {{ createHash }} from \"node:crypto\";\nimport test from \"node:test\";\n{observe}\nconst source = {source};\nconst key = {key};\nconst input = JSON.parse({args});\n\n{record}"
                )
            }
            Runtime::Python => {
                let stem = module
                    .strip_suffix(".py")
                    .context("invalid Python module")?;
                ensure!(!stem.contains('.'), "unsupported Python module path");
                let source = quoted(&stem.replace('/', "."));
                let observe = match self {
                    Self::Function(c) if c.expect_error.is_some() => &include_str!("reject.py.in")
                        .replace("@INPUTS@", if c.preserve_args { "args" } else { "None" }),
                    Self::Function(c) if c.preserve_args => {
                        "\n\nasync def observe(target, args):\n    value = target(*args)\n    if inspect.isawaitable(value):\n        value = await value\n    return [value, args]\n"
                    }
                    Self::Function(_) => {
                        "\n\ndef observe(target, args):\n    return target(*args)\n"
                    }
                    Self::Http(_) => include_str!("http.py"),
                };
                let record = include_str!("record.py");
                format!(
                    "import hashlib\nimport importlib\nimport inspect\nimport json\nimport unittest\n{observe}\n\nsource = {source}\nkey = {key}\ninputs = json.loads({args})\n\n\n{record}"
                )
            }
        })
    }
}

fn quoted(value: &str) -> String {
    Value::String(value.to_owned())
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

// Do not send expected results into the recorder. Compare its JSON on the host.
fn record(
    experiment: &Experiment,
    file: &str,
    program: &str,
    subject: &Subject<'_>,
) -> Result<String> {
    let project = &experiment.project;
    let runner = project.runner.as_ref().context("missing runner")?;
    let mut base = experiment.original.clone();
    ensure!(
        base.insert(file.into(), program.into()).is_none(),
        "generated file already exists"
    );
    let files = execute::runtime_files(&project.spec, &base)?;
    let data = json!({"module":file,"export":"record","files":files,"args":[],"samples":1});
    let bytes = match subject {
        Subject::Function(_) => execute::Call::new(&project.spec, data)?.run(runner)?,
        Subject::Http(_) => runner.example(project.spec.runtime, &data.to_string())?,
    }
    .context("cannot record regression example")?;
    experiment.check_fresh()?;
    recorded_digest(&bytes, subject)
}

fn recorded_digest(bytes: &[u8], subject: &Subject<'_>) -> Result<String> {
    let result: execute::Reply = serde_json::from_slice(bytes)
        .ok()
        .context("invalid recording")?;
    ensure!(result.valid(1, None), "invalid recorder samples");
    let encoded = result.values[0]
        .as_str()
        .context("invalid recorded value")?;
    let observed: Value = serde_json::from_str(encoded)
        .ok()
        .context("invalid recorded JSON")?;
    ensure!(
        subject.accepts(&observed),
        "recorded behavior differs from acceptance criteria"
    );
    Ok(digest(encoded))
}

fn native_test(runtime: Runtime, program: &str, caption: &str, hash: &str, invert: bool) -> String {
    let caption = quoted(caption);
    match runtime {
        Runtime::Node => {
            let check = if invert { "notEqual" } else { "equal" };
            format!(
                "{program}\ntest({caption}, async () => {{\n  const actual = createHash(\"sha256\").update(await record()).digest(\"hex\");\n  assert.{check}(actual, \"{hash}\", \"JSON output changed. Review the documented behavior.\");\n}});\n"
            )
        }
        Runtime::Python => {
            let check = if invert {
                "assertNotEqual"
            } else {
                "assertEqual"
            };
            format!(
                "{program}\n\nclass Regression(unittest.IsolatedAsyncioTestCase):\n    async def test_observed_output(self):\n        {caption}\n        actual = hashlib.sha256((await record()).encode()).hexdigest()\n        self.{check}(actual, \"{hash}\", \"JSON output changed. Review the documented behavior.\")\n"
            )
        }
    }
}

// A committed selection can stage a strict subset of the Python tree.
// The recorder must see exactly those files, never extra checkout sources.
pub(in crate::audit) fn selected_candidate(
    spec: &Contract,
    case: &Case<Value>,
    files: std::collections::BTreeMap<&str, &str>,
    runner: &crate::sandbox::Runner,
    directory: Option<&str>,
) -> Result<Candidate> {
    let subject = Subject::Function(case);
    let program = subject.program(Runtime::Python)?;
    let id = fingerprint(["regression/v1", &program]);
    let file = format!("test_alchemi_{}.py", &id[..16]);
    let file = match directory {
        Some(dir) => format!("{dir}/{file}"),
        None => file,
    };
    let mut scoped = files;
    ensure!(
        scoped.insert(&file, &program).is_none(),
        "generated file already exists"
    );
    execute::bounded_inputs(&scoped)?;
    let data = json!({"module":file,"export":"record","files":scoped,"args":[],"samples":1});
    let bytes = execute::Call::new(spec, data)?
        .run(runner)?
        .context("cannot record regression example")?;
    let hash = recorded_digest(&bytes, &subject)?;
    let caption = "Regression for a missed contract example".to_string();
    let test = |invert| native_test(Runtime::Python, &program, &caption, &hash, invert);
    Ok(Candidate {
        source: test(false),
        inverted: test(true),
        caption,
        evidence: Test {
            file,
            witnesses: vec![],
            controls: vec![],
        },
    })
}

pub fn generate(experiment: &Experiment, plans: Vec<Plan>) -> Result<Vec<Candidate>> {
    let runtime = experiment.project.spec.runtime;
    let mut candidates = vec![];
    let mut names = BTreeSet::new();
    for plan in plans {
        let program = plan.subject.program(runtime)?;
        let id = fingerprint(["regression/v1", &program]);
        let name = &id[..16];
        let file = match runtime {
            Runtime::Node => format!("alchemi_{name}.test.mjs"),
            Runtime::Python => format!("test_alchemi_{name}.py"),
        };
        ensure!(names.insert(file.clone()), "duplicate generated test");
        super::vacant(&experiment.project.root, &file)?;
        let hash = record(experiment, &file, &program, &plan.subject)?;
        let caption = format!("Regression: {}", plan.keys[0]);
        let test = |invert| native_test(runtime, &program, &caption, &hash, invert);
        candidates.push(Candidate {
            source: test(false),
            inverted: test(true),
            caption,
            evidence: Test {
                file,
                witnesses: plan.keys,
                controls: vec![],
            },
        });
    }
    Ok(candidates)
}
