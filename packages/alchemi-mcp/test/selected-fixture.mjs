import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";

const server = fileURLToPath(new URL("../dist/server.js", import.meta.url));
export const binary = fileURLToPath(new URL("../../../target/release/alchemi", import.meta.url));
const image = "sha256:"+"b".repeat(64);
export const sha = bytes => createHash("sha256").update(bytes).digest("hex");
export const file = "tests/test_math.py";

export function setup(t) {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-results-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project");
  mkdirSync(join(root,"tests"),{recursive:true});
  const git = (...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}}).toString().trim();
  git("init","-q");
  writeFileSync(join(root,file),`import unittest
from mathlib import twice
class TestMath(unittest.TestCase):
    def test_PRIVATE_NAME(self):
        print('PRIVATE_LOG')
        self.assertEqual(twice(2), 4, 'PRIVATE_FAILURE')
`);
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_BODY\n");
  writeFileSync(join(root,"sample.yaml"),"count: 2\n");
  function commit(value) {
    writeFileSync(join(root,"mathlib.py"),"def twice(n): return n * "+value+"\n");
    git("add",".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
    return git("rev-parse","HEAD");
  }
  writeFileSync(join(root,"tests/test_other.py"),`import unittest
class TestOther(unittest.TestCase):
    def test_one(self):
        self.assertTrue(True)
`);
  const headCommit=commit(3);
  const {snapshotId} = JSON.parse(execFileSync(binary,["test-plan",root,"--head",headCommit,"--focus",file]));
  const first={suiteId:"1".repeat(64),collected:1,failed:1,skipped:0,failureId:"1".repeat(64)};
  const diagnostic={state:"repeated",failures:{assertion:1},next:["PRIVATE_UNTRUSTED"]};
  const report={version:1,framework:"unittest",backend:"docker",image,diagnose:true,headCommit,
    snapshotId,selectionId:"2".repeat(64),fixtures:{},minTests:1,status:"failed",
    tests:[{test:file,status:"failed",first,second:first,diagnostics:diagnostic}]};
  const path = join(dir,"report.json");
  async function connect(data=report,args=[],location=path) {
    const raw = typeof data==="string"?data:JSON.stringify(data)+"\n";
    writeFileSync(location,raw);
    const digest=sha(raw);
    const client = new Client({name:"diagnostics",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",
      args:[server,"--root",root,"--test-report",location,"--test-report-sha256",digest,...args]}));
    async function call(name,inputs={}) {
      const result=await client.callTool({name,arguments:inputs});
      assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
      return result;
    }
    return {client,call,digest};
  }
  return {root,headCommit,snapshotId,report,commit,connect,path};
}
