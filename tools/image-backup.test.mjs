import test from "node:test";
import assert from "node:assert/strict";
import {createHash,randomUUID} from "node:crypto";
import {spawnSync} from "node:child_process";
import {chmodSync,existsSync,mkdtempSync,readFileSync,rmSync,statSync,symlinkSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {backup} from "./image-backup.mjs";

const hash=b=>createHash("sha256").update(b).digest("hex");
const first="sha256:"+hash("one"),second="sha256:"+hash("two");
function fixture(t,images=[first,second,first],socket="/private/docker.sock") {
  const parent=mkdtempSync(join(tmpdir(),"image-fixture-"));
  t.after(()=>rmSync(parent,{recursive:true,force:true}));
  const dir=join(parent,"store"),plan=join(parent,"plan.json"),watch=join(parent,"watch");
  const projects=images.map((image,i)=>({name:"project"+i,id:i+1,image,contract:join(parent,"contract"),sha256:hash("spec")}));
  const bytes=JSON.stringify({version:1,org:"example",projects});
  writeFileSync(plan,bytes,{mode:0o600});
  const args=["--","--plan",plan,"--sha256",hash(bytes),"--directory",watch,"--docker-socket",socket];
  const saved=[],loaded=[],local=new Set(images);
  let platform="linux x86_64";
  function run(cmd,argv,opts) {
    assert.equal(cmd,"docker");
    assert.deepEqual(argv.slice(0,2),["--host","unix://"+socket]);
    assert.deepEqual(opts.env,{PATH:process.env.PATH,HOME:opts.cwd});
    const result=stdout=>({status:0,stdout});
    const id=argv.at(-1);
    switch (argv.slice(2,4).join(" ")) {
      case "info --format": return result(platform+"\n");
      case "image ls": return result([...local].join("\n"));
      case "image inspect": assert(local.has(id)); return result(id+" linux amd64\n");
      case "image save": saved.push(id); writeFileSync(opts.stdio[1],id); return result(null);
      case "image load": {
        const input=readFileSync(opts.stdio[0],"utf8");
        loaded.push(input);
        local.add(input);
        return result("");
      }
      default: assert.fail("unexpected Docker operation");
    }
  }
  const invoke=(mode,...flags)=>backup([mode,dir,...flags,...args],run);
  return {invoke,dir,args,watch,plan,saved,loaded,local,platform:value=>{platform=value;}};
}

test("deduplicate exact pins, verify offline and load only missing images",t=>{
  const f=fixture(t);
  const saved=f.invoke("save");
  assert.deepEqual(f.saved.sort(),[first,second].sort());
  assert.equal(statSync(f.dir).mode&0o777,0o700);
  const manifest=readFileSync(join(f.dir,"manifest.json"));
  assert.equal(hash(manifest),saved.sha256);
  const pin=["--sha256",saved.sha256];
  assert.throws(()=>f.invoke("save"));
  f.local.delete(first);
  assert.equal(backup(["verify",f.dir,...pin,"--platform","linux/amd64",...f.args],()=>assert.fail("offline")).count,2);
  assert.throws(()=>f.invoke("verify",...pin,"--platform","linux/arm64"),/target platforms differ/);
  assert.throws(()=>f.invoke("restore",...pin,"--platform","linux/amd64"));
  assert.equal(f.invoke("restore",...pin).loaded,1);
  assert.deepEqual(f.loaded,[first]);
  assert.equal(f.invoke("restore",...pin).loaded,0);
  assert(!existsSync(f.watch));
});

test("reject drift, partial archives, permission changes and links before any load",t=>{
  const f=fixture(t);
  const pin=["--sha256",f.invoke("save").sha256];
  f.local.clear();
  assert.throws(()=>f.invoke("restore"));
  assert.throws(()=>f.invoke("restore","--sha256",hash("wrong")));
  assert.throws(()=>f.invoke("restore",...pin,...pin));
  f.platform("linux aarch64");
  assert.throws(()=>f.invoke("restore",...pin),/platforms differ/);
  f.platform("linux x86_64");
  const path=join(f.dir,f.saved.at(-1).slice(7)+".tar");
  const original=readFileSync(path);
  chmodSync(path,0o644);
  assert.throws(()=>f.invoke("restore",...pin));
  chmodSync(path,0o600);
  writeFileSync(path,Buffer.alloc(original.length));
  assert.throws(()=>f.invoke("restore",...pin),/Archive digest mismatch/);
  rmSync(path);
  symlinkSync(f.plan,path);
  assert.throws(()=>f.invoke("restore",...pin));
  rmSync(path);
  writeFileSync(path,original,{mode:0o600});
  assert.equal(f.invoke("verify",...pin).count,2);
  writeFileSync(f.plan,readFileSync(f.plan,"utf8")+"\n");
  assert.throws(()=>f.invoke("restore",...pin));
  f.args[4]=hash(readFileSync(f.plan));
  assert.throws(()=>f.invoke("restore",...pin));
  assert.deepEqual(f.loaded,[]);
});

test("explicit subset backup requires a plan member and preserves incomplete coverage",t=>{
  const f=fixture(t);
  f.local.delete(second);
  assert.throws(()=>f.invoke("save"));
  assert.throws(()=>f.invoke("save","--image","python:latest"));
  assert.throws(()=>f.invoke("save","--image","sha256:"+hash("unrelated")));
  assert(!existsSync(f.dir));
  const result=f.invoke("save","--image",first);
  assert.deepEqual([result.count,result.required],[1,2]);
  assert.deepEqual(f.saved,[first]);
  assert.equal(f.invoke("restore","--sha256",result.sha256).remaining,1);
});

test("do not claim a restore when Docker does not return the saved identity",t=>{
  const f=fixture(t,[first]);
  const pin=f.invoke("save").sha256;
  function run(cmd,args) {
    const stdout={"info --format":"linux amd64","image ls":"","image load":"","image inspect":second+" linux amd64"};
    return {status:0,stdout:stdout[args.slice(2,4).join(" ")]};
  }
  assert.throws(()=>backup(["restore",f.dir,"--sha256",pin,...f.args],run),/ID or default platform/);
});

test("real Docker recovers an untagged disposable image offline and preserves its full ID",
  {skip:process.env.ALCHEMI_BACKUP_RUNTIME!=="1"},t=>{
    const socket=process.env.ALCHEMI_DOCKER_SOCKET;
    assert(socket);
    const docker=(...args)=>spawnSync("docker",["--host","unix://"+socket,"image",...args],
      {encoding:"utf8",timeout:30000,input:Buffer.alloc(1024)});
    // A unique empty tar import creates an untagged throwaway image. Never
    // remove or alter any pre-existing fixture, even if a daemon reuses IDs.
    const before=docker("ls","--all","--quiet","--no-trunc");
    assert.equal(before.status,0);
    const created=docker("import","--message","alchemi-recovery-"+randomUUID(),"-");
    assert.equal(created.status,0);
    const id=created.stdout.trim();
    assert.match(id,/^sha256:[a-f0-9]{64}$/);
    assert(!before.stdout.includes(id));
    const tags=()=>docker("inspect","--format","{{json .RepoTags}}",id).stdout.trim();
    const remove=()=>{
      assert(["[]","null"].includes(tags()));
      assert.equal(docker("rm",id).status,0);
    };
    t.after(()=>{if (docker("inspect",id).status===0) remove();});
    const f=fixture(t,[id,id],socket);
    const cli=(mode,...flags)=>{
      const r=spawnSync(process.execPath,["tools/image-backup.mjs",mode,f.dir,...flags,...f.args],
        {encoding:"utf8",timeout:60000});
      assert.equal(r.status,0,r.stderr);
      assert(!r.stdout.includes(id) && !r.stdout.includes(f.dir));
      return JSON.parse(r.stdout);
    };
    const saved=cli("save");
    assert.equal(saved.count,1);
    const pin=["--sha256",saved.sha256];
    remove();
    assert.notEqual(docker("inspect",id).status,0);
    assert.equal(cli("verify",...pin).count,1);
    assert.notEqual(docker("inspect",id).status,0);
    const restored=cli("restore",...pin);
    assert.equal(restored.loaded,1);
    assert.equal(restored.remaining,0);
    assert.equal(docker("inspect","--format","{{.Id}}",id).stdout.trim(),id);
    assert.equal(cli("restore",...pin).loaded,0);
  });
