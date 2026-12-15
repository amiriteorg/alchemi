// Operator job only. The scanner, project and MCP clients never choose a command.
import {spawnSync} from "node:child_process";
import {integrationPlan,validateIntegration} from "../packages/alchemi-mcp/dist/integration.js";
import {selectedSnapshot} from "../packages/alchemi-mcp/dist/scheduled.js";

export function approveIntegration(bytes,pin,repository,id,image,helpers,packages) {
  const raw=JSON.parse(bytes);
  if (!bytes.equals(Buffer.from(JSON.stringify(raw)+"\n"))) throw Error("Expected compact plan");
  const p=integrationPlan(raw,pin);
  if (p.repository!==repository || p.id!==id || p.image!==image ||
      p.generatedHelpers!==helpers || !!p.manifest.packageFiles!==packages) throw Error("Different job settings");
  return raw;
}

export function runIntegration({binary,cwd,env},p,socket) {
  const invoke=(args,input,timeout)=>{
    const result=spawnSync(binary,args,{cwd,env,input,timeout,killSignal:"SIGKILL",
      maxBuffer:1024*1024,stdio:["pipe","pipe","ignore"]});
    if (result.error || result.status===null) throw Error("Incomplete integration job");
    return {code:result.status,report:JSON.parse(result.stdout)};
  };
  const paths=p.tests.map(t=>t.test);
  const plan=invoke(["test-plan",cwd,"--head",p.headCommit,...paths.map(t=>"--focus="+t)],undefined,60000);
  if (plan.code!==0 || selectedSnapshot(plan.report,p.headCommit,paths)!==p.snapshotId)
    throw Error("Different committed snapshot");
  const input=JSON.stringify(p.manifest);
  return p.tests.map(({test,collected})=>invoke([
    "run-tests",cwd,"--head",p.headCommit,"--snapshot-id",p.snapshotId,"--framework",p.framework,
    "--test="+test,"--min-tests",String(collected),"--diagnose","--diagnose-inputs","--failure-lines",
    "--input-manifest","--sandbox-image",p.image,"--docker-socket",socket,
    ...(p.pythonRoot?["--python-root="+p.pythonRoot]:[]),...(p.generatedHelpers?["--generated-helpers"]:[]),
  ],input,180000));
}

export {validateIntegration};
