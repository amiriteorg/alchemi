//! Versioned scan output. Keep v1 finding serialization and identity stable.
use crate::Finding;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Web,
    Apple,
    Server,
    Other,
}

impl Platform {
    /// A file-level hint, never a request to execute a particular runner.
    pub fn for_file(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        match name.as_str() {
            "package.resolved" | "podfile" | "podfile.lock" | "project.pbxproj" => Self::Apple,
            "package.json" | "package-lock.json" | "tsconfig.json" | "yarn.lock"
            | "pnpm-lock.yaml" => Self::Web,
            "pyproject.toml" | "requirements.txt" | "go.mod" | "go.sum" => Self::Server,
            _ => match name.rsplit_once('.').map(|(_, ext)| ext) {
                Some(
                    "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "html" | "css",
                ) => Self::Web,
                Some("swift" | "plist" | "xcprivacy" | "entitlements" | "xib" | "storyboard") => {
                    Self::Apple
                }
                Some("py" | "go" | "php" | "rb") => Self::Server,
                _ => Self::Other,
            },
        }
    }
}

#[derive(Serialize)]
pub struct FindingV2<'a> {
    #[serde(flatten)]
    finding: &'a Finding,
    pub platform: Platform,
}

impl Finding {
    pub fn v2(&self) -> FindingV2<'_> {
        FindingV2 {
            finding: self,
            platform: Platform::for_file(&self.location.file),
        }
    }
}

#[derive(Serialize)]
pub struct ReportV2<'a> {
    version: u8,
    findings: Vec<FindingV2<'a>>,
}

impl<'a> ReportV2<'a> {
    pub fn new(findings: &'a [Finding]) -> Self {
        Self {
            version: 2,
            findings: findings.iter().map(Finding::v2).collect(),
        }
    }
}
