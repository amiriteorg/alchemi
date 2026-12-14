import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { setup, file, binary, sha } from "./selected-fixture.mjs";

test("a reviewed launcher runs only with a matching image and commit",async t=>{
  const {root,commit,connect}=setup(t);
  const image=process.env.ALCHEMI_TOOL_IMAGE, socket=process.env.ALCHEMI_DOCKER_SOCKET;
  const launcher=readFileSync(new URL("../../../.agents/bin/eng",import.meta.url));
  const path=join(root,"bin/eng");
  mkdirSync(join(root,"bin"));
  mkdirSync(join(root,"lib"));
  writeFileSync(path,launcher,{mode:0o755});
  writeFileSync(join(root,"lib/eng.py"),"print(7)\n");
  writeFileSync(join(root,file),`import subprocess, unittest
from pathlib import Path
class Launcher(unittest.TestCase):
    def test_PRIVATE_tool(self):
        actual = subprocess.check_output(["bin/eng"], text=True).strip()
        self.assertEqual(actual, "7")
        self.assertTrue(Path("bin/eng").is_symlink())
        self.assertFalse(Path("example.sh").stat().st_mode & 0o111)
`);
  const head=commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",root,"--head",head,"--focus",file]));
  const manifest={version:1,pythonPaths:["lib","tests"],fixtures:{},shellSources:{"example.sh":sha("echo PRIVATE_BODY\n")}};
  const run=(input,code)=>{
    const child=spawnSync(binary,["run-tests",root,"--framework","unittest","--diagnose","--diagnose-inputs",
      "--input-manifest","--head",head,"--snapshot-id",snapshotId,"--test",file,"--sandbox-image",image,
      "--docker-socket",socket],{input:JSON.stringify(input),encoding:"utf8"});
    assert.equal(child.status,code,child.stderr);
    assert.ok(!child.stdout.includes("PRIVATE_"));
    return JSON.parse(child.stdout);
  };
  const without=run(manifest,1);
  assert.deepEqual(without.tests[0].diagnostics.missingInputs,[{path:"bin/eng",kind:"executable",count:1}]);
  const imageTools={"bin/eng":sha(launcher)};
  writeFileSync(path,"PRIVATE_DIRTY");
  const approved=run({...manifest,imageTools},0);
  assert.deepEqual(approved.imageTools,imageTools);
  assert.deepEqual(approved.tests[0].first,approved.tests[0].second);
  assert.equal(approved.tests[0].first.suiteId,without.tests[0].first.suiteId);
  assert.notEqual(approved.selectionId,without.selectionId);
  writeFileSync(path,launcher);
  writeFileSync(join(root,"lib/eng.py"),"print(8)\n");
  const runtime=["--test-image",image,"--test-docker-socket",socket,"--test-candidate"];
  const recheck=async candidate=>{
    const {call,digest}=await connect(approved,[...runtime,candidate]);
    return call("alchemi_recheck_tests",{candidate,reportSha256:digest});
  };
  const changed=await recheck(commit(5));
  assert.ok(!changed.isError,JSON.stringify(changed.content));
  assert.equal(changed.structuredContent.files[0].change,"nowFailing");
  assert.deepEqual(changed.structuredContent.imageTools,imageTools);
  writeFileSync(path,"#!/bin/sh\necho 7\n");
  assert.equal((await recheck(commit(6))).isError,true);
});
