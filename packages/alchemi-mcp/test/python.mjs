import {addedTest} from "./regression-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";
import {inspect,run} from "../../../crates/alchemi-cli/github-snapshot.mjs";
import { setup, file, binary, sha } from "./selected-fixture.mjs";
import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentChecks } from "../dist/audit.js";
import { challengeSlots, consistentChallenge } from "../dist/challenge.js";
import { consistentStrength } from "../dist/strengthen.js";
import { consistentRepair } from "../dist/repair.js";

test("an agent can challenge and verify Python changes only against the audited test suite", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-python-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/python-library", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir, "acceptance.json");
  cpSync(join(root, "alchemi.audit.json"), spec);
  const tests = join(root, "tests/test_checkout.py");
  writeFileSync(tests,readFileSync(tests,"utf8").replace("test_short_loan","test_PRIVATE_NAME")+
    "\nprint('PRIVATE_LOG')\n");
  const image = process.env.ALCHEMI_PYTHON_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs","--enable-strengthening"],
  });
  const client = new Client({name:"python-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  async function call(name,args={}) {
    const result = await client.callTool({name, arguments:args});
    assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  const audit = await call("alchemi_audit");
  const suite = audit.checks[0].suite;
  assert.equal(suite.passed,2);
  assert.equal(suite.framework,"unittest");
  const challenge = await call("alchemi_challenge_tests",{snapshotId:audit.snapshotId});
  assert.equal(challenge.summary.confirmedGaps,1);
  assert.equal(challenge.trials[0].runs[1].suiteId,suite.id);
  const generated = await call("alchemi_strengthen_tests",{snapshotId:audit.snapshotId});
  assert.equal(generated.verified,true);
  assert.equal(generated.retainedSuiteId,suite.id);
  assert.equal(generated.candidateCount,suite.collected + 1);
  const check = r => consistentStrength(r,0,audit.snapshotId,image,new Set(["LOAN case 1"]),challengeSlots(audit),suite);
  assert.equal(check(generated),true);
  assert.equal(check({...generated,retainedSuiteId:generated.after.baseline[0].suiteId}),false);
  assert.equal(check({...generated,candidateCount:suite.collected}),false);
  const path = join(root,"library/rates.py");
  const broken = readFileSync(path,"utf8").replace("<=","<");
  writeFileSync(path,broken);
  const failure = await call("alchemi_audit");
  assert.equal(failure.verdict,"failed");
  const unifiedDiff = "--- a/library/rates.py\n+++ b/library/rates.py\n@@ -2 +2 @@\n-    return 0 if days < 7 else 2\n+    return 0 if days <= 7 else 2\n";
  const repair = await call("alchemi_verify_repair",{snapshotId:failure.snapshotId,unifiedDiff});
  assert.equal(repair.verified,true);
  assert.equal(repair.attempts[0].confirmation.suiteId,suite.id);
  assert.equal(readFileSync(path,"utf8"),broken);
  const wrong = {...suite, id:"0".repeat(64)};
  assert.equal(consistentChallenge(challenge,1,audit.snapshotId,image,challengeSlots(audit),wrong),false);
  assert.equal(consistentRepair(repair,0,failure.snapshotId,image,unifiedDiff,wrong.id),false);
  suite.passed = 0;
  assert.equal(consistentChecks(audit),false);
});

test("recheck the exact selected files on a committed candidate with pinned YAML and shell text", async t=>{
  const {root,headCommit,snapshotId,commit,connect}=setup(t);
  const image=process.env.ALCHEMI_PYTHON_IMAGE;
  const socket=process.env.ALCHEMI_DOCKER_SOCKET;
  const manifest={version:1,pythonPaths:["mathlib.py","tests"],fixtures:{"sample.yaml":sha("count: 2\n")},
    shellSources:{"example.sh":sha("echo PRIVATE_BODY\n")}};
  const result=spawnSync(binary,["run-tests",root,"--framework","unittest","--diagnose","--input-manifest",
    "--head",headCommit,"--snapshot-id",snapshotId,"--test",file,"--test","tests/test_other.py","--sandbox-image",image,"--docker-socket",socket],
    {input:JSON.stringify(manifest),encoding:"utf8"});
  assert.equal(result.status,1,result.stderr);
  const candidate=commit(2);
  writeFileSync(join(root,"mathlib.py"),"raise Exception('PRIVATE_DIRTY')\n");
  const runtime=["--test-image",image,"--test-docker-socket",socket];
  const {call,digest}=await connect(result.stdout,[...runtime,"--test-candidate",candidate]);
  const name="alchemi_recheck_tests";
  const args={candidate,reportSha256:digest};
  const before=await call("alchemi_test_results");
  assert.equal(before.structuredContent.candidate,candidate);
  assert.deepEqual(before.structuredContent.files[0].failures,{assertion:1});
  for (const bad of [{...args,candidate:headCommit},{...args,reportSha256:"f".repeat(64)},
      {...args,test:"tests/unlisted.py"},{...args,tests:["test_other.py"]}]) assert.equal((await call(name,bad)).isError,true);
  const after=await call(name,args);
  assert.ok(!after.isError,JSON.stringify(after.content));
  assert.equal(after.structuredContent.headCommit,candidate);
  assert.equal(after.structuredContent.status,"passed");
  assert.equal(after.structuredContent.files[0].change,"nowPassing");
  assert.equal(after.structuredContent.verifiedPatch,false);
  assert.equal(after.structuredContent.partial,false);
  const one=await call(name,{...args,test:"tests/test_other.py"});
  assert.ok(!one.isError,JSON.stringify(one.content));
  assert.equal(one.structuredContent.reportFiles,2);
  assert.equal(one.structuredContent.partial,true);
  assert.deepEqual(one.structuredContent.files.map(f=>f.change),["unchanged"]);
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_CHANGED\n");
  const scriptChange=commit(2);
  const mismatch=await connect(result.stdout,[...runtime,"--test-candidate",scriptChange]);
  assert.equal((await mismatch.call(name,{...args,candidate:scriptChange})).isError,true);
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_BODY\n");
  writeFileSync(join(root,"sample.yaml"),"count: 3\n");
  const changed=commit(2);
  const stale=await connect(result.stdout,[...runtime,"--test-candidate",changed]);
  assert.equal((await stale.call(name,{...args,candidate:changed})).isError,true);
});

test("a missing fixture stays diagnostic across isolated agent rechecks",async t=>{
  const {root,commit,connect}=setup(t);
  const image=process.env.ALCHEMI_PYTHON_IMAGE;
  const socket=process.env.ALCHEMI_DOCKER_SOCKET;
  writeFileSync(join(root,file),`import unittest
class TestInput(unittest.TestCase):
    def test_PRIVATE_NAME(self):
        open("sample.yaml").close()
`);
  const head=commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",root,"--head",head,"--focus",file]));
  const result=spawnSync(binary,["run-tests",root,"--framework","unittest","--diagnose","--diagnose-inputs",
    "--head",head,"--snapshot-id",snapshotId,"--test",file,"--sandbox-image",image,"--docker-socket",socket],{encoding:"utf8"});
  assert.equal(result.status,1,result.stderr);
  const candidate=commit(5);
  const {call,digest}=await connect(result.stdout,["--test-image",image,"--test-docker-socket",socket,
    "--test-candidate",candidate]);
  const before=await call("alchemi_test_results");
  const after=await call("alchemi_recheck_tests",{reportSha256:digest,candidate});
  for (const response of [before,after]) {
    assert.ok(!response.isError,JSON.stringify(response.content));
    const [f]=response.structuredContent.files;
    assert.equal(f.status,"failed");
    assert.deepEqual(f.missingInputs,[{path:"sample.yaml",kind:"fixture",count:1}]);
    assert.match(f.next.join(" "),/SHA-256/);
    assert.equal(response.structuredContent.verifiedPatch,false);
  }
  assert.equal(after.structuredContent.files[0].change,"unchanged");
});


test("Autopilot compares a fixed candidate and withholds a pass if its test changes",async t=>{
  const fixture=setup(t);
  const {root,headCommit,snapshotId,commit}=fixture;
  const image=process.env.ALCHEMI_PYTHON_IMAGE;
  const socket=process.env.ALCHEMI_DOCKER_SOCKET;
  const result=spawnSync(binary,["run-tests",root,"--framework","unittest","--diagnose","--diagnose-inputs","--failure-lines",
    "--head",headCommit,"--snapshot-id",snapshotId,"--test",file,"--sandbox-image",image,"--docker-socket",socket],
    {encoding:"utf8"});
  assert.equal(result.status,1,result.stderr);
  const source=JSON.parse(result.stdout);
  let downloads=0;
  const acquire=input=>inspect(input,(command,args,settings,timeout)=>{
    assert.equal(command,"git");
    assert.equal(settings.env.GIT_CONFIG_VALUE_0,undefined);
    assert.ok(!existsSync(join(settings.cwd,file)));
    if (args.includes("fetch")) {
      assert.equal(args.at(-2),"https://github.com/sample/shop.git");
      downloads++;
      args[args.length-2]=root;
      settings.env={...settings.env,GIT_ALLOW_PROTOCOL:"file"};
    }
    return run(command,args,settings,timeout);
  });
  const corrected=commit(2);
  const f=schedule(fixture,source,corrected);
  const ok=await f.check(acquire);
  assert.equal(ok.behavior,"passed",JSON.stringify(ok));
  const {call}=await f.open();
  const read=async()=> (await call("alchemi_inbox")).structuredContent.selected;
  const accepted=await read();
  assert.equal(accepted.behavior,"passed");
  assert.equal(accepted.results.files[0].change,"nowPassing");
  assert.equal(accepted.results.verifiedPatch,false);
  assert.equal(downloads,2);
  const compared=await f.check(acquire,[...f.args,"--compare-cases"]);
  assert.equal(compared.behavior,"passed");
  const transitions=await read();
  assert.deepEqual(transitions.results.files[0].caseChange,{nowPassing:1,nowFailing:0,stillFailing:0});
  assert.equal(transitions.results.testReplay.control.failed,1);
  assert.equal(transitions.results.testReplay.original,undefined);
  // Change only the assertion and restore the original bug. Test identities stay the same.
  const text=readFileSync(join(root,file),"utf8").replace("twice(2), 4","twice(2), 6");
  writeFileSync(join(root,file),text);
  const weakened=commit(3);
  const dir=join(f.home,".local/share/alchemi/sample/latest");
  f.write(f.inbox,{...f.data,head:weakened});
  f.write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head:weakened,verdict:"review"}]});
  assert.equal(await read(),undefined);
  const changed=await f.check(acquire);
  assert.equal(changed.behavior,"unverified");
  assert.equal(changed.changedTestFiles,1);
  const check=await read();
  assert.equal(check.results.passed,1);
  assert.equal(check.results.files[0].change,"unverified");
  assert.deepEqual(check.changedTests,[file]);
  assert.equal(check.behavior,"unverified");

  const replay=await f.check(acquire,[...f.args,"--replay-original"]);
  assert.equal(replay.behavior,"failed",JSON.stringify(replay));
  const evidence=await read();
  assert.equal(evidence.behavior,"failed");
  assert.equal(evidence.results.status,"failed");
  assert.deepEqual(evidence.results.testReplay.files,[file]);
  assert.equal(evidence.results.testReplay.currentStatus,"passed");
  assert.equal(evidence.results.testReplay.control.failed,1);
  assert.equal(evidence.results.testReplay.original.failed,1);
  const [detail]=evidence.results.files;
  assert.equal(detail.status,"passed");
  assert.equal(detail.original.status,"failed");
  assert.deepEqual(detail.original.failures,{assertion:1});
  assert.equal(detail.original.observation.failed,1);
  assert.deepEqual(detail.locations,{commit:weakened,lines:[]});
  assert.deepEqual(detail.original.locations,{commit:headCommit,lines:[{line:6,kind:"assertion",count:1}]});
  assert.deepEqual(detail.original.controlLocations,detail.original.locations);
  const protectedRun=await f.check(acquire,[...f.args,"--compare-cases"]);
  assert.equal(protectedRun.behavior,"failed");
  assert.deepEqual((await read()).results.files[0].caseChange,{nowPassing:0,nowFailing:0,stillFailing:1});
  assert.notEqual(detail.change,"nowPassing");

  const agent=await fixture.connect(source,["--test-image",image,"--test-docker-socket",socket,
    "--test-candidate",weakened,"--test-replay-original"]);
  const args={candidate:weakened,reportSha256:agent.digest};
  assert.equal((await agent.call("alchemi_recheck_tests",{...args,test:file})).isError,true);
  const retry=await agent.call("alchemi_recheck_tests",args);
  assert.equal(retry.structuredContent.status,"failed");
  assert.deepEqual(retry.structuredContent.files[0].original,detail.original);
  assert.equal(retry.structuredContent.verifiedPatch,false);
});

test("pinned pytest fixture comparison reaches the agent without changing the baseline gate",async t=>{
  const {root,connect,commit}=setup(t);
  const image=process.env.ALCHEMI_PYTEST_IMAGE;
  const socket=process.env.ALCHEMI_DOCKER_SOCKET;
  writeFileSync(join(root,file),`from pathlib import Path
import pytest
@pytest.mark.parametrize("i", [1,2])
def test_PRIVATE_missing(i):
    assert Path("sample.yaml").read_text().startswith("count")
`);
  const head=commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",root,"--head",head,"--focus",file]));
  const pin=sha(readFileSync(join(root,"sample.yaml")));
  const result=spawnSync(binary,["run-tests",root,"--framework","pytest","--diagnose","--diagnose-inputs","--failure-lines",
    "--head",head,"--snapshot-id",snapshotId,"--test",file,"--sandbox-image",image,"--docker-socket",socket,
    "--input-manifest","--probe-fixture=sample.yaml="+pin],
    {input:JSON.stringify({version:1,pythonPaths:["tests"],fixtures:{}}),encoding:"utf8"});
  assert.equal(result.status,1,result.stderr);
  const candidate=commit(5);
  const {call,digest}=await connect(result.stdout,["--test-image",image,"--test-docker-socket",socket,"--test-candidate",candidate]);
  const a=await call("alchemi_test_results");
  const b=await call("alchemi_recheck_tests",{candidate,reportSha256:digest});
  for (const response of [a,b]) {
    assert.ok(!response.isError,JSON.stringify(response.content));
    const r=response.structuredContent;
    assert.equal(r.status,"failed");
    assert.equal(r.failed,2);
    assert.deepEqual(r.fixtureProbe.fixtures,{"sample.yaml":pin});
    assert.equal(r.fixtureProbe.expanded.passed,2);
    assert.deepEqual(r.files[0].fixtureProbe.change,{nowPassing:2,nowFailing:0,stillFailing:0});
    assert.equal(r.files[0].fixtureProbe.locations.commit,r.headCommit);
    assert.equal(r.verifiedPatch,false);
  }
  assert.equal(b.structuredContent.headCommit,candidate);
});

test("pytest case rechecks distinguish a regression from a simultaneous recovery",async t=>{
  const {root,commit,connect}=setup(t);
  const image=process.env.ALCHEMI_PYTEST_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
  writeFileSync(join(root,file),`from mathlib import twice
def test_PRIVATE_first(): assert twice(2)==4
def test_PRIVATE_second(): assert twice(2)==6
`);
  const head=commit(2);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",root,"--head",head,"--focus",file]));
  const source=spawnSync(binary,["run-tests",root,"--framework","pytest","--diagnose","--head",head,
    "--snapshot-id",snapshotId,"--test",file,"--sandbox-image",image,"--docker-socket",socket],{encoding:"utf8"});
  assert.equal(source.status,1,source.stderr);
  const candidate=commit(3);
  const {call,digest}=await connect(source.stdout,["--test-image",image,"--test-docker-socket",socket,
    "--test-candidate",candidate,"--test-compare-cases"]);
  const args={candidate,reportSha256:digest};
  assert.equal((await call("alchemi_recheck_tests",{...args,test:file})).isError,true);
  const result=await call("alchemi_recheck_tests",args);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.equal(result.structuredContent.status,"failed");
  assert.deepEqual(result.structuredContent.files[0].caseChange,{nowPassing:1,nowFailing:1,stillFailing:0});
  assert.equal(result.structuredContent.verifiedPatch,false);
});

test("agent setup delivers a real pinned regression comparison without runtime access",async t=>{
  const f=setup(t),r=addedTest(f,true),text=JSON.stringify(r)+"\n";
  writeFileSync(f.path,text);
  const tool=fileURLToPath(new URL("../../../tools/alchemi-agent",import.meta.url));
  const config=JSON.parse(execFileSync(tool,["--root",f.root,"--python-comparison",sha(text)+"="+f.path],
    {env:{PATH:process.env.PATH},stdio:["ignore","pipe","pipe"]}));
  const client=new Client({name:"regression",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({...config.mcpServers.alchemi,stderr:"pipe"}));
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const result=await client.callTool({name:"alchemi_python_comparisons",arguments:{}});
  assert(!result.isError);
  assert(!JSON.stringify(result).includes("PRIVATE_"));
  const report=result.structuredContent.reports[0];
  assert.equal(report.inputsMatch,true);
  assert.equal(report.behavior,"unverified");
  assert.equal(report.files[0].changes.nowPassing,1);
  assert.equal(report.files[0].advice.reason,"regression-detected");
  assert.equal(report.files[0].advice.line,5);
  assert.equal(report.files[0].outcome,"distinguished");
});
