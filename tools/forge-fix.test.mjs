// The REST responses are simulated. Proof uses Docker and the remote uses real git-receive-pack.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";
import {test} from "node:test";
import {fix} from "./forge-fix.mjs";

const server = "https://forge.invalid:8443/company";
const source = "feature/discount";
const controlled = process.env.ALCHEMI_CONTROLLED_FIX_TEST==="1";
function setup(t,forge) {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-receive-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const env = {PATH:process.env.PATH,ALCHEMI_FIX_TOKEN:"testing-only"};
  const root = join(dir,"project");
  let image = process.env.ALCHEMI_SANDBOX_IMAGE;
  let socket = process.env.ALCHEMI_DOCKER_SOCKET;
  if (controlled) {
    // PR CI reuses the CLI's fixed replies. Never execute fixture code on the host.
    writeFileSync(join(dir,"docker"),readFileSync("crates/alchemi-cli/tests/fix-runner.sh"),{mode:0o700});
    writeFileSync(join(dir,"queue"),"50\n40\n40\n");
    env.PATH = dir+":"+env.PATH;
    image = "sha256:"+"a".repeat(64);
    socket = join(dir,"fixture.sock");
  }
  const remote = join(dir,"remote.git");
  const state = join(dir,"state");
  mkdirSync(state);
  cpSync("fixtures/test-replay/base",root,{recursive:true});
  const run = (args,input)=>execFileSync("git",args,{cwd:root,env:{PATH:env.PATH},input,stdio:["pipe","pipe","pipe"]});
  const git = (...args)=>run(args).toString().trim();
  const rev = ref=>git("-C",remote,"rev-parse",ref);
  git("init","-q","-b","main");
  writeFileSync(join(root,"private.txt"),"KEEP_ME");
  function commit() {
    git("add",".");
    git("update-index","--chmod=+x","price.mjs");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","commit","-qm","fixture");
    return git("rev-parse","HEAD");
  }
  const base = commit();
  git("switch","-qc",source);
  cpSync("fixtures/test-replay/change/price.mjs",join(root,"price.mjs"));
  const head = commit();
  git("clone","-q","--bare","--no-local",root,remote);
  writeFileSync(join(root,"price.mjs"),"PRIVATE_DIRTY");
  const branch = "alchemi/fix-8-"+head;
  const ref = "refs/heads/"+branch;
  const lab = forge==="gitlab";
  const repo = lab?"work/group/demo":"work/demo";
  const api = server+(lab?"/api/v4":"/api/v1");
  const project = lab?"/projects/work%2Fgroup%2Fdemo":"/repos/work/demo";
  const pulls = project+(lab?"/merge_requests":"/pulls");
  const branches = project+(lab?"/repository/branches/":"/branches/");
  const writes = [];
  const simulate = {};
  const request = async (url,o)=>{
    assert.equal(o.redirect,"error");
    const gitUrl = server+"/"+repo+".git/";
    if (url.startsWith(gitUrl)) {
      assert.equal(o.headers.Authorization,"Basic "+Buffer.from("bot:testing-only").toString("base64"));
      const send = o.method==="POST";
      const type = "application/x-git-receive-pack-"+(send?"result":"advertisement");
      assert.equal(o.headers.Accept,type);
      let bytes;
      if (!send) {
        assert.equal(o.method,"GET");
        assert.equal(url,gitUrl+"info/refs?service=git-receive-pack");
        if (simulate.collision) git("-C",remote,"update-ref",ref,base);
        bytes = Buffer.concat([Buffer.from("001f# service=git-receive-pack\n0000"),
          run(["receive-pack","--stateless-rpc","--advertise-refs",remote])]);
        if (simulate.pause) writeFileSync(join(state,"PAUSED"),"pause");
        if (simulate.truncated) bytes = bytes.subarray(0,-1);
      } else {
        writes.push("create");
        assert.equal(url,gitUrl+"git-receive-pack");
        assert.equal(o.headers["Content-Type"],"application/x-git-receive-pack-request");
        const len = parseInt(o.body.toString("ascii",0,4),16);
        const line = o.body.toString("ascii",4,len);
        assert.equal(line,"0".repeat(40)+" "+line.slice(41,81)+" "+ref+"\0report-status\n");
        assert.equal(o.body.toString("ascii",len,len+8),"0000PACK");
        // Exactly the commit, new root tree and changed blob, no other project content.
        assert.equal(o.body.readUInt32BE(len+12),3);
        if (simulate.race) git("-C",remote,"update-ref",ref,head);
        bytes = run(["receive-pack","--stateless-rpc",remote],o.body);
        if (simulate.reroute) git("-C",remote,"update-ref",ref,base);
      }
      return new Response(bytes,{headers:{"Content-Type":type}});
    }
    assert.ok(url.startsWith(api+"/"));
    assert.equal(lab?o.headers["PRIVATE-TOKEN"]:o.headers.Authorization,lab?"testing-only":"token testing-only");
    const path = url.slice(api.length);
    const tip = (ref,sha)=>({ref,sha,repo:{full_name:repo}});
    const review = (number,from,to)=>lab?
      {state:"opened",iid:number,project_id:17,source_project_id:17,target_project_id:17,
        sha:rev(from),source_branch:from,target_branch:to}:
      {state:"open",number,head:tip(from,rev(from)),base:tip(to,rev(to))};
    let data;
    if (o.method==="POST") {
      assert.equal(path,pulls);
      writes.push("stack");
      const body = JSON.parse(o.body);
      assert.ok((lab?body.description:body.body).startsWith(lab?"Repair for !8 ":"Repair for #8 "));
      assert.equal(lab?body.source_branch:body.head,branch);
      assert.equal(lab?body.target_branch:body.base,source);
      assert.doesNotMatch(o.body,/KEEP_ME|PRIVATE_|testing-only|return items|PRICE case/);
      data = review(9,branch,source);
      if (simulate.wrongStack) data.state="closed";
    } else {
      assert.equal(o.method,"GET");
      if (path==="/user") data={id:24,username:"bot",login:"bot"};
      else if (lab && path===project) data={id:17,path_with_namespace:repo};
      else if (path===pulls+"/8") {
        data=review(8,source,"main");
        if (simulate.fork) {
          if (lab) data.source_project_id=99;
          else data.head.repo.full_name="fork/demo";
        }
      } else if (path.startsWith(branches)) {
        const name = decodeURIComponent(path.slice(branches.length));
        data={name,commit:{id:rev(name),message:simulate.loop?"Alchemi-Fix: prior":"fixture"}};
        if (simulate.stale && name==="main" && readdirSync(state).length) data.commit.id=head;
      } else assert.fail("Unexpected endpoint");
    }
    return Response.json(data,{status:o.method==="POST"?201:200});
  };
  const args = ["--root",root,"--head",head,"--spec",resolve("fixtures/bisect/contract.json"),
    "--finding","PRICE case 1","--sandbox-image",image,
    "--docker-socket",socket];
  const publish = (mode="stacked-pr",extra=[])=>fix([...args,"--mode",mode,"--forge",forge,"--repo",repo,
    "--pr","8","--bot-id","24","--base",base,"--state",state,"--server",server,...extra],env,request);
  return {args,env,writes,simulate,rev,head,base,branch,publish,state,root,repo};
}

for (const forge of ["gitlab","forgejo"]) {
  for (const mode of ["branch-commit","stacked-pr"]) {
    test(forge+" "+mode+" preserves the entire tree and original tips",async t=>{
      const f = setup(t,forge);
      const result = await f.publish(mode);
      assert.equal(result.code,0);
      assert.doesNotMatch(result.body,/PRIVATE_|testing-only|return items|PRICE case/);
      const {commit,branch,url,diffId} = JSON.parse(result.body);
      assert.equal(branch,f.branch);
      assert.equal(f.rev(branch),commit);
      assert.equal(f.rev(source),f.head);
      assert.equal(f.rev("main"),f.base);
      assert.equal(f.rev(commit+"^"),f.head);
      assert.equal(f.rev(commit+"^{tree}"),f.rev(f.base+"^{tree}"));
      assert.match(diffId,/^[a-f0-9]{64}$/);
      const lab = forge==="gitlab";
      const link = mode==="branch-commit"?"/commit/"+commit:lab?"/merge_requests/9":"/pulls/9";
      assert.equal(url,server+"/"+f.repo+(lab?"/-":"")+link);
      assert.deepEqual(f.writes,mode==="branch-commit"?["create"]:["create","stack"]);
      assert.equal(readFileSync(join(f.root,"price.mjs"),"utf8"),"PRIVATE_DIRTY");
    });
  }
  test(forge+" rejects forks and loops before consuming attempts",async t=>{
    const f = setup(t,forge);
    f.simulate.fork=true;
    await assert.rejects(f.publish(),/same-project/);
    f.simulate.fork=false;
    f.simulate.loop=true;
    await assert.rejects(f.publish(),/previous Alchemi/);
    assert.deepEqual(readdirSync(f.state),[]);
    assert.deepEqual(f.writes,[]);
  });
}
for (const [scenario,reason] of Object.entries({
  collision:/exists/,race:/did not confirm/,pause:/paused/,truncated:/Invalid Git packet/,
  stale:/branch moved/,reroute:/Unexpected fix branch/,wrongStack:/Unexpected stacked review/,
})) {
  test("GitLab stops on "+scenario,async t=>{
    const f = setup(t,"gitlab");
    f.simulate[scenario]=true;
    await assert.rejects(f.publish(),reason);
    const sent = ["race","reroute","wrongStack"].includes(scenario);
    assert.deepEqual(f.writes,scenario==="wrongStack"?["create","stack"]:sent?["create"]:[]);
    if (scenario==="race") assert.equal(f.rev(f.branch),f.head);
    if (scenario==="collision") assert.equal(f.rev(f.branch),f.base);
    assert.equal(f.rev(source),f.head);
  });
}
test("a rejected proof consumes budget, publishes nothing and respects subgroup controls",async t=>{
  const f = setup(t,"gitlab");
  const control = action=>JSON.parse(execFileSync("target/release/alchemi",
    ["autopilot",action,"--state",f.state,"--repo",f.repo,"--pr","8"]));
  control("pause");
  await assert.rejects(f.publish(),/paused/);
  control("resume");
  const args = f.args;
  args[args.indexOf("PRICE case 1")]="MISSING case 1";
  assert.deepEqual(await f.publish("stacked-pr",["--max-attempts","3"]),{code:1,body:""});
  assert.equal(control("status").reservedAttempts,3);
  await assert.rejects(f.publish(),/budget/);
  assert.deepEqual(f.writes,[]);
});
test("local preview requires neither credentials nor forge access",async t=>{
  const {args,env} = setup(t,"forgejo");
  const result = await fix(args,{PATH:env.PATH},()=>assert.fail("Unexpected network"));
  assert.equal(result.code,0);
  assert.match(result.body,/^\+.*items >= 10/m);
});
