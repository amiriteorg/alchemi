import assert from "node:assert/strict";
import {execFileSync,spawnSync} from "node:child_process";
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {binary} from "./selected-fixture.mjs";

// Exercise real Git selection and binding in both profiles. The default profile
// uses an absent endpoint. Only check-python supplies a live guest.
export function addedTest(f,live=false) {
  const name="tests/test_added.py";
  writeFileSync(join(f.root,name),`import unittest
from mathlib import twice
class TestTwice(unittest.TestCase):
    def test_PRIVATE_added(self):
        self.assertEqual(twice(2),4,"PRIVATE_message")
`);
  const head=f.commit(2);
  const env={PATH:process.env.PATH};
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",head,"--focus",name],{env}));
  const r=spawnSync(binary,["run-tests",f.root,"--head",head,"--snapshot-id",snapshotId,
    "--regression-against",f.headCommit,"--regression-snapshot-id",f.snapshotId,
    "--framework","unittest","--diagnose","--failure-lines","--test",name,"--input-manifest",
    "--sandbox-image",live?process.env.ALCHEMI_PYTHON_IMAGE:f.report.image,
    "--docker-socket",live?process.env.ALCHEMI_DOCKER_SOCKET:join(f.root,"no-socket")],
    {env,encoding:"utf8",input:JSON.stringify({version:1,pythonPaths:["mathlib.py",name],fixtures:{}})});
  assert.equal(r.status,live?0:2,r.stderr);
  assert(!r.stdout.includes("PRIVATE_"));
  return JSON.parse(r.stdout);
}
