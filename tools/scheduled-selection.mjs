// Loaded only by the optional trusted test job. Use the same bounded
// selection, configuration and comparison as the local MCP recheck.
import {createHash} from "node:crypto";
import {spawnSync} from "node:child_process";
import {checkedReplay,parseSelected,replaySelected} from "../packages/alchemi-mcp/dist/selected.js";
import {compareSelection,selectedSnapshot} from "../packages/alchemi-mcp/dist/scheduled.js";

export function approve(bytes,digest,image) {
  if (createHash("sha256").update(bytes).digest("hex")!==digest) throw Error("Changed approval");
  const raw=JSON.parse(bytes);
  if (!bytes.equals(Buffer.from(JSON.stringify(raw)+"\n"))) throw Error("Expected compact CLI report");
  const a=parseSelected(raw);
  if (a.packageFiles) throw Error("Package inputs require an explicit operator run");
  if (a.generatedHelpers) throw Error("Generated helpers require an explicit operator run");
  if (a.backend!=="docker" || a.image!==image || !/^(?!0{40}$)[a-f0-9]{40}$/.test(a.headCommit))
    throw Error("Different runtime");
  return a;
}

export function runSelection({binary,cwd,env},approved,head,socket,originals=false) {
  const paths=approved.tests.map(f=>f.test);
  const invoke=(command,args,input,timeout=60000)=>{
    const child=spawnSync(command,args,{cwd,env,input,timeout,killSignal:"SIGKILL",
      maxBuffer:1024*1024,stdio:["pipe","pipe","ignore"]});
    if (child.error || child.status===null) throw Error("Incomplete guest");
    return child;
  };
  const snapshotAt=commit=>{
    const result=invoke(binary,["test-plan",cwd,"--head",commit,...paths.map(p=>"--focus="+p)]);
    if (result.status!==0) throw Error("Missing test files");
    return selectedSnapshot(JSON.parse(result.stdout),commit,paths);
  };
  if (snapshotAt(approved.headCommit)!==approved.snapshotId) throw Error("Approval mismatch");
  const snapshot=head===approved.headCommit ? approved.snapshotId : snapshotAt(head);
  const diff=invoke("git",["diff","--no-ext-diff","--no-textconv","--no-renames","--name-only","-z",
    approved.headCommit,head,"--",...paths.map(p=>":(literal)"+p)]);
  if (diff.status!==0) throw Error("Cannot compare test files");
  const files=new Set(diff.stdout.toString("utf8").split("\0"));
  const changedTests=paths.filter(p=>files.has(p));
  const {args,stdin,timeout}=replaySelected(cwd,approved,head,snapshot,socket,originals);
  const {status:code,stdout}=invoke(binary,args,stdin,timeout);
  const report=JSON.parse(stdout);
  if (report.snapshotId!==snapshot) throw Error("Wrong candidate snapshot");
  return {code,report,changedTests};
}

export function validateRun({code,report,changedTests},approved,head,digest,originals=false) {
  const verified=checkedReplay(report,code,approved,head,report.snapshotId,undefined,originals);
  const {behavior}=compareSelection(verified,approved,digest,changedTests);
  return {code,report:verified,changedTests,behavior,...(originals && {replayOriginal:true}),...(originals==="cases" && {compareCases:true})};
}
