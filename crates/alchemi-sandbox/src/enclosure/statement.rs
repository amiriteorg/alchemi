//! What the operator says about the machine around Alchemi.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::path::PathBuf;

/// What the operator who started this machine says about it. An image can't
/// contain its own digest, so the statement has to come from outside.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Statement {
    pub(super) image: String,
    pub(super) node: Option<PathBuf>,
    pub(super) python: Option<PathBuf>,
    /// Stages get their folders here. It has to be in memory.
    pub(super) scratch: PathBuf,
    /// Whether traffic may leave through an allowlist outside this machine.
    pub(super) allowlist: bool,
    /// Without Landlock a stage can open whatever its user can open.
    pub(super) landlock: bool,
}

/// An absolute path that means the same in a program text, in a URL and in
/// the kernel's lists.
fn plain(path: &str) -> Result<PathBuf> {
    ensure!(
        path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
            })
        }),
        "expected an absolute path of letters, digits and ._+-"
    );
    Ok(path.into())
}

impl Statement {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes).context("expected JSON")?;
        let fields = value.as_object().context("expected an object")?;
        for name in fields.keys() {
            ensure!(
                matches!(
                    name.as_str(),
                    "version" | "image" | "node" | "python" | "scratch" | "network" | "landlock"
                ),
                "unknown field"
            );
        }
        ensure!(
            fields.get("version").and_then(Value::as_u64) == Some(1),
            "expected version 1"
        );
        let text = |name: &str| {
            let value = fields.get(name).and_then(Value::as_str);
            value.with_context(|| format!("expected a text for {name}"))
        };
        let program = |name: &str| match fields.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => plain(text(name)?).map(Some).context(name.to_owned()),
        };
        let image = text("image")?;
        crate::validate_image(image)?;
        let scratch = plain(text("scratch")?).context("scratch")?;
        // A socket's path has room for 107 bytes. The temporary folder of a
        // stage needs 21 of them, and Chromium another 46 below that.
        ensure!(
            scratch.as_os_str().len() <= 40,
            "expected a scratch folder with a shorter path"
        );
        Ok(Self {
            image: image.into(),
            node: program("node")?,
            python: program("python")?,
            scratch,
            allowlist: match text("network")? {
                "none" => false,
                "allowlist" => true,
                _ => bail!("expected none or allowlist for network"),
            },
            landlock: fields
                .get("landlock")
                .and_then(Value::as_bool)
                .context("expected true or false for landlock")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn statement() -> Value {
        json!({
            "version": 1,
            "image": format!("sha256:{}", "a".repeat(64)),
            "node": "/usr/local/bin/node",
            "python": null,
            "scratch": "/run/alchemi",
            "network": "none",
            "landlock": true,
        })
    }

    #[test]
    fn a_statement_has_exactly_the_known_fields() {
        let parsed = Statement::parse(statement().to_string().as_bytes()).unwrap();
        assert_eq!(
            parsed,
            Statement {
                image: format!("sha256:{}", "a".repeat(64)),
                node: Some("/usr/local/bin/node".into()),
                python: None,
                scratch: "/run/alchemi".into(),
                allowlist: false,
                landlock: true,
            }
        );
        let long = format!("/run/{}", "a".repeat(36));
        for (name, value) in [
            ("version", json!(2)),
            ("version", json!("1")),
            ("image", json!("node:24")),
            ("image", Value::Null),
            ("node", json!("node")),
            ("node", json!(["/usr/bin/node"])),
            ("python", json!("/usr/bin/../../tmp/python")),
            ("python", json!("/usr/bin/python 3")),
            ("scratch", json!("/run/a'b")),
            ("scratch", json!("/run/alchemi/")),
            ("scratch", json!("/")),
            ("scratch", json!(long)),
            ("scratch", Value::Null),
            ("network", json!("open")),
            ("network", json!(false)),
            ("landlock", json!("yes")),
            ("landlock", Value::Null),
            ("hypervisor", json!("kvm")),
        ] {
            let mut changed = statement();
            changed[name] = value.clone();
            assert!(
                Statement::parse(changed.to_string().as_bytes()).is_err(),
                "{name}: {value}"
            );
        }
        for name in ["version", "image", "scratch", "network", "landlock"] {
            let mut changed = statement();
            changed.as_object_mut().unwrap().remove(name);
            assert!(
                Statement::parse(changed.to_string().as_bytes()).is_err(),
                "{name}"
            );
        }
        for text in ["", "[]", "{", "null"] {
            assert!(Statement::parse(text.as_bytes()).is_err());
        }
    }
}
