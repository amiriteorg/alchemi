// Trusted worker only. Reconstruct the CLI plan before granting Docker access.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {checkRust,parseRust,repeatedBuildOom,rustInvocation} from "../packages/alchemi-mcp/dist/rust.js";

export function approveRust(bytes,digest,image) {
  if (createHash("sha256").update(bytes).digest("hex")!==digest) throw Error("Changed approval");
  const raw=JSON.parse(bytes);
  if (!bytes.equals(Buffer.from(JSON.stringify(raw,null,2)+"\n"))) throw Error("Expected original CLI output");
  const approved=parseRust(raw);
  if (approved.headCommit.length!==40 || approved.image!==image) throw Error("Different runtime or revision");
  return approved;
}

export function runRust({binary,cwd,env},approved,socket) {
  const invoke=endpoint=>{
    const {args,timeout}=rustInvocation(cwd,approved,endpoint);
    const child=spawnSync(binary,args,{cwd,env,timeout,killSignal:"SIGKILL",
      maxBuffer:1024*1024,stdio:["ignore","pipe","ignore"]});
    if (child.error || child.status===null) throw Error("Incomplete Rust job");
    return {code:child.status,report:JSON.parse(child.stdout)};
  };
  const plan=invoke();
  checkRust(plan.report,plan.code,approved,false);
  return invoke(socket);
}

export function validateRust(trial,approved) {
  const report=checkRust(trial.report,trial.code,approved,true);
  return {code:trial.code,report,behavior:report.behavior};
}

export function rustJobSummary(report) {
  return {reason:report.reason,earlyReturns:report.returnProbe?.returnedEarly.length,buildOom:repeatedBuildOom(report)};
}
