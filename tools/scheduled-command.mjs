// Only the trusted command worker needs the private examples and Docker socket.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {isDeepStrictEqual} from "node:util";
import {commandPlan,checkedCommand} from "../packages/alchemi-mcp/dist/command.js";

export function approveCommand(bytes,digest,image) {
  if (createHash("sha256").update(bytes).digest("hex")!==digest) throw Error("Changed command approval");
  const raw=JSON.parse(bytes);
  if (!bytes.equals(Buffer.from(JSON.stringify(raw,null,2)+"\n"))) throw Error("Expected original CLI output");
  const plan=commandPlan(raw);
  if (plan.image!==image) throw Error("Unapproved command image");
  return plan;
}

export function runCommand({binary,cwd,env},plan,spec,socket) {
  const invoke=(extra,timeout)=>{
    const args=["command-test",cwd,"--head",plan.headCommit,"--sandbox-image",plan.image,"--spec",spec,...extra];
    const child=spawnSync(binary,args,{cwd,env,timeout,killSignal:"SIGKILL",
      maxBuffer:65536,stdio:["ignore","pipe","ignore"]});
    if (child.error || child.status===null) throw Error("Incomplete command job");
    return {code:child.status,report:JSON.parse(child.stdout)};
  };
  // No socket during reconstruction. The CLI repeats the snapshot check before execution.
  const preview=invoke(["--plan"],60000);
  if (preview.code!==0 || !isDeepStrictEqual(preview.report,plan)) throw Error("Command plan changed");
  return invoke(["--snapshot",plan.snapshotId,"--docker-socket",socket],60000+30000*plan.cases.length);
}

export function validateCommand({code,report},approved) {
  const result=checkedCommand(report,code,approved);
  return {code,report:result,behavior:result.behavior};
}
