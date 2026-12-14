import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdirSync,mkdtempSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";
import {test} from "node:test";
import {review} from "./forge-review.mjs";

const server = "https://forge.invalid/company";
const identity = {id:24};
const env = {PATH:process.env.PATH,ALCHEMI_FORGE_TOKEN:"test-only"};
const file = "price.mjs";
const read = path=>readFileSync(path,"utf8");
const fixture = version=>read("fixtures/test-replay/"+version+"/"+file);

function setup(t,forge,runtime=false) {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-forge-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project");
  const lab = forge==="gitlab";
  const repo = lab?"work/group/demo":"work/demo";
  const api = server+(lab?"/api/v4":"/api/v1");
  const project = lab?"/projects/work%2Fgroup%2Fdemo":"/repos/work/demo";
  const pull = project+(lab?"/merge_requests/8":"/pulls/8");
  const branches = project+(lab?"/repository/branches/":"/branches/");
  const list = lab?pull+"/notes":project+"/issues/8/comments";
  const source = "feature/discount";
  const git = (...args)=>execFileSync("git",args,{cwd:root,env:{PATH:env.PATH},encoding:"utf8"}).trim();
  mkdirSync(root);
  git("init","-q");
  function commit(value) {
    writeFileSync(join(root,file),value);
    git("add",".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
    return git("rev-parse","HEAD");
  }
  if (runtime) writeFileSync(join(root,"price.test.mjs"),read("fixtures/test-replay/base/test/price.test.mjs").replace("../price","./price"));
  const base = commit(fixture("base"));
  let head;
  const push = value=>{
    head = commit(value);
    writeFileSync(join(root,file),"PRIVATE_WORKING_TREE");
  };
  push(fixture("change"));
  const comments = [];
  const statuses = [];
  const writes = [];
  const requests = [];
  const author = lab?"author":"user";
  let before = ()=>{};
  let after = ()=>{};
  const request = async (url,o)=>{
    assert.ok(url.startsWith(api+"/"));
    assert.equal(o.redirect,"error");
    assert.equal(lab?o.headers["PRIVATE-TOKEN"]:o.headers.Authorization,lab?"test-only":"token test-only");
    const path = url.slice(api.length);
    const [endpoint,params] = path.split("?");
    const query = new URLSearchParams(params);
    requests.push(endpoint);
    const override = before(endpoint,o.method);
    if (override) return override;
    const statusPath = project+"/statuses/"+head;
    let data;
    const headers = {};
    if (o.method==="GET") {
      if (endpoint==="/user") data = identity;
      else if (lab && endpoint===project) data = {id:17,path_with_namespace:repo};
      else if (endpoint===pull) data = lab ?
        {state:"opened",iid:8,project_id:17,source_project_id:17,target_project_id:17,sha:head,
          source_branch:source,target_branch:"main"} :
        {state:"open",number:8,base:{ref:"main",sha:base,repo:{full_name:repo}},
          head:{ref:source,sha:head,repo:{full_name:repo}}};
      else if (endpoint===branches+"feature%2Fdiscount") data={name:source,commit:{id:head}};
      else if (endpoint===branches+"main") data={name:"main",commit:{id:base}};
      else if (endpoint===list) {
        if (lab) {
          const i = Number(query.get("page"))-1;
          assert.equal(query.get("per_page"),"100");
          data = comments.slice(i*100,i*100+100);
          if ((i+1)*100<comments.length) headers["x-next-page"]=String(i+2);
        } else data=comments;
      } else {
        if (lab) {
          assert.equal(endpoint,project+"/repository/commits/"+head+"/statuses");
          assert.equal(query.get("ref"),source);
          assert.equal(query.get("name"),"alchemi/review-8");
        } else assert.equal(endpoint,statusPath);
        data=statuses.filter(s=>s.sha===head);
      }
    } else {
      assert.doesNotMatch(o.body,/test-only|PRIVATE_|return items|PRICE case|bulk discount|10 \? 4/);
      const input = JSON.parse(o.body);
      if (endpoint===statusPath) {
        assert.equal(o.method,"POST");
        assert.equal(lab?input.name:input.context,"alchemi/review-8");
        if (lab) assert.equal(input.ref,source);
        data = {...input,sha:head,status:input.state,[lab?"author":"creator"]:identity};
        statuses.unshift(data);
      } else if (o.method==="POST") {
        assert.equal(endpoint,list);
        data = {id:513,[author]:identity,body:input.body};
        comments.push(data);
      } else {
        assert.equal(o.method,lab?"PUT":"PATCH");
        assert.equal(endpoint,lab?list+"/513":project+"/issues/comments/513");
        data = comments.find(c=>c.id===513);
        data.body=input.body;
      }
      writes.push(o.method+" "+endpoint);
    }
    const result = structuredClone(data);
    after(endpoint,result,o.method);
    return Response.json(result,{status:o.method==="POST"?201:200,headers});
  };
  let n=0;
  let output;
  const run = (extra=[],publish=true,environment=env)=>{
    output = join(dir,"result-"+(++n));
    const args = ["--root",root,"--output",output,"--head",head,"--base",base,
      "--server",server,"--forge",forge,"--pr","8","--bot-id","24","--repo",repo,...extra];
    if (publish) args.push("--publish");
    return review(args,environment,request);
  };
  return {run,push,root,comments,statuses,writes,requests,list,author,pull,project,
    before:fn=>{before=fn;},after:fn=>{after=fn;},output:()=>output,
    report:()=>JSON.parse(read(join(output,"review.json"))),
    sarif:()=>JSON.parse(read(join(output,"review.sarif"))).runs[0]};
}

for (const forge of ["forgejo","gitlab"]) {
  const lab = forge==="gitlab";
  const failure = lab?"failed":"failure";
  test(forge+" preserves local CI artifacts, updates one owned comment and deduplicates retries",async t=>{
    const f = setup(t,forge);
    const preview = await f.run([],false,{PATH:env.PATH});
    assert.equal(preview.code,0);
    assert.match(preview.body,/Static review only/);
    assert.equal(f.requests.length,0);
    assert.equal(f.sarif().properties.behavior,"unverified");
    const prior = f.output();
    await assert.rejects(f.run(["--output",prior]),/new CI artifact/);
    assert.equal(f.requests.length,0);
    for (let i=0;i<101;i++) f.comments.push({[f.author]:{id:77},id:i+1,body:preview.body});
    assert.deepEqual(await f.run(),preview);
    assert.deepEqual(await f.run(),preview);
    assert.equal(f.writes.length,2);
    assert.equal(f.statuses[0].status,"success");
    f.push("export const other=1;\n");
    const result = await f.run(["--max-reviews","2"]);
    assert.equal(result.code,1);
    assert.ok(f.sarif().results.length>0);
    assert.match(result.body,/change.removed-/);
    assert.equal(f.comments.length,102);
    assert.match(f.comments.at(-1).body,/runs=2/);
    assert.equal(f.statuses[0].status,failure);
    assert.deepEqual(await f.run(["--max-reviews","2"]),result);
    assert.equal(f.writes.length,4);
    f.push("export const another=2;\n");
    await assert.rejects(f.run(["--max-reviews","2"]),/budget/);
    assert.equal(f.writes.length,4);
    assert.equal(read(join(f.root,file)),"PRIVATE_WORKING_TREE");
  });

  test(forge+" never publishes stale, forked, Alchemi branch or unowned reviews",async t=>{
    const f = setup(t,forge);
    for (const change of [
      (p,r)=>{if (p==="/user") r.id=20;},
      (p,r)=>{if (p===f.pull) r.state="closed";},
      (p,r)=>{if (p===f.pull) {if (lab) r.source_project_id=99; else r.head.repo.full_name="fork/demo";}},
      (p,r)=>{if (p===f.pull) {if (lab) r.source_branch="alchemi/fix"; else r.head.ref="alchemi/fix";}},
      (p,r)=>{if (p.endsWith("/branches/main")) r.commit.id="0".repeat(40);},
    ]) {
      f.after(change);
      await assert.rejects(f.run(),/Unexpected forge|same-project|branch moved/);
    }
    assert.deepEqual(f.writes,[]);
  });

  test(forge+" recovers a missing status, checks ownership and rejects competing edits",async t=>{
    const f = setup(t,forge);
    f.before((path,method)=>method==="POST" && path.includes("/statuses/")?new Response(null,{status:409}):null);
    await assert.rejects(f.run(),/refused/);
    assert.equal(f.comments.length,1);
    assert.equal(f.statuses.length,0);
    f.before(()=>{});
    await f.run(["--max-reviews","1"]);
    assert.equal(f.writes.length,2);
    assert.match(f.comments[0].body,/runs=1/);
    let read=0;
    f.after((p,r)=>{if (p===f.list && ++read===2) r[0].body=r[0].body.replace("Static","Changed");});
    await assert.rejects(f.run(),/Concurrent/);
    f.after(()=>{});
    f.comments.push({...f.comments[0],id:99});
    await assert.rejects(f.run(),/Ambiguous/);
    f.comments.pop();
    f.comments[0].body=f.comments[0].body.split("\n").slice(0,-1).join("\n");
    await assert.rejects(f.run(),/counter/);
    assert.equal(f.writes.length,2);
  });

  test(forge+" withholds status if the head changes during publication",async t=>{
    const f = setup(t,forge);
    f.after((path,r)=>{
      if (path===f.pull && f.writes.length) {
        if (lab) r.sha="b".repeat(40);
        else r.head.sha="b".repeat(40);
      }
    });
    await assert.rejects(f.run(),/same-project/);
    assert.equal(f.writes.length,1);
    assert.equal(f.statuses.length,0);
  });

  test(forge+" incomplete evidence fails the job and cannot post success",async t=>{
    const f = setup(t,forge);
    f.push("export const broken = ;\n");
    const result = await f.run();
    assert.equal(result.code,2);
    assert.equal(f.report().verdict,"incomplete");
    assert.equal(f.statuses[0].status,failure);
    assert.equal(f.sarif().invocations[0].executionSuccessful,false);
  });

  if (process.env.ALCHEMI_FORGE_RUNTIME==="1") {
    test(forge+" isolated contract blocks a pricing regression with no static finding",async t=>{
      const f = setup(t,forge,true);
      assert.equal((await f.run()).code,0);
      const args = ["--spec",resolve("fixtures/bisect/contract.json"),"--sandbox-image",
        process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET];
      const result = await f.run(args);
      assert.equal(result.code,1);
      assert.equal(f.report().findings.length,0);
      assert.equal(f.report().behavior,"failed");
      assert.match(result.body,/Behavior \*\*failed\*\*/);
      assert.equal(f.statuses[0].status,failure);
      assert.equal(f.comments.length,1);
      assert.equal(f.sarif().properties.behavior,"failed");
    });
  }
}

test("untrusted origins, missing token, in-tree outputs, partial runtime and pause fail before transport", async t=>{
  const f = setup(t,"gitlab");
  for (const extra of [["--server","http://forge.invalid"],["--server","https://user@forge.invalid"],
    ["--server","https://forge.invalid?test"],["--repo","owner/../target"],["--max-reviews","0"],
    ["--output",join(f.root,"reports")],["--spec",resolve("fixtures/bisect/contract.json")]]) {
    await assert.rejects(f.run(extra));
  }
  await assert.rejects(f.run([],true,{PATH:env.PATH}));
  await assert.rejects(f.run([],true,{...env,ALCHEMI_PAUSED:"true"}),/paused/);
  assert.equal(f.requests.length,0);
});
