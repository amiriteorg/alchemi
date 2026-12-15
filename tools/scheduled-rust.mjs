// Trusted worker only. Reconstruct the CLI plan before granting Docker access.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {isDeepStrictEqual} from "node:util";
import {checkRust,checkRustPair,parseRustApproval,repeatedBuildOom,rustInvocation} from "../packages/alchemi-mcp/dist/rust.js";

export function approveRust(bytes,digest,image,compareImage) {
  if (createHash("sha256").update(bytes).digest("hex")!==digest) throw Error("Changed approval");
  const raw=JSON.parse(bytes);
  if (!bytes.equals(Buffer.from(JSON.stringify(raw,null,2)+"\n"))) throw Error("Expected original CLI output");
  const approved=parseRustApproval(raw);
  const primary=approved.original??approved;
  if (primary.headCommit.length!==40 || primary.image!==image || approved.alternative?.image!==compareImage) throw Error("Different runtime or revision");
  return approved;
}

export function runRust({binary,cwd,env},approved,socket) {
  const invoke=endpoint=>{
    const {args,timeout}=rustInvocation(cwd,approved.original??approved,endpoint);
    const other=approved.alternative;
    if (other) args.push("--compare-image",other.image,"--compare-snapshot",other.snapshotId);
    const child=spawnSync(binary,args,{cwd,env,timeout:other?2*timeout:timeout,killSignal:"SIGKILL",
      maxBuffer:(other?2:1)*1024*1024,stdio:["ignore","pipe","ignore"]});
    if (child.error || child.status===null) throw Error("Incomplete Rust job");
    return {code:child.status,report:JSON.parse(child.stdout)};
  };
  const plan=invoke();
  if (approved.alternative) {
    if (plan.code!==0 || !isDeepStrictEqual(plan.report,approved)) throw Error("Different comparison plan");
  } else checkRust(plan.report,plan.code,approved,false);
  return invoke(socket);
}

export function validateRust(trial,approved) {
  const report=approved.alternative?checkRustPair(trial.report,trial.code,approved):checkRust(trial.report,trial.code,approved,true);
  return {code:trial.code,report,behavior:report.behavior};
}

export function rustJobSummary(report) {
  if (report.alternative) return {reason:report.comparison.status,
    original:rustJobSummary(report.original),alternative:rustJobSummary(report.alternative)};
  return {reason:report.reason,earlyReturns:report.returnProbe?.returnedEarly.length,buildOom:repeatedBuildOom(report)};
}
