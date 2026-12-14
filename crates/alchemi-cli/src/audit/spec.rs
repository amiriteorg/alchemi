use crate::sources;
use alchemi_core::audit::{Checklist, ExampleBlock, Examples, Requirement, Runtime, Spec};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub type Contract = Spec<Value>;

pub struct Loaded {
    pub spec: Contract,
    pub contract: &'static str,
    pub checklist: Option<Checklist>,
    pub examples: Option<Examples>,
    pub openapi: Option<alchemi_core::api::OpenApi>,
}

#[derive(Clone, Default, clap::Args)]
pub(super) struct Markdown {
    /// Check literal calls in JavaScript, TypeScript or Python Markdown fences.
    #[arg(long)]
    pub examples: Option<PathBuf>,
    /// Require feature bullets in README.md (or --examples FILE) and check their indented examples.
    #[arg(long)]
    pub promises: bool,
}

#[derive(Clone, Default, clap::Args)]
pub(super) struct Documents {
    #[command(flatten)]
    pub markdown: Markdown,
    /// Replay documented examples from a local OpenAPI 3.0/3.1 JSON file.
    #[arg(long, requires = "handler")]
    pub openapi: Option<PathBuf>,
    /// Local Node HTTP or Python WSGI export for OpenAPI examples.
    #[arg(long, requires = "openapi", value_name = "MODULE:EXPORT")]
    pub handler: Option<String>,
}

pub fn load(
    root: &Path,
    spec: Option<&Path>,
    brief: Option<&Path>,
    checklist: Option<&Path>,
    documents: &Documents,
    draft: bool,
) -> Result<Loaded> {
    load_checked(root, spec, brief, checklist, documents, draft, None)
}

pub(super) fn load_checked(
    root: &Path,
    spec: Option<&Path>,
    brief: Option<&Path>,
    checklist: Option<&Path>,
    documents: &Documents,
    draft: bool,
    contract_sha256: Option<&str>,
) -> Result<Loaded> {
    ensure!(
        contract_sha256.is_none() || spec.is_some(),
        "missing pinned contract"
    );
    let readme = root.join("README.md");
    let examples = documents
        .markdown
        .examples
        .as_deref()
        .or(documents.markdown.promises.then_some(readme.as_path()));
    super::validate_spec_path(root, checklist)?;
    super::validate_spec_path(root, examples)?;
    super::validate_spec_path(root, documents.openapi.as_deref())?;
    let default = root.join("alchemi.audit.json");
    let selected = match spec {
        None if !draft && brief.is_none() && default.try_exists()? => Some(default.as_path()),
        other => other,
    };
    let (mut contract, origin) = if let Some(path) = selected {
        let raw = sources::read(path).context("cannot read audit contract")?;
        if let Some(sha) = contract_sha256 {
            ensure!(
                alchemi_core::strengthen::digest(&raw) == sha,
                "contract changed during load"
            );
        }
        // Preserve the typed parser's source coordinates, but refuse duplicate
        // keys in free-form values (including schema predicates and examples).
        alchemi_adapters::openapi::unique_json(&raw).map_err(|e| {
            anyhow::anyhow!(
                "invalid audit contract at line {}, column {}",
                e.line(),
                e.column()
            )
        })?;
        let contract = serde_json::from_str(&raw).map_err(|e| {
            anyhow::anyhow!(
                "invalid audit contract at line {}, column {}",
                e.line(),
                e.column()
            )
        })?;
        (
            contract,
            if spec.is_some() {
                "external"
            } else {
                "repository"
            },
        )
    } else if checklist.is_some() {
        (extract(""), "checklist")
    } else if examples.is_some() {
        (extract(""), "examples")
    } else if documents.openapi.is_some() && brief.is_none() {
        (extract(""), "openapi")
    } else {
        let text = if brief.is_some() || readme.try_exists()? {
            sources::read(brief.unwrap_or(&readme)).context("cannot read project brief")?
        } else {
            String::new()
        };
        (extract(&text), "draft")
    };
    validate(&contract)?;
    super::table::expand(&mut contract)?;
    super::invariant::expand(&mut contract)?;
    validate(&contract)?;
    let trace = if let Some(path) = checklist {
        let text = sources::read(path).context("cannot read checklist")?;
        let trace = super::checklist::merge(&mut contract, &text, origin == "checklist")?;
        validate(&contract)?;
        Some(trace)
    } else {
        None
    };
    let examples = examples
        .map(|path| {
            let text = sources::read(path).context("cannot read Markdown examples")?;
            let infer = origin == "examples"
                || (origin == "checklist"
                    && contract.requirements.iter().all(|r| r.cases.is_empty()));
            merge_examples(&mut contract, &text, infer, documents.markdown.promises)
        })
        .transpose()?;
    let openapi = if let Some(path) = &documents.openapi {
        let (module, export) = documents
            .handler
            .as_deref()
            .and_then(|v| v.split_once(':'))
            .context("expected --handler MODULE:EXPORT")?;
        if origin == "openapi"
            || (matches!(origin, "examples" | "checklist" | "draft")
                && contract.requirements.iter().all(|r| r.cases.is_empty()))
        {
            contract.runtime = if module.ends_with(".py") {
                Runtime::Python
            } else {
                Runtime::Node
            };
        }
        validate_target(contract.runtime, module, export)?;
        let text = sources::read(path).context("cannot read OpenAPI document")?;
        let (trace, requirements) = alchemi_adapters::openapi::document(&text, module, export)?;
        contract.requirements.extend(requirements);
        Some(trace)
    } else {
        None
    };
    validate(&contract)?;
    if !contract.node_imports.is_empty() {
        let path = spec.context("nodeImports requires an external --spec")?;
        ensure!(
            path.is_absolute() && !path.canonicalize()?.starts_with(root),
            "keep nodeImports in an absolute --spec outside the project"
        );
        ensure!(
            contract.requirements.iter().any(|r| !r.cases.is_empty()),
            "nodeImports requires function cases"
        );
    }
    super::table::check_conflicts(&contract)?;
    Ok(Loaded {
        spec: contract,
        contract: origin,
        checklist: trace,
        examples,
        openapi,
    })
}

fn merge_examples(
    contract: &mut Contract,
    text: &str,
    infer: bool,
    promises: bool,
) -> Result<Examples> {
    let docs = alchemi_adapters::examples::document(text, promises)?;
    if infer
        && let Some(runtime) = docs
            .iter()
            .find_map(|e| e.block.as_ref().map(|b| b.runtime))
    {
        contract.runtime = runtime;
    }
    let mut entries = Vec::new();
    for doc in docs {
        let promise_line = doc.promise.map(|(n, _)| n);
        let line = doc
            .block
            .as_ref()
            .map(|b| b.line)
            .or(promise_line)
            .context("empty documentation entry")?;
        if let Some(block) = &doc.block {
            ensure!(
                block.runtime == contract.runtime,
                "example runtime differs at line {line}. Use one runtime per audit"
            );
        }
        let id = match promise_line {
            Some(n) => format!("PROMISE-L{n}"),
            None => format!("DOC-L{line}"),
        };
        let mut entry = ExampleBlock {
            promise_line,
            line,
            requirement_id: id.clone(),
            example_lines: vec![],
            unsupported_line: None,
        };
        let (title, cases) = match doc.block.map(|b| b.cases) {
            None => (String::new(), vec![]),
            Some(Ok(items)) => {
                let (_, first) = items.first().context("missing documentation example")?;
                let title = if items.iter().any(|(_, c)| c.expect_error.is_some()) {
                    format!("{} handles the documented inputs", first.export)
                } else {
                    format!("{} returns the documented results", first.export)
                };
                let (lines, cases) = items.into_iter().unzip();
                entry.example_lines = lines;
                (title, cases)
            }
            Some(Err(n)) => {
                entry.unsupported_line = Some(n);
                (
                    format!(
                        "Unsupported example on line {n}. Use one local import and literal calls with expected results."
                    ),
                    vec![],
                )
            }
        };
        let title = doc.promise.map_or(title, |(_, title)| title.to_owned());
        entries.push(entry);
        contract.requirements.push(Requirement {
            id,
            title,
            cases,
            api: vec![],
            table: None,
            invariants: vec![],
            generated: vec![],
            journeys: vec![],
        });
    }
    Ok(Examples {
        id: alchemi_core::fingerprint([
            if promises {
                "promises-v1"
            } else {
                "examples-v1"
            },
            text,
        ]),
        entries,
    })
}

fn extract(text: &str) -> Contract {
    let mut requirements = vec![];
    let mut section = false;
    let mut fence = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            let marker = &line[..3];
            if fence == Some(marker) {
                fence = None;
            } else if fence.is_none() {
                fence = Some(marker);
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if line.starts_with('#') {
            section = alchemi_adapters::examples::feature_heading(line.trim_start_matches('#'));
            continue;
        }
        if !section || !["- ", "* ", "+ "].iter().any(|p| line.starts_with(p)) {
            continue;
        }
        let bullet = line[2..].trim();
        let title = ["[x] ", "[X] ", "[ ] "]
            .iter()
            .find_map(|p| bullet.strip_prefix(p))
            .unwrap_or(bullet)
            .trim();
        if !title.is_empty() {
            requirements.push(Requirement {
                id: format!("REQ-{:03}", requirements.len() + 1),
                title: title.into(),
                cases: vec![],
                table: None,
                invariants: vec![],
                generated: vec![],
                journeys: vec![],
                api: vec![],
            });
        }
    }
    Spec {
        version: 1,
        runtime: Runtime::Node,
        python_tests: None,
        node_tests: None,
        node_imports: Default::default(),
        requirements,
        budgets: Default::default(),
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn valid_node_import(name: &str, path: &str) -> bool {
    let component = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s != "node_modules"
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.".contains(&c))
    };
    name.len() <= 214
        && name
            .strip_prefix('@')
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(scope, package)| component(scope) && component(package))
        && path.len() <= 512
        && sources::valid_relative_path(path)
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@_./-".contains(&c))
        && !path.split('/').any(|p| {
            p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "coverage")
        })
        && [".ts", ".mts", ".cts", ".js", ".mjs", ".cjs"]
            .iter()
            .any(|ext| path.ends_with(ext))
        && ![".d.ts", ".d.mts", ".d.cts"]
            .iter()
            .any(|ext| path.ends_with(ext))
}

pub(super) fn validate(contract: &Contract) -> Result<()> {
    ensure!(
        contract.node_imports.is_empty()
            || (contract.runtime == Runtime::Node
                && contract.node_imports.len() <= 32
                && contract
                    .node_imports
                    .iter()
                    .all(|(name, path)| valid_node_import(name, path))),
        "nodeImports requires up to 32 scoped Node packages mapped to source files"
    );
    ensure!(
        contract.python_tests.is_none() || contract.runtime == Runtime::Python,
        "pythonTests requires the Python runtime"
    );
    if let Some(policy) = contract.node_tests {
        ensure!(
            contract.runtime == Runtime::Node,
            "nodeTests requires the Node runtime"
        );
        ensure!(
            (1..=10000).contains(&policy.min_tests),
            "nodeTests requires minTests from 1 to 10000"
        );
    }
    ensure!(contract.version == 1, "unsupported audit contract version");
    ensure!(
        contract.requirements.len() <= 100,
        "limit of 100 requirements exceeded"
    );
    ensure!(
        contract.budgets.max_function_lines != Some(0)
            && contract.budgets.max_module_bytes != Some(0),
        "budgets must be positive"
    );
    let mut ids = HashSet::new();
    let mut count = 0;
    let mut sweeps = 0;
    for req in &contract.requirements {
        ensure!(
            valid_id(&req.id) && ids.insert(&req.id),
            "invalid or duplicate requirement ID"
        );
        ensure!(
            !req.title.trim().is_empty()
                && req.title.len() <= 1024
                && !req.title.chars().any(char::is_control),
            "invalid requirement title"
        );
        for scenario in &req.api {
            validate_target(contract.runtime, &scenario.module, &scenario.export)?;
            super::api::validate(scenario)?;
            count += scenario.steps.len();
            ensure!(count <= 32, "limit of 32 execution slots exceeded");
        }
        for journey in &req.journeys {
            count += 1 + usize::from(journey.changes());
            ensure!(
                count <= 32,
                "limit of 32 case, journey and scaling runs exceeded"
            );
            ensure!(
                contract.runtime == Runtime::Node,
                "browser journeys require the Node runtime"
            );
            validate_journey(journey)?;
        }
        for case in &req.cases {
            ensure!(
                case.expect.is_some() != case.expect_error.is_some(),
                "provide exactly one of expect or expectError"
            );
            if let Some(error) = case.expect_error {
                ensure!(
                    error.supported(contract.runtime),
                    "unsupported error class for this runtime"
                );
                ensure!(
                    case.max_median_ms.is_none() && case.scaling.is_none(),
                    "error cases cannot set timing or scaling budgets"
                );
            }
            count += 1;
            if case.preserve_args {
                ensure!(
                    case.args.len() <= 16
                        && case.args.iter().any(|a| a.is_array() || a.is_object()),
                    "preserveArgs requires an array or object within at most 16 arguments"
                );
            }
            if let Some(config) = &case.scaling {
                super::scaling::validate(case, config)?;
                count += alchemi_core::scaling::RUNS;
                sweeps += 1;
                ensure!(sweeps <= 4, "limit of four scaling cases exceeded");
            }
            ensure!(count <= 32, "limit of 32 cases exceeded");
            validate_target(contract.runtime, &case.module, &case.export)?;
            ensure!(
                case.max_median_ms.is_none_or(|v| v > 0.0 && v.is_finite()),
                "maxMedianMs must be positive"
            );
            ensure!(
                serde_json::to_vec(case)?.len() <= 16384,
                "case exceeds 16 KiB"
            );
        }
    }
    Ok(())
}

fn validate_target(runtime: Runtime, module: &str, export: &str) -> Result<()> {
    ensure!(
        sources::valid_relative_path(module) && !module.split('/').any(|p| p.starts_with('.')),
        "invalid case module"
    );
    let ext = module.rsplit('.').next().unwrap_or_default();
    ensure!(
        match runtime {
            Runtime::Node => matches!(ext, "js" | "cjs" | "mjs" | "ts" | "cts" | "mts"),
            Runtime::Python => ext == "py",
        },
        "case module must match the runtime"
    );
    ensure!(
        (1..=128).contains(&export.len())
            && export
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_$".contains(&c)),
        "invalid case export"
    );
    Ok(())
}

pub(super) fn validate_journey(journey: &alchemi_core::journey::Journey) -> Result<()> {
    use alchemi_core::journey::{Step, Target};
    let page = &journey.page;
    ensure!(
        sources::valid_relative_path(page)
            && page.ends_with(".html")
            && !page.split('/').any(|s| s.starts_with('.')),
        "expected a local HTML entry point"
    );
    ensure!(
        journey.steps.len() <= 16 && (1..=8).contains(&journey.expect.len()),
        "a journey requires 1–8 assertions and at most 16 steps"
    );
    ensure!(
        journey.max_load_ms != Some(0)
            && journey.max_lcp_ms != Some(0)
            && journey
                .max_layout_shift
                .is_none_or(|v| v.is_finite() && v >= 0.)
            && serde_json::to_vec(journey)?.len() <= 16384,
        "invalid journey budget or size"
    );
    if let Some(limits) = journey.performance {
        ensure!(
            limits != Default::default()
                && [
                    limits.max_script_ms,
                    limits.max_layout_ms,
                    limits.max_interaction_ms
                ]
                .into_iter()
                .flatten()
                .all(|n| n <= 10000)
                && (limits.max_interaction_ms.is_none()
                    || journey.steps.iter().any(|s| !matches!(s, Step::WaitFor(_)))),
            "expected browser performance limits, time limits up to 10000 ms and an action for interaction timing"
        );
    }
    let valid = |id: &str| {
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_:.".contains(&c))
    };
    let valid_name = |s: &str| {
        !s.is_empty()
            && s.len() <= 256
            && !s.chars().any(char::is_control)
            && s.split_whitespace().collect::<Vec<_>>().join(" ") == s
    };
    let valid_role = |s: &str| {
        matches!(
            s,
            "button"
                | "link"
                | "textbox"
                | "searchbox"
                | "spinbutton"
                | "combobox"
                | "checkbox"
                | "radio"
                | "switch"
                | "tab"
                | "menuitem"
                | "heading"
                | "status"
                | "alert"
                | "region"
                | "dialog"
                | "listitem"
                | "cell"
                | "row"
                | "option"
                | "progressbar"
        )
    };
    let valid_target = |t: &Target, passive: bool| match t {
        Target::Id { id } => valid(id),
        Target::Label { label } => valid_name(label),
        Target::Named { role, name } => valid_role(role) && valid_name(name),
        Target::Role { role } => passive && valid_role(role),
    };
    let mut marked = HashSet::new();
    for step in &journey.steps {
        if let Step::Fill(fill) = step {
            ensure!(
                !marked.contains(&fill.target),
                "cannot overwrite an input marked for reload"
            );
            ensure!(
                !(fill.verify_on_reload && fill.verify_on_restart),
                "restart already includes the reload check"
            );
            if step.persistence().is_some() {
                ensure!(
                    !fill.value.trim().is_empty(),
                    "reload checks require a nonempty value"
                );
                marked.insert(&fill.target);
                ensure!(marked.len() <= 4, "at most four reload checks per journey");
            }
        }
        if let Some(t) = step.target() {
            ensure!(
                valid_target(t, matches!(step, Step::WaitFor(_))),
                "invalid browser action target"
            );
        }
    }
    ensure!(
        !journey.changes() || journey.transition().is_some(),
        "a change requires a click, fill or key press"
    );
    let mut targets = HashSet::new();
    for assertion in &journey.expect {
        if let Some(from) = &assertion.from {
            ensure!(
                !from.trim().is_empty()
                    && from.len() <= 2048
                    && !from
                        .split_whitespace()
                        .eq(assertion.text.split_whitespace()),
                "a change requires two distinct visible texts"
            );
        }
        ensure!(
            valid_target(&assertion.target, true)
                && targets.insert(&assertion.target)
                && !assertion.text.trim().is_empty()
                && assertion.text.len() <= 2048,
            "invalid or duplicate visible text assertion"
        );
    }
    Ok(())
}
