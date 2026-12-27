"""Prepare the exact public statement for a protected Sigstore signing job."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re


REPO = "amiriteorg/alchemi"
SOURCE = "git+https://github.com/" + REPO + ".git"
STATEMENT = "https://in-toto.io/Statement/v1"
TARGETS = {"linux": "x86_64-unknown-linux-gnu", "static": "x86_64-unknown-linux-musl",
           "mac": "aarch64-apple-darwin"}
VERSION = "0.2.0"


def require(condition):
    if not condition:
        raise ValueError("Unexpected release identity, source or statement")


def unique(pairs):
    require(len(dict(pairs)) == len(pairs))
    return dict(pairs)


def valid_hash(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)


def prepare(head, target, encoded="", expected=""):
    require(re.fullmatch("[0-9a-f]{40}", head))
    if target == "rehearsal":
        require(not encoded and not expected)
        # A distinct predicate and non-artifact subject cannot stand in for provenance.
        obj = {
            "_type": STATEMENT,
            "subject": [{"name": "REHEARSAL.txt", "digest": {
                "sha256": hashlib.sha256(b"Alchemi signing rehearsal\n").hexdigest()
            }}],
            "predicateType": "https://github.com/amiriteorg/alchemi/rehearsal/v1",
            "predicate": {"repository": REPO, "revision": head, "publish": False},
        }
        return (json.dumps(obj, sort_keys=True) + "\n").encode()

    require(target in TARGETS and 0 < len(encoded) <= 16384 and valid_hash(expected))
    data = base64.b64decode(encoded, validate=True)
    require(hashlib.sha256(data).hexdigest() == expected)
    obj = json.loads(data.decode("utf-8"), object_pairs_hook=unique)
    require(set(obj) == {"_type", "subject", "predicateType", "predicate"})
    require(obj["_type"] == STATEMENT and obj["predicateType"] == "https://slsa.dev/provenance/v1")
    predicate = obj["predicate"]
    require(set(predicate) == {"buildDefinition", "runDetails"})
    build = predicate["buildDefinition"]
    require(set(build) == {"buildType", "externalParameters", "internalParameters", "resolvedDependencies"})
    require(build["buildType"] == "https://invincible.run/eng/release-check/v1")
    require(build["externalParameters"] == {"version": VERSION})
    require(build["resolvedDependencies"] == [{"uri": SOURCE, "digest": {"gitCommit": head}}])
    require(set(build["internalParameters"]) == {"evidence"})
    evidence = build["internalParameters"]["evidence"]
    require(set(evidence) == {"id", "sha256"} and valid_hash(evidence["sha256"]))
    require(re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-" + head[:8], evidence["id"]))
    run = predicate["runDetails"]
    require(set(run) == {"builder", "byproducts", "metadata"})
    require(run["builder"] == {"id": "https://invincible.run/eng", "version": {"eng": "1.1.1"}})
    metadata = run["metadata"]
    require(set(metadata) == {"invocationId", "startedOn", "finishedOn"})
    require(re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-release-" + head[:8], metadata["invocationId"]))
    for field in ("startedOn", "finishedOn"):
        require(re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z", metadata[field]))
    require(len(run["byproducts"]) == 1 and run["byproducts"][0]["name"] == "eng-release-evidence")
    byproduct = run["byproducts"][0]
    require(set(byproduct) == {"name", "digest"} and set(byproduct["digest"]) == {"sha256"})
    require(valid_hash(byproduct["digest"]["sha256"]))
    base = "alchemi-" + VERSION + "-" + TARGETS[target]
    extensions = [".tar.gz", ".cdx.json"] + ([".dmg"] if target == "mac" else [])
    names = [base + ext for ext in extensions]
    require(len(obj["subject"]) == len(names))
    for item, name in zip(obj["subject"], names):
        require(set(item) == {"name", "digest"} and set(item["digest"]) == {"sha256"})
        require(item["name"] == "target/" + target + "/" + name and valid_hash(item["digest"]["sha256"]))
    return data


def check_environment(settings, policies):
    require(settings["name"] == "release" and settings["can_admins_bypass"] is False)
    require(settings["deployment_branch_policy"] == {
        "custom_branch_policies": True, "protected_branches": False})
    reviewers = [r["reviewers"] for r in settings["protection_rules"] if r["type"] == "required_reviewers"]
    require(len(reviewers) == 1 and len(reviewers[0]) == 1)
    item = reviewers[0][0]
    require(item["type"] == "User" and item["reviewer"]["login"] == "wckdboy"
            and item["reviewer"]["id"] == 311940280)
    require(policies["total_count"] == 1 and len(policies["branch_policies"]) == 1)
    rule = policies["branch_policies"][0]
    require(rule["type"] == "branch" and rule["name"] == "main")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("settings", type=Path)
    parser.add_argument("policies", type=Path)
    args = parser.parse_args()
    check_environment(json.loads(args.settings.read_bytes()), json.loads(args.policies.read_bytes()))
    data = prepare(os.environ["GITHUB_SHA"], os.environ["TARGET"],
                   os.environ["STATEMENT_B64"], os.environ["EXPECTED_SHA256"])
    with Path("statement.json").open("xb") as f:
        f.write(data)
    print("Statement SHA-256", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, RecursionError, IndexError):
        raise SystemExit("Rejected release policy or statement") from None
