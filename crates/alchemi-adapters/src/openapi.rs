//! Import explicit HTTP examples only. Server URLs and external references are never followed.
use alchemi_core::{
    api::{Expected, Method, OpenApi, Operation, Scenario, Step},
    audit::Requirement,
    fingerprint,
};
use anyhow::{Result, ensure};
mod source;

/// Reuse the same duplicate-key policy for contracts and JSON response bodies.
pub fn unique_json(text: &str) -> serde_json::Result<Value> {
    source::parse(text).map(|(value, _)| value)
}
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Object = Map<String, Value>;
type Attempt<T> = Result<T, &'static str>;
const INPUT: &str = "Supply explicit JSON or scalar parameter examples.";
const OUTPUT: &str =
    "Provide a JSON example per response, a single JSON schema response or a bodyless status.";
const PAIR: &str = "Pair distinct request and response examples by matching names.";
const PARAM: &str = "Use simple scalar path parameters or form query parameters.";
const REFERENCE: &str = "Inline the example or use a direct local component reference.";
const LIMIT: &str = "Reduce the number or size of examples in this operation.";

fn resolve<'a>(root: &'a Value, v: &'a Value, group: &str) -> Attempt<&'a Object> {
    let obj = v.as_object().ok_or(REFERENCE)?;
    let Some(reference) = obj.get("$ref") else {
        return Ok(obj);
    };
    let key = reference
        .as_str()
        .and_then(|r| r.strip_prefix(&format!("#/components/{group}/")))
        .ok_or(REFERENCE)?;
    if obj.len() != 1
        || key.is_empty()
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(REFERENCE);
    }
    root.get("components")
        .and_then(|v| v.get(group))
        .and_then(|v| v.get(key))
        .and_then(Value::as_object)
        .filter(|v| !v.contains_key("$ref"))
        .ok_or(REFERENCE)
}

// Empty key denotes a single unnamed example. A literal JSON null is a value.
type Examples<'a> = BTreeMap<&'a str, &'a Value>;
fn examples<'a>(root: &'a Value, obj: &'a Object, missing: &'static str) -> Attempt<Examples<'a>> {
    match (obj.get("example"), obj.get("examples")) {
        (Some(v), None) => Ok(BTreeMap::from([("", v)])),
        (None, Some(Value::Object(items))) if !items.is_empty() && items.len() <= 32 => {
            let mut rows = BTreeMap::new();
            for (name, item) in items {
                let example = resolve(root, item, "examples")?;
                if name.is_empty() || name.len() > 128 || example.contains_key("externalValue") {
                    return Err(missing);
                }
                rows.insert(name.as_str(), example.get("value").ok_or(missing)?);
            }
            Ok(rows)
        }
        _ => Err(missing),
    }
}

fn media<'a>(obj: &'a Object, missing: &'static str) -> Attempt<&'a Object> {
    let content = obj
        .get("content")
        .and_then(Value::as_object)
        .ok_or(missing)?;
    if content.len() != 1 {
        return Err(missing);
    }
    content
        .get("application/json")
        .and_then(Value::as_object)
        .ok_or(missing)
}

fn encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            write!(out, "%{b:02X}").unwrap()
        }
    }
    out
}

struct Parameter<'a> {
    name: &'a str,
    path: bool,
    values: Examples<'a>,
}

fn parameters<'a>(
    root: &'a Value,
    item: &'a Object,
    op: &'a Object,
) -> Attempt<Vec<Parameter<'a>>> {
    let mut params = vec![];
    let mut seen = BTreeSet::new();
    for source in [item, op] {
        let Some(list) = source.get("parameters") else {
            continue;
        };
        let list = list.as_array().ok_or(PARAM)?;
        if list.len() + params.len() > 32 {
            return Err(LIMIT);
        }
        for p in list {
            let field = resolve(root, p, "parameters")?;
            let name = field.get("name").and_then(Value::as_str).ok_or(PARAM)?;
            let path = match field.get("in").and_then(Value::as_str) {
                Some("path") if field.get("required") == Some(&Value::Bool(true)) => true,
                Some("query") => false,
                _ => return Err(PARAM),
            };
            let style = if path { "simple" } else { "form" };
            if name.is_empty()
                || name.len() > 128
                || name.contains(['{', '}'])
                || !seen.insert((name, path))
                || field.contains_key("content")
                || field.get("style").is_some_and(|s| s != style)
                || field.get("allowReserved").is_some_and(|v| v != false)
            {
                return Err(PARAM);
            }
            params.push(Parameter {
                name,
                path,
                values: examples(root, field, INPUT)?,
            });
        }
    }
    Ok(params)
}

fn select<'a>(values: &Examples<'a>, key: &str) -> Attempt<&'a Value> {
    values
        .get(key)
        .or_else(|| values.get(""))
        .copied()
        .ok_or(PAIR)
}

fn route(template: &str, params: &[Parameter], key: &str) -> Attempt<String> {
    if template.len() > 1024
        || template.starts_with("//")
        || template.contains(['?', '#', '\\'])
        || !template.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(PARAM);
    }
    let mut path = template.to_owned();
    let mut query = vec![];
    for param in params {
        let value = match select(&param.values, key)? {
            Value::String(s) if s.len() <= 1024 => s.clone(),
            v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
            _ => return Err(PARAM),
        };
        if param.path {
            let token = format!("{{{}}}", param.name);
            if !path.contains(&token) || matches!(value.as_str(), "" | "." | "..") {
                return Err(PARAM);
            }
            path = path.replace(&token, &encode(&value));
            if path.len() > 1024 {
                return Err(PARAM);
            }
        } else {
            query.push(format!("{}={}", encode(param.name), encode(&value)))
        }
    }
    if path.contains(['{', '}']) {
        return Err(PARAM);
    }
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query.join("&"))
    }
    if path.len() > 1024 {
        return Err(PARAM);
    }
    Ok(path)
}

fn operation(
    root: &Value,
    path: &str,
    item: &Object,
    label: &str,
    op: &Object,
) -> Attempt<Vec<Step<Value>>> {
    let method = match label {
        "GET" => Method::Get,
        "PUT" => Method::Put,
        "POST" => Method::Post,
        "PATCH" => Method::Patch,
        "DELETE" => Method::Delete,
        _ => return Err("Use a supported HTTP method for replay."),
    };
    if op.contains_key("$ref") {
        return Err(REFERENCE);
    }
    if op
        .get("security")
        .or_else(|| root.get("security"))
        .is_some_and(|s| !s.as_array().is_some_and(Vec::is_empty))
        || op.contains_key("callbacks")
    {
        return Err("Use a self-contained operation without authentication or callbacks.");
    }
    let params = parameters(root, item, op)?;
    let body = op
        .get("requestBody")
        .map(|v| {
            examples(
                root,
                media(resolve(root, v, "requestBodies")?, INPUT)?,
                INPUT,
            )
        })
        .transpose()?;
    if method == Method::Get && body.is_some() {
        return Err(INPUT);
    }
    let mut keys = None;
    for set in params.iter().map(|p| &p.values).chain(body.iter()) {
        if !set.contains_key("") {
            let names = set.keys().copied().collect::<Vec<_>>();
            if keys.as_ref().is_some_and(|prev| prev != &names) {
                return Err(PAIR);
            }
            keys = Some(names);
        }
    }
    let keys = keys.unwrap_or_else(|| vec![""]);
    let responses = op
        .get("responses")
        .and_then(Value::as_object)
        .ok_or(OUTPUT)?;
    let mut outputs = BTreeMap::new();
    for (code, v) in responses {
        if code.starts_with("x-") {
            continue;
        }
        let status = code
            .parse::<u16>()
            .ok()
            .filter(|n| code.len() == 3 && (200..=599).contains(n))
            .ok_or(OUTPUT)?;
        let response = resolve(root, v, "responses")?;
        if matches!(status, 204 | 205 | 304) {
            if response.contains_key("content") || responses.len() != 1 {
                return Err(OUTPUT);
            }
            for &key in &keys {
                outputs.insert(key, (status, None, None));
            }
        } else {
            let content = media(response, OUTPUT)?;
            let schema = content
                .get("schema")
                .map(|v| crate::schema::normalize(Some(root), v))
                .transpose()?;
            if let Some(rule) = &schema
                && !content.contains_key("example")
                && !content.contains_key("examples")
            {
                if responses.keys().filter(|k| !k.starts_with("x-")).count() != 1 {
                    return Err(PAIR);
                }
                for &key in &keys {
                    outputs.insert(key, (status, None, Some(rule.clone())));
                }
                continue;
            }
            for (key, value) in examples(root, content, OUTPUT)? {
                if let Some(rule) = &schema
                    && crate::schema::check(rule, value).is_err()
                {
                    return Err(crate::schema::CONFLICT);
                }
                if outputs
                    .insert(key, (status, Some(value), schema.clone()))
                    .is_some()
                {
                    return Err(PAIR);
                }
            }
        }
        if outputs.len() > 32 {
            return Err(LIMIT);
        }
    }
    if outputs.is_empty() {
        return Err(OUTPUT);
    }
    if !outputs.keys().copied().eq(keys.iter().copied()) {
        return Err(PAIR);
    }
    let mut inputs = BTreeSet::new();
    let mut steps = vec![];
    for (key, (status, value, schema)) in outputs {
        let path = route(path, &params, key)?;
        let json = body.as_ref().map(|v| select(v, key)).transpose()?;
        if json
            .into_iter()
            .chain(value)
            .any(|v| v.to_string().len() > 16384)
        {
            return Err(LIMIT);
        }
        if !inputs.insert((path.clone(), json.map(Value::to_string))) {
            return Err(PAIR);
        }
        let expect = match (schema, value) {
            (Some(schema), _) => Expected::Schema {
                status,
                schema,
                json: value.cloned(),
            },
            (None, Some(v)) => Expected::Json {
                status,
                json: v.clone(),
            },
            (None, None) => Expected::Empty {
                status,
                empty: true,
            },
        };
        steps.push(Step {
            method,
            path,
            json: json.cloned(),
            expect,
        });
    }
    Ok(steps)
}

pub fn document(
    text: &str,
    module: &str,
    export: &str,
) -> Result<(OpenApi, Vec<Requirement<Value>>)> {
    let (root, lines) = source::parse(text).map_err(|e| {
        anyhow::anyhow!(
            "invalid or duplicate OpenAPI JSON at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    ensure!(
        root.get("openapi")
            .and_then(Value::as_str)
            .is_some_and(|v| {
                let Some(patch) = v.strip_prefix("3.0.").or_else(|| v.strip_prefix("3.1.")) else {
                    return false;
                };
                !patch.is_empty() && patch.bytes().all(|b| b.is_ascii_digit())
            }),
        "expected OpenAPI 3.0 or 3.1 JSON"
    );
    let paths = root
        .get("paths")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("missing OpenAPI paths"))?;
    let mut entries = vec![];
    let mut requirements = vec![];
    let mut slots = 0;
    for (index, (path, value)) in paths
        .iter()
        .filter(|(k, _)| !k.starts_with("x-"))
        .enumerate()
    {
        ensure!(path.starts_with('/'), "invalid OpenAPI path key");
        let item = value
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid OpenAPI path item"))?;
        let mut found = false;
        for (field, v) in item {
            let label = match field.as_str() {
                "get" => "GET",
                "post" => "POST",
                "put" => "PUT",
                "delete" => "DELETE",
                "patch" => "PATCH",
                "head" => "HEAD",
                "trace" => "TRACE",
                "options" => "OPTIONS",
                "parameters" | "description" | "summary" | "servers" => continue,
                name if name.starts_with("x-") => continue,
                _ => anyhow::bail!("unsupported OpenAPI path item field or reference"),
            };
            ensure!(
                entries.len() < 100,
                "limit of 100 OpenAPI operations exceeded"
            );
            found = true;
            let op = v
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("invalid OpenAPI operation"))?;
            let (steps, gap) = match operation(&root, path, item, label, op) {
                Ok(steps) => (steps, None),
                Err(message) => (vec![], Some(message)),
            };
            slots += steps.len();
            ensure!(slots <= 32, "limit of 32 OpenAPI examples exceeded");
            let path_index = index + 1;
            let id = format!("OAS-{path_index}-{label}");
            let line = lines[path][field];
            let schemas = steps
                .iter()
                .filter(|s| matches!(s.expect, Expected::Schema { .. }))
                .count();
            entries.push(Operation {
                schema_checks: (schemas > 0).then_some(schemas),
                line,
                requirement_id: id.clone(),
                path_index,
                method: label,
                examples: steps.len(),
                gap,
            });
            let api = steps
                .into_iter()
                .map(|step| Scenario {
                    module: module.to_owned(),
                    export: export.to_owned(),
                    steps: vec![step],
                })
                .collect();
            requirements.push(Requirement {
                id,
                title: format!("{label} · OpenAPI line {line}"),
                api,
                cases: vec![],
                journeys: vec![],
                invariants: vec![],
                generated: vec![],
                table: None,
            });
        }
        ensure!(found, "an OpenAPI path has no operations");
    }
    ensure!(!entries.is_empty(), "no OpenAPI operations found");
    Ok((
        OpenApi {
            id: fingerprint(["openapi-v1", text, module, export]),
            entries,
        },
        requirements,
    ))
}
