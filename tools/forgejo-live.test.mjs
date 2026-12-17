// Optional integration test. The forge, fixtures and ephemeral credentials stay on
// container loopback. Only synthetic Git data and forge replies cross the boundary.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdirSync,mkdtempSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";
import {test} from "node:test";
import {fix} from "./forge-fix.mjs";
import {review} from "./forge-review.mjs";
import {poll} from "./forgejo-poll.mjs";

const image = process.env.ALCHEMI_FORGEJO_IMAGE;
const delivery = process.env.ALCHEMI_FORGE_FIX_LIVE==="1";
test(delivery?"real Forgejo receives a proven Git pack and opens a stacked PR":"real Forgejo creates one comment, deduplicates delivery and updates on push", async t=>{
  assert.match(image,/^sha256:[a-f0-9]{64}$/);
  const dir = mkdtempSync(join(tmpdir(),"alchemi-forgejo-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const docker = (...args)=>execFileSync("docker",args,{timeout:60000});
  const container = docker("run","-d","--rm","--network","none","--memory","1g","--pids-limit","256",
    "-e","FORGEJO__security__INSTALL_LOCK=true","-e","FORGEJO__server__DISABLE_SSH=true",
    "-e","FORGEJO__actions__ENABLED=false","-e","FORGEJO__service__DISABLE_REGISTRATION=true",
    image).toString().trim();
  t.after(()=>docker("stop","-t","2",container));
  const inside = (...args)=>docker("exec",container,...args);
  inside("sh","-ec",[
    "umask 077",
    "curl -fs --retry 20 --retry-connrefused --retry-delay 1 http://127.0.0.1:3000/api/v1/version >/dev/null",
    "forgejo admin user create --username reviewer --email reviewer@example.invalid --random-password --must-change-password=false >/dev/null",
    "for name in provisioning review; do",
    "  scopes=write:repository,write:issue,read:user",
    "  if [ \"$name\" = provisioning ]; then scopes=write:repository,write:user; fi",
    "  token=$(forgejo admin user generate-access-token --username reviewer --token-name \"$name\" --scopes \"$scopes\" --raw)",
    "  printf 'Authorization: token %s\\n' \"$token\" > /tmp/\"$name\"",
    "  if [ \"$name\" = review ]; then printf 'user = \"reviewer:%s\"\\n' \"$token\" >/tmp/git-auth; fi",
    "done",
  ].join("\n"));

  const path = "/repos/reviewer/fixture";
  const api = (suffix,method,body,account="review")=>{
    const args = ["curl","-sS","-D","/tmp/headers","--max-time","15","-H","@/tmp/"+account,
      "-H","Content-Type: application/json","-X",method,"-w","\n%{http_code}"];
    if (body) args.push("--data-binary",body);
    const raw = inside(...args,"http://127.0.0.1:3000/api/v1"+suffix).toString();
    const status = Number(raw.slice(-3));
    assert.ok(status>=200 && status<300,method+" "+suffix+" returned "+status);
    const headers={};
    if (suffix.startsWith(path+"/pulls?")) {
      const total=inside("sh","-ec","grep -i '^x-total-count:' /tmp/headers | cut -d: -f2").toString().trim();
      if (total) headers["x-total-count"]=total;
    }
    return new Response(raw.slice(0,-4),{status,headers});
  };
  const writes = [];
  const request = (url,options)=>{
    const prefix = "https://forge.invalid/api/v1";
    assert.ok(url.startsWith(prefix+"/"));
    const suffix = url.slice(prefix.length);
    assert.equal(options.headers.Authorization,"token placeholder");
    if (options.method!=="GET") writes.push([options.method,suffix]);
    return api(suffix,options.method,options.body);
  };
  const root = join(dir,"project");
  const git = (...args)=>execFileSync("git",args,{env:{PATH:process.env.PATH}});
  git("init","-q",root);
  function loadHistory() {
    const bundle = join(dir,"history.bundle");
    writeFileSync(bundle,inside("git","-C","/var/lib/gitea/git/repositories/reviewer/fixture.git","bundle","create","-","--branches"));
    git("-C",root,"bundle","unbundle",bundle);
  }
  async function run(pull,index) {
    loadHistory();
    return review(["--root",root,"--head",pull.head.sha,"--base",pull.base.sha,
      "--output",join(dir,"run-"+index),"--server","https://forge.invalid","--repo","reviewer/fixture",
      "--pr","1","--bot-id","1","--forge","forgejo","--publish"],
      {PATH:process.env.PATH,ALCHEMI_FORGE_TOKEN:"placeholder"},request);
  }
  api("/user/repos","POST",JSON.stringify({name:"fixture",auto_init:true,default_branch:"main"}),"provisioning");
  const stateDir=join(dir,"polls");
  async function cycle(publish=false) {
    return poll(["--server","https://forge.invalid","--repo","reviewer/fixture","--repo-id","1",
      "--bot-id","1","--state",stateDir,...(publish?["--publish"]:[])],
      {PATH:process.env.PATH,ALCHEMI_FORGE_TOKEN:"placeholder"},request,
      async (command,args,{cwd,env})=>{
        assert.equal(command,"git");
        if (args.includes("init")) git("-C",cwd,...args);
        else {
          // Fetch the selected commits over container loopback. Keep the token
          // there and move only the fetched Git objects back to the reviewer.
          const index=args.indexOf("https://forge.invalid/reviewer/fixture.git");
          assert.ok(index>0);
          assert.equal(env.GIT_CONFIG_VALUE_0,"Authorization: Basic "+Buffer.from("reviewer:placeholder").toString("base64"));
          const commits=args.slice(index+1);
          assert.ok(commits.every(sha=>/^[a-f0-9]{40}$/.test(sha)));
          const bundle=join(dir,"snapshot.bundle");
          writeFileSync(bundle,inside("sh","-ec",[
            "tmp=$(mktemp -d); cd \"$tmp\"",
            "git init -q --template=",
            "token=$(cut -d' ' -f3 /tmp/review)",
            "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.extraHeader",
            "export GIT_CONFIG_VALUE_0=\"Authorization: Basic $(printf 'reviewer:%s' \"$token\" | base64 | tr -d '\\n')\"",
            "git \"$@\"",
            ...commits.map((sha,i)=>"git update-ref refs/heads/c"+i+" "+sha),
            "git bundle create - --branches",
          ].join("\n"),"fetch",...args.slice(0,index),"http://127.0.0.1:3000/reviewer/fixture.git",...commits));
          git("-C",cwd,"bundle","unbundle",bundle);
        }
        return 0;
      });
  }
  if (!delivery) {
    mkdirSync(stateDir,{mode:0o700});
    assert.deepEqual((await cycle()).pulls,[]);
    inside("sh","-ec",[
      "umask 077",
      "forgejo admin user create --username author --email author@example.invalid --random-password --must-change-password=false >/dev/null",
      "token=$(forgejo admin user generate-access-token --username author --token-name author --scopes write:repository,write:issue --raw)",
      "printf 'Authorization: token %s\\n' \"$token\" > /tmp/author",
    ].join("\n"));
  }
  const content = s=>Buffer.from(s).toString("base64");
  const file = path+"/contents/price.mjs";
  const source = "feature/pricing";
  if (delivery) {
    await api(path+"/contents/test/price.test.mjs","POST",JSON.stringify({
      branch:"main",content:content(readFileSync("fixtures/test-replay/base/test/price.test.mjs")),message:"Test suite",
    }));
  }
  const price = (version,fallback)=>content(delivery?readFileSync("fixtures/test-replay/"+version+"/price.mjs"):fallback);
  const base = await api(file,"POST",JSON.stringify({branch:"main",content:price("base","export const price=1;\n"),message:"Initial"})).json();
  const first = await api(file,"PUT",JSON.stringify({branch:"main",new_branch:source,sha:base.content.sha,
    content:price("change","export const price=2;\n"),message:"Candidate"})).json();
  const pr = await api(path+"/pulls","POST",JSON.stringify({head:source,base:"main",title:"Fixture"}),delivery?"review":"author").json();
  if (delivery) {
    loadHistory();
    const state = join(dir,"state");
    mkdirSync(state);
    const result = await fix(["--root",root,"--head",pr.head.sha,"--base",pr.base.sha,
      "--mode","stacked-pr","--state",state,"--server","https://forge.invalid","--repo","reviewer/fixture",
      "--pr","1","--bot-id","1","--forge","forgejo","--finding","PRICE case 1",
      "--spec",resolve("fixtures/bisect/contract.json"),"--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET],
      {PATH:process.env.PATH,ALCHEMI_FIX_TOKEN:"placeholder"},(url,options)=>{
        const prefix = "https://forge.invalid/reviewer/fixture.git/";
        if (!url.startsWith(prefix)) return request(url,options);
        assert.equal(options.headers.Authorization,"Basic "+Buffer.from("reviewer:placeholder").toString("base64"));
        const post = options.method==="POST";
        const args = ["exec","-i",container,"curl","-sS","--max-time","15","-K","/tmp/git-auth",
          "-H","Accept: "+options.headers.Accept,"-w","\n%{http_code}\n%{content_type}"];
        if (post) args.push("-H","Content-Type: "+options.headers["Content-Type"],"--data-binary","@-");
        const raw = execFileSync("docker",[...args,url.replace("https://forge.invalid","http://127.0.0.1:3000")],
          {input:options.body??"",timeout:30000});
        const split = raw.lastIndexOf(10);
        const status = Number(raw.subarray(split-3,split));
        assert.equal(status,200);
        return new Response(raw.subarray(0,split-4),{status,headers:{"Content-Type":raw.subarray(split+1).toString()}});
      });
    assert.equal(result.code,0);
    const {commit,branch,url} = JSON.parse(result.body);
    assert.equal(url,"https://forge.invalid/reviewer/fixture/pulls/2");
    const stacked = await api(path+"/pulls/2","GET").json();
    assert.equal(stacked.head.ref,branch);
    assert.equal(stacked.head.sha,commit);
    assert.equal(stacked.base.ref,source);
    assert.equal(stacked.base.sha,pr.head.sha);
    const rev = ref=>inside("git","-C","/var/lib/gitea/git/repositories/reviewer/fixture.git","rev-parse",ref).toString().trim();
    assert.equal(rev(commit+"^{tree}"),rev(pr.base.sha+"^{tree}"));
    assert.equal(rev(commit+"^"),pr.head.sha);
    assert.deepEqual(writes,[["POST",path+"/pulls"]]);
    return;
  }
  assert.equal((await cycle()).pulls[0].publication,"off");
  assert.deepEqual(writes,[]);
  const published=await cycle(true);
  assert.equal(published.code,0);
  assert.equal(published.pulls[0].publication,"confirmed");
  assert.equal((await run(pr,1)).code,0);
  assert.equal((await run(pr,2)).code,0);
  assert.deepEqual(writes,[["POST",path+"/issues/1/comments"],["POST",path+"/statuses/"+pr.head.sha]]);
  await api(file,"PUT",JSON.stringify({branch:source,sha:first.content.sha,
    content:content("export const other=2;\n"),message:"Drop export"}));
  const updated = await api(path+"/pulls/1","GET").json();
  assert.notEqual(pr.head.sha,updated.head.sha);
  const changed=await cycle(true);
  assert.equal(changed.code,1);
  assert.equal(changed.pulls[0].head,updated.head.sha);
  assert.equal(changed.pulls[0].publication,"confirmed");
  assert.equal((await run(updated,3)).code,1);
  const comments = await api(path+"/issues/1/comments","GET").json();
  assert.equal(comments.length,1);
  assert.ok(comments[0].body.includes(updated.head.sha));
  assert.deepEqual(writes.slice(2),[["PATCH",path+"/issues/comments/"+comments[0].id],["POST",path+"/statuses/"+updated.head.sha]]);
  const [status] = await api(path+"/statuses/"+updated.head.sha,"GET").json();
  assert.equal(status.status,"failure");
});
