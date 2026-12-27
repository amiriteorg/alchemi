"""Release signing policy tests. No network, runner token or signing authority."""
import base64
import hashlib
import json
from pathlib import Path
import shlex
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_statement as signing


HEAD = "a" * 40


def release(target="linux"):
    base = f"target/{target}/alchemi-0.2.0-{signing.TARGETS[target]}"
    suffixes = [".tar.gz", ".cdx.json"] + ([".dmg"] if target == "mac" else [])
    return {
        "_type": signing.STATEMENT,
        "predicateType": "https://slsa.dev/provenance/v1",
        "subject": [{"name": base + ext, "digest": {"sha256": str(i) * 64}}
                    for i, ext in enumerate(suffixes)],
        "predicate": {
            "buildDefinition": {
                "externalParameters": {"version": "0.2.0"},
                "buildType": "https://invincible.run/eng/release-check/v1",
                "internalParameters": {"evidence": {"id": "20261217T010203Z-aaaaaaaa", "sha256": "b" * 64}},
                "resolvedDependencies": [{"uri": signing.SOURCE, "digest": {"gitCommit": HEAD}}],
            },
            "runDetails": {
                "builder": {"id": "https://invincible.run/eng", "version": {"eng": "1.1.1"}},
                "metadata": {"invocationId": "20261217T020304Z-release-aaaaaaaa",
                             "startedOn": "2026-12-17T02:03:04Z", "finishedOn": "2026-12-17T02:03:04Z"},
                "byproducts": [{"name": "eng-release-evidence", "digest": {"sha256": "c" * 64}}],
            },
        },
    }


def prepare(data, target="linux", head=HEAD):
    return signing.prepare(head, target, base64.b64encode(data).decode(), hashlib.sha256(data).hexdigest())


class StatementTests(unittest.TestCase):
    def test_signing_job_pins_the_full_github_certificate_identity(self):
        # The runner supplies owner/repo/path@ref without a URL scheme or host.
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/release-sign.yml"
        ref = "amiriteorg/alchemi/.github/workflows/release-sign.yml@refs/heads/main"
        expected = "https://github.com/" + ref
        lines = workflow.read_text().replace("\\\n", " ").splitlines()
        commands = [shlex.split(line) for line in lines if line.strip().startswith("./cosign verify-blob ")]
        self.assertEqual(len(commands), 1)
        args = commands[0]
        self.assertEqual(args.count("--certificate-identity"), 1)
        self.assertNotIn("--certificate-identity-regexp", args)
        identity = args[args.index("--certificate-identity") + 1]
        self.assertEqual(identity.replace("$GITHUB_WORKFLOW_REF", ref), expected)
        self.assertEqual(args[args.index("--certificate-oidc-issuer") + 1],
                         "https://token.actions.githubusercontent.com")
        self.assertEqual(args[args.index("--certificate-github-workflow-sha") + 1], "$GITHUB_SHA")

    def test_rehearsal_never_accepts_a_payload_or_claims_provenance(self):
        data = signing.prepare(HEAD, "rehearsal")
        doc = json.loads(data)
        self.assertFalse(doc["predicate"]["publish"])
        self.assertEqual(doc["predicate"]["revision"], HEAD)
        self.assertEqual(doc["subject"][0]["name"], "REHEARSAL.txt")
        self.assertNotEqual(doc["predicateType"], release()["predicateType"])
        with self.assertRaises(ValueError):
            prepare(data)
        with self.assertRaises(ValueError):
            prepare(json.dumps(release()).encode(), "rehearsal")

    def test_exact_bytes_for_each_host(self):
        for target in ("mac", "linux", "static"):
            data = (json.dumps(release(target), indent=2) + "\n").encode()
            self.assertEqual(prepare(data, target), data)
            for other in signing.TARGETS.keys() - {target}:
                with self.assertRaises(ValueError):
                    prepare(data, other)
            with self.assertRaises(ValueError):
                prepare(data, target, "f" * 40)
            with self.assertRaises(ValueError):
                signing.prepare(HEAD, target, base64.b64encode(data + b" ").decode(),
                                hashlib.sha256(data).hexdigest())

    def test_reject_substitutions_even_with_updated_pin(self):
        original = json.dumps(release()).encode()
        for before, after in [
            (b"0.2.0", b"0.2.1"), (b"target/linux/", b"target/other/"),
            (b"amiriteorg/", b"fork/"), (b"cdx.json", b"sig"),
            (b"invincible.run", b"other.invalid"), (b"b"*64, b"?"),
            (b'"predicate":', b'"predicate": {}, "predicate":'),
            (b'"predicate":', b'"unreviewed": 1, "predicate":'),
        ]:
            with self.subTest(before=before), self.assertRaises(ValueError):
                prepare(original.replace(before, after))
        doc = release("mac")
        doc["subject"].pop()
        with self.assertRaises(ValueError):
            prepare(json.dumps(doc).encode(), "mac")

    def test_protection_must_match_live_policy(self):
        reviewers = [{"type": "User", "reviewer": {"login": "wckdboy", "id": 311940280}}]
        settings = {"name": "release", "can_admins_bypass": False,
                    "deployment_branch_policy": {"custom_branch_policies": True, "protected_branches": False},
                    "protection_rules": [{"type": "required_reviewers", "reviewers": reviewers}]}
        policy = {"total_count": 1, "branch_policies": [{"type": "branch", "name": "main"}]}
        signing.check_environment(settings, policy)
        for change in [{"can_admins_bypass": True}, {"name": "other"}, {"protection_rules": []}]:
            with self.assertRaises(ValueError):
                signing.check_environment({**settings, **change}, policy)
        for change in [{"total_count": 2}, {"branch_policies": [{"type": "tag", "name": "main"}]},
                       {"branch_policies": [{"type": "branch", "name": "*"}]}]:
            with self.assertRaises(ValueError):
                signing.check_environment(settings, {**policy, **change})
        reviewers[0]["reviewer"]["id"] = 1
        with self.assertRaises(ValueError):
            signing.check_environment(settings, policy)


if __name__ == "__main__":
    unittest.main()
