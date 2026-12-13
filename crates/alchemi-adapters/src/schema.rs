//! Bounded JSON response checks. Normalize before replay and never copy
//! untrusted schema strings or observed values into a violation.
use alchemi_core::api::{Position, Violation};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

pub const UNSUPPORTED: &str =
    "Use a supported response schema with explicit types and local references.";
pub const CONFLICT: &str =
    "The response example violates its schema. Reconcile the two before replay.";
type Result<T> = std::result::Result<T, &'static str>;

struct Context<'a> {
    document: Option<&'a Value>,
    legacy: bool,
    remaining: usize,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.abs() < 9_007_199_254_740_992.0)
}

fn scalar(v: &Value) -> bool {
    v.is_null()
        || v.is_boolean()
        || number(v).is_some()
        || v.as_str().is_some_and(|s| s.len() <= 256)
}

fn equal(a: &Value, b: &Value) -> bool {
    a == b || (number(a).is_some() && number(a) == number(b))
}

fn kinds(t: &Value) -> Option<(&str, bool)> {
    match t {
        Value::String(s) => Some((s, false)),
        Value::Array(types) if types.len() == 2 => {
            let other = match (&types[0], &types[1]) {
                (a, b) if a == "null" => b,
                (a, b) if b == "null" => a,
                _ => return None,
            };
            other.as_str().filter(|v| *v != "null").map(|v| (v, true))
        }
        _ => None,
    }
}

impl Context<'_> {
    fn normalize(&mut self, input: &Value, depth: u8) -> Result<Value> {
        if self.remaining == 0 || depth > 12 {
            return Err(UNSUPPORTED);
        }
        self.remaining -= 1;
        let s = input.as_object().ok_or(UNSUPPORTED)?;
        if let Some(reference) = s.get("$ref") {
            let name = reference
                .as_str()
                .and_then(|v| v.strip_prefix("#/components/schemas/"))
                .filter(|v| {
                    !v.is_empty()
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
                .ok_or(UNSUPPORTED)?;
            if s.len() != 1 {
                return Err(UNSUPPORTED);
            }
            let target = self
                .document
                .and_then(|v| v.get("components"))
                .and_then(|v| v.get("schemas"))
                .and_then(|v| v.get(name))
                .ok_or(UNSUPPORTED)?;
            return self.normalize(target, depth + 1);
        }
        let (kind, mut nullable) = s.get("type").and_then(kinds).ok_or(UNSUPPORTED)?;
        if self.legacy {
            if nullable || kind == "null" {
                return Err(UNSUPPORTED);
            }
            if let Some(v) = s.get("nullable") {
                nullable = v.as_bool().ok_or(UNSUPPORTED)?;
            }
        }
        let numeric = matches!(kind, "integer" | "number");
        if !numeric && !matches!(kind, "object" | "array" | "string" | "boolean" | "null") {
            return Err(UNSUPPORTED);
        }
        let mut out = Map::new();
        out.insert(
            "type".into(),
            if nullable {
                json!([kind, "null"])
            } else {
                json!(kind)
            },
        );
        for (k, v) in s {
            let value = match k.as_str() {
                "type" | "description" | "title" | "example" | "examples" | "deprecated"
                | "default" => continue,
                "nullable" if self.legacy => continue,
                "enum" => {
                    let values = v
                        .as_array()
                        .filter(|a| (1..=64).contains(&a.len()))
                        .ok_or(UNSUPPORTED)?;
                    if values
                        .iter()
                        .enumerate()
                        .any(|(i, x)| !scalar(x) || values[..i].iter().any(|y| equal(x, y)))
                    {
                        return Err(UNSUPPORTED);
                    }
                    v.clone()
                }
                "const" if !self.legacy && scalar(v) => v.clone(),
                "minimum" | "maximum" if numeric && number(v).is_some() => v.clone(),
                "exclusiveMinimum" | "exclusiveMaximum" if numeric => {
                    if self.legacy {
                        let base = if k == "exclusiveMinimum" {
                            "minimum"
                        } else {
                            "maximum"
                        };
                        let bound = s
                            .get(base)
                            .filter(|x| number(x).is_some())
                            .ok_or(UNSUPPORTED)?;
                        if !v.as_bool().ok_or(UNSUPPORTED)? {
                            continue;
                        }
                        bound.clone()
                    } else if number(v).is_some() {
                        v.clone()
                    } else {
                        return Err(UNSUPPORTED);
                    }
                }
                "minLength" | "maxLength" if kind == "string" && v.is_u64() => v.clone(),
                "minItems" | "maxItems" if kind == "array" && v.is_u64() => v.clone(),
                "items" if kind == "array" => self.normalize(v, depth + 1)?,
                "minProperties" | "maxProperties" if kind == "object" && v.is_u64() => v.clone(),
                "additionalProperties" if kind == "object" && v.is_boolean() => v.clone(),
                "required" if kind == "object" => {
                    let names = v.as_array().filter(|a| a.len() <= 64).ok_or(UNSUPPORTED)?;
                    let mut unique = BTreeSet::new();
                    for name in names {
                        let key = name
                            .as_str()
                            .filter(|s| s.len() <= 256)
                            .ok_or(UNSUPPORTED)?;
                        if !unique.insert(key) {
                            return Err(UNSUPPORTED);
                        }
                    }
                    v.clone()
                }
                "properties" if kind == "object" => {
                    let props = v.as_object().filter(|p| p.len() <= 64).ok_or(UNSUPPORTED)?;
                    let mut normalized = Map::new();
                    for (name, rule) in props {
                        if name.len() > 256 {
                            return Err(UNSUPPORTED);
                        }
                        normalized.insert(name.clone(), self.normalize(rule, depth + 1)?);
                    }
                    Value::Object(normalized)
                }
                _ => return Err(UNSUPPORTED),
            };
            out.insert(k.clone(), value);
        }
        if self.legacy && kind == "array" && !out.contains_key("items") {
            return Err(UNSUPPORTED);
        }
        for (min, max) in [
            ("minLength", "maxLength"),
            ("minItems", "maxItems"),
            ("minProperties", "maxProperties"),
        ] {
            if let (Some(a), Some(b)) = (out.get(min), out.get(max))
                && a.as_u64() > b.as_u64()
            {
                return Err(UNSUPPORTED);
            }
        }
        let schema = Value::Object(out);
        if !has_possible_value(&schema, kind) {
            return Err(UNSUPPORTED);
        }
        Ok(schema)
    }
}

// Reject directly contradictory constraints before attributing a failure
// to the handler. Optional null and finite choices are complete witnesses.
fn has_possible_value(s: &Value, kind: &str) -> bool {
    if let Some(value) = s.get("const") {
        return check(s, value).is_ok();
    }
    if let Some(values) = s["enum"].as_array() {
        return values.iter().any(|value| check(s, value).is_ok());
    }
    if check(s, &Value::Null).is_ok() {
        return true;
    }
    if kind == "object" {
        let required = s["required"].as_array().map_or(&[][..], Vec::as_slice);
        if s["maxProperties"]
            .as_u64()
            .is_some_and(|max| max < required.len() as u64)
        {
            return false;
        }
        if s["additionalProperties"] == false {
            let props = s["properties"].as_object();
            return s["minProperties"].as_u64().unwrap_or(0) <= props.map_or(0, Map::len) as u64
                && required.iter().all(|k| {
                    props.is_some_and(|p| p.contains_key(k.as_str().unwrap_or_default()))
                });
        }
    }
    if matches!(kind, "integer" | "number") {
        let mut first = number(&s["minimum"]).unwrap_or(-9_007_199_254_740_991.0);
        let mut last = number(&s["maximum"]).unwrap_or(9_007_199_254_740_991.0);
        if let Some(low) = number(&s["exclusiveMinimum"]) {
            first = first.max(low.next_up());
        }
        if let Some(high) = number(&s["exclusiveMaximum"]) {
            last = last.min(high.next_down());
        }
        return if kind == "integer" {
            first.ceil() <= last.floor()
        } else {
            first <= last
        };
    }
    true
}

/// A standalone contract uses the normalized 3.1 subset without references.
pub fn normalize(document: Option<&Value>, schema: &Value) -> Result<Value> {
    let legacy =
        document.is_some_and(|v| v["openapi"].as_str().is_some_and(|s| s.starts_with("3.0.")));
    if document.is_some_and(|v| v.get("jsonSchemaDialect").is_some()) {
        return Err(UNSUPPORTED);
    }
    let result = Context {
        document,
        legacy,
        remaining: 128,
    }
    .normalize(schema, 0)?;
    if result.to_string().len() > 8192 {
        return Err(UNSUPPORTED);
    }
    Ok(result)
}

fn failure(rule: &'static str) -> Violation {
    Violation { rule, at: vec![] }
}

fn within(
    s: &Value,
    size: usize,
    min: &'static str,
    max: &'static str,
) -> std::result::Result<(), Violation> {
    if s[min].as_u64().is_some_and(|n| (size as u64) < n) {
        return Err(failure(min));
    }
    if s[max].as_u64().is_some_and(|n| size as u64 > n) {
        return Err(failure(max));
    }
    Ok(())
}

fn nested(mut error: Violation, position: Position) -> Violation {
    error.at.insert(0, position);
    error
}

/// Check a previously normalized schema. Return the first violation in
/// deterministic order, using only ordinals for private field names.
pub fn check(s: &Value, v: &Value) -> std::result::Result<(), Violation> {
    let (kind, nullable) = kinds(&s["type"]).ok_or_else(|| failure("type"))?;
    let valid = match kind {
        "null" => v.is_null(),
        "integer" => number(v).is_some_and(|n| n.fract() == 0.0),
        "number" => number(v).is_some(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        _ => false,
    };
    if !(valid || nullable && v.is_null()) {
        return Err(failure("type"));
    }
    if s.get("const").is_some_and(|x| !equal(x, v)) {
        return Err(failure("const"));
    }
    if s["enum"]
        .as_array()
        .is_some_and(|values| !values.iter().any(|x| equal(v, x)))
    {
        return Err(failure("enum"));
    }
    if let Some(n) = number(v) {
        for key in ["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"] {
            if let Some(bound) = number(&s[key])
                && match key {
                    "minimum" => n < bound,
                    "maximum" => n > bound,
                    "exclusiveMinimum" => n <= bound,
                    _ => n >= bound,
                }
            {
                return Err(failure(key));
            }
        }
    }
    if let Some(text) = v.as_str() {
        within(s, text.chars().count(), "minLength", "maxLength")?;
    }
    if let Some(array) = v.as_array() {
        within(s, array.len(), "minItems", "maxItems")?;
        if let Some(items) = s.get("items") {
            for (i, item) in array.iter().enumerate() {
                check(items, item).map_err(|e| nested(e, Position::Item(i + 1)))?;
            }
        }
    }
    if let Some(object) = v.as_object() {
        within(s, object.len(), "minProperties", "maxProperties")?;
        if let Some(required) = s["required"].as_array() {
            for (i, name) in required.iter().enumerate() {
                if !name.as_str().is_some_and(|n| object.contains_key(n)) {
                    return Err(nested(failure("required"), Position::Required(i + 1)));
                }
            }
        }
        let props = s["properties"].as_object();
        if s["additionalProperties"] == false
            && object
                .keys()
                .any(|k| !props.is_some_and(|p| p.contains_key(k)))
        {
            return Err(failure("additionalProperties"));
        }
        if let Some(properties) = props {
            for (i, (key, rule)) in properties.iter().enumerate() {
                if let Some(value) = object.get(key) {
                    check(rule, value).map_err(|e| nested(e, Position::Property(i + 1)))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_keywords_are_enforced_independently() {
        for (schema, good, bad, rule) in [
            (json!({"type":"boolean"}), json!(false), json!(0), "type"),
            (json!({"type":"null"}), json!(null), json!("null"), "type"),
            (json!({"type":"integer"}), json!(1.0), json!(1.1), "type"),
            (
                json!({"type":"number","const":2}),
                json!(2.0),
                json!(3),
                "const",
            ),
            (
                json!({"type":["null","string"],"enum":[null,"x"]}),
                json!(null),
                json!("y"),
                "enum",
            ),
            (
                json!({"type":"number","minimum":0}),
                json!(0),
                json!(-0.2),
                "minimum",
            ),
            (
                json!({"type":"integer","maximum":8}),
                json!(8),
                json!(9),
                "maximum",
            ),
            (
                json!({"type":"number","exclusiveMinimum":1}),
                json!(1.1),
                json!(1),
                "exclusiveMinimum",
            ),
            (
                json!({"type":"number","exclusiveMaximum":1}),
                json!(0.9),
                json!(1),
                "exclusiveMaximum",
            ),
            (
                json!({"type":"string","maxLength":1}),
                json!("🌐"),
                json!("🌐a"),
                "maxLength",
            ),
            (
                json!({"type":"string","minLength":2}),
                json!("🌐a"),
                json!("🌐"),
                "minLength",
            ),
            (
                json!({"type":"array","maxItems":1}),
                json!([0]),
                json!([0, 1]),
                "maxItems",
            ),
            (
                json!({"type":"array","minItems":1}),
                json!([0]),
                json!([]),
                "minItems",
            ),
            (
                json!({"type":"object","minProperties":1}),
                json!({"a":1}),
                json!({}),
                "minProperties",
            ),
            (
                json!({"type":"object","maxProperties":0}),
                json!({}),
                json!({"a":1}),
                "maxProperties",
            ),
            (
                json!({"type":"object","required":["a"]}),
                json!({"a":null}),
                json!({}),
                "required",
            ),
            (
                json!({"type":"object","additionalProperties":false}),
                json!({}),
                json!({"a":1}),
                "additionalProperties",
            ),
        ] {
            let rule_set = normalize(None, &schema).unwrap();
            check(&rule_set, &good).unwrap();
            assert_eq!(check(&rule_set, &bad).unwrap_err().rule, rule);
        }
    }

    #[test]
    fn impossible_values_and_expansion_limits_stop_replay() {
        for schema in [
            json!({"type":"string","const":12}),
            json!({"type":"integer","enum":[1,2],"minimum":3}),
            json!({"type":"integer","exclusiveMinimum":1,"exclusiveMaximum":2}),
            json!({"type":"number","minimum":3,"exclusiveMaximum":3}),
            json!({"type":"object","required":["a"],"additionalProperties":false}),
            json!({"type":"object","required":["a"],"maxProperties":0}),
        ] {
            assert_eq!(normalize(None, &schema), Err(UNSUPPORTED));
        }
        let mut s = json!({"type":["integer","null"],"exclusiveMinimum":1,"exclusiveMaximum":2});
        check(&normalize(None, &s).unwrap(), &Value::Null).unwrap();
        for _ in 0..12 {
            s = json!({"type":"array","items":s});
        }
        assert!(normalize(None, &s).is_ok());
        assert_eq!(
            normalize(None, &json!({"type":"array","items":s})),
            Err(UNSUPPORTED)
        );
        let doc = json!({"openapi":"3.0.4"});
        assert_eq!(
            normalize(Some(&doc), &json!({"type":"array"})),
            Err(UNSUPPORTED)
        );
        let legacy = json!({"type":"number","minimum":1,"exclusiveMinimum":true,"maximum":2,"exclusiveMaximum":false});
        let normalized = normalize(Some(&doc), &legacy).unwrap();
        check(&normalized, &json!(2)).unwrap();
        assert_eq!(
            check(&normalized, &json!(1)).unwrap_err().rule,
            "exclusiveMinimum"
        );
    }
}
