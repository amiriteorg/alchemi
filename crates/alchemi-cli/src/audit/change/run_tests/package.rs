//! Explicit package inputs. Never resolve a candidate symlink on the host.
use super::manifest::{Manifest, allowed};
use anyhow::{Result, ensure};

pub(super) fn path(name: &str) -> bool {
    if name.len() > 512 {
        return false;
    }
    if name == "skills" {
        return true;
    }
    if name.ends_with(".js") {
        return allowed(name)
            && name
                .split('/')
                .any(|p| p == "fixtures" || p.ends_with("-fixtures"));
    }
    [
        ".claude-plugin/plugin.json",
        ".claude-plugin/marketplace.json",
        ".codex-plugin/plugin.json",
        ".agents/plugins/marketplace.json",
    ]
    .iter()
    .any(|suffix| {
        name.strip_suffix(suffix)
            .is_some_and(|s| s.is_empty() || s.strip_suffix('/').is_some_and(allowed))
    })
}

pub(super) fn check(m: &Manifest, name: &str, text: &str) -> Result<()> {
    ensure!(text.len() <= 65536, "package file exceeds 64 KiB");
    if name == "skills" {
        let directory = text.strip_suffix("/skills").unwrap_or("");
        ensure!(
            !directory.is_empty()
                && directory != "skills"
                && allowed(directory)
                && directory
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                && m.fixtures.keys().any(|file| {
                    file.strip_prefix(text)
                        .and_then(|s| s.strip_prefix('/'))
                        .and_then(|s| s.strip_suffix("/SKILL.md"))
                        .is_some_and(|skill| !skill.is_empty() && !skill.contains('/'))
                }),
            "expected a local skills link to a pinned skill"
        );
    } else if name.ends_with(".json") {
        ensure!(
            alchemi_adapters::openapi::unique_json(text).is_ok_and(|v| v.is_object()),
            "expected a plugin JSON object"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_names_and_scanner_directories_only() {
        for name in [
            ".claude-plugin/plugin.json",
            "a/b/.agents/plugins/marketplace.json",
            "fixtures/example.js",
            "x/qa-fixtures/yes/a.js",
            "skills",
        ] {
            assert!(path(name), "{name}");
        }
        for name in [
            "/.claude-plugin/plugin.json",
            "x.claude-plugin/plugin.json",
            "./.codex-plugin/plugin.json",
            ".git/fixtures/x.js",
            "testfixtures/a.js",
            "other.js",
            "../skills",
            "nested/skills",
            "skills/",
        ] {
            assert!(!path(name), "{name}");
        }
    }

    #[test]
    fn validate_shape_and_bound_the_package() {
        let m = Manifest::read(
            br#"{"version":1,"pythonPaths":["tests"],"fixtures":{"kit/skills/a/SKILL.md":"hash"}}"#
                .as_slice(),
        )
        .unwrap();
        let name = ".codex-plugin/plugin.json";
        for bad in ["null", "[]", "not json", r#"{"a":1,"a":2}"#] {
            assert!(check(&m, name, bad).is_err());
        }
        assert!(check(&m, name, "{}").is_ok());
        assert!(check(&m, "fixtures/a.js", &"a".repeat(65537)).is_err());
        assert!(check(&m, "skills", "kit/skills").is_ok());
        for target in [
            "kit",
            "kit/skills/",
            "skills/skills",
            "kit/skills/../skills",
            "other/skills",
            "/kit/skills",
            "kit/skills\n",
        ] {
            assert!(check(&m, "skills", target).is_err());
        }
    }
}
