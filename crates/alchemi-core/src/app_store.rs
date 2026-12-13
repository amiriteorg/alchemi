//! Static checks over a built iOS app. No claim of signature validity or acceptance.
use crate::report::FindingV2;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum Signature {
    Unsigned,
    AdHoc,
    Embedded,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report<'a> {
    pub version: u8,
    pub scope: &'static str,
    pub snapshot_id: String,
    pub signature: Signature,
    pub signature_verified: bool,
    pub manifest: bool,
    pub detected_apis: &'a [String],
    pub declared_apis: &'a [String],
    pub required_apis: &'a [String],
    pub manifest_required: bool,
    pub required_usage: &'a [String],
    pub detected_usage: &'a [String],
    pub described_usage: &'a [String],
    pub findings: Vec<FindingV2<'a>>,
}
