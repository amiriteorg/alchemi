import {join,dirname} from "node:path";
import {mkdirSync,readFileSync,symlinkSync,writeFileSync} from "node:fs";
import {sha} from "./selected-fixture.mjs";
import {brief} from "../../../tools/agent-brief.mjs";
import {checkProject} from "../../../tools/autopilot-checks.mjs";

export function schedule(fixture,source=fixture.report,head=source.headCommit) {
  const {root,connect,path}=fixture;
  const home=dirname(root);
  const base=join(home,".local/share/alchemi/sample");
  const scan="scan-"+Date.now()+"-"+"a".repeat(36);
  const folder=join(base,scan);
  mkdirSync(join(folder,"agents"),{recursive:true,mode:0o700});
  symlinkSync(scan,join(base,"latest"));
  const file=join(home,".local/share/alchemi-selected/sample/shop.json");
  const inbox=join(folder,"agents/shop.json");
  const data=brief("sample",{name:"shop",head,verdict:"review",behavior:"unverified",findings:1,blockers:0},
    {findings:[]},undefined,new Date().toISOString());
  const write=(file,value)=>writeFileSync(file,JSON.stringify(value)+"\n");
  write(inbox,data);
  write(join(base,"status.json"),{state:"attention",report:scan,finishedAt:new Date().toISOString()});
  write(join(folder,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head,verdict:"review"}]});
  write(path,source);
  const digest=sha(readFileSync(path));
  const args=["--repo","sample/shop","--id","9","--selection",path,"--sha256",digest,
    "--sandbox-image",source.image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET??"/tmp/unused"];
  const flags=["--inbox",inbox,"--inbox-repo","sample/shop","--inbox-selected",file];
  const check=(analyze,params=args)=>checkProject(params,home,analyze);
  return {args,check,home,file,write,data,inbox,flags,digest,open:()=>connect(source,flags)};
}
