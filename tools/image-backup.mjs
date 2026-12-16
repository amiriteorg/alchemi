// Explicit, operator-only archive transfers. Never invoked by an agent,
// scheduled worker or project. Trust the original save host and its digest.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {closeSync,constants,fstatSync,fsyncSync,lstatSync,mkdirSync,mkdtempSync,openSync,
  readFileSync,readSync,rmSync,unlinkSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {isAbsolute,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";
import {configuration} from "./autopilot-batch.mjs";
import {imageReport,inventory} from "./image-health.mjs";

const digest=s=>typeof s==="string" && /^[0-9a-f]{64}$/.test(s);
const owned=s=>s.uid===process.getuid() && !(s.mode&0o077);
const archive=(dir,id)=>join(dir,id.slice(7)+".tar");
class BackupError extends Error {}
function check(ok,reason="Invalid plan, arguments or private backup") {
  if (!ok) throw new BackupError(reason);
}

function input(file,fn) {
  const fd=openSync(file,constants.O_RDONLY|constants.O_NOFOLLOW|constants.O_NONBLOCK);
  try {
    const s=fstatSync(fd);
    check(s.isFile() && owned(s) && s.nlink===1 && s.size>0 && Number.isSafeInteger(s.size));
    return fn(fd,s.size);
  } finally { closeSync(fd); }
}

// Stream large files. During restore, keep the exact checked bytes in a
// private, unlinked file so a later path replacement cannot change stdin.
function fingerprint(file,copy) {
  return input(file,(fd,size)=>{
    const hash=createHash("sha256"),buf=Buffer.allocUnsafe(1024*1024);
    let bytes=0;
    for (let n;(n=readSync(fd,buf,0,buf.length))>0;) {
      bytes+=n;
      check(bytes<=size);
      const data=buf.subarray(0,n);
      hash.update(data);
      if (copy!==undefined) writeFileSync(copy,data);
    }
    check(bytes===size);
    return {bytes,sha256:hash.digest("hex")};
  });
}

function engine(config,home,run) {
  function docker(args,stdin="ignore",stdout="pipe") {
    const r=run("docker",["--host","unix://"+config.socket,...args],{
      cwd:home,env:{PATH:process.env.PATH,HOME:home},encoding:"utf8",stdio:[stdin,stdout,"ignore"],
      timeout:args[1]==="save" || args[1]==="load"?1800000:15000,killSignal:"SIGKILL",maxBuffer:4096,
    });
    check(r.status===0 && !r.error,"Local Docker operation failed. Recheck inventory and free space.");
    return r.stdout?.trim();
  }
  return {
    list() {
      const ids=inventory(config.socket,home,run);
      check(ids,"Docker inventory unavailable");
      return ids;
    },
    platform() {
      const host=docker(["info","--format","{{.OSType}} {{.Architecture}}"]);
      if (["linux x86_64","linux amd64"].includes(host)) return "linux/amd64";
      if (["linux aarch64","linux arm64"].includes(host)) return "linux/arm64";
      throw new BackupError("Unsupported Docker platform");
    },
    inspect(id,platform) {
      const result=docker(["image","inspect","--format","{{.Id}} {{.Os}} {{.Architecture}}",id]);
      check(result===id+" "+platform.replace("/"," "),"Image ID or default platform mismatch");
    },
    save(id,path) {
      const fd=openSync(path,"wx",0o600);
      try { docker(["image","save",id],"ignore",fd); fsyncSync(fd); }
      finally { closeSync(fd); }
    },
    load(fd) { docker(["image","load"],fd,"ignore"); },
  };
}

function save(ctx,image) {
  const {engine,ids,dir,config}=ctx;
  const selected=image===undefined?ids:[image];
  check(selected.every(id=>ids.includes(id)));
  const listed=engine.list(),platform=engine.platform();
  check(selected.every(id=>listed.has(id)),"Missing local images. Check inventory or select one available pin.");
  for (const id of selected) engine.inspect(id,platform);
  mkdirSync(dir,{mode:0o700});
  // Write the manifest last. An interrupted save cannot be restored.
  const images=selected.map(id=>{
    const file=archive(dir,id);
    engine.save(id,file);
    return {id,...fingerprint(file)};
  });
  const bytes=Buffer.from(JSON.stringify({version:1,planSha256:config.planSha256,platform,images})+"\n");
  writeFileSync(join(dir,"manifest.json"),bytes,{flag:"wx",mode:0o600,flush:true});
  return {platform,count:images.length,sha256:createHash("sha256").update(bytes).digest("hex")};
}

function readBackup(ctx,sha256,restore,target) {
  const {engine,ids,dir,home,config}=ctx;
  const stat=lstatSync(dir);
  check(owned(stat) && stat.isDirectory() && digest(sha256));
  const manifest=input(join(dir,"manifest.json"),(fd,size)=>{
    check(size<=65536);
    const bytes=readFileSync(fd);
    check(createHash("sha256").update(bytes).digest("hex")===sha256,"Manifest digest mismatch");
    return JSON.parse(bytes);
  });
  const {platform,images}=manifest;
  check(manifest.version===1 && manifest.planSha256===config.planSha256 &&
    ["linux/amd64","linux/arm64"].includes(platform) && Array.isArray(images) &&
    images.length>0 && images.length<=ids.length && new Set(images.map(i=>i.id)).size===images.length &&
    images.every(i=>ids.includes(i.id) && digest(i.sha256) && Number.isSafeInteger(i.bytes) && i.bytes>0));
  const result={sha256,platform,count:images.length};
  if (target!==undefined) check(platform===target,"Backup and target platforms differ");
  if (restore) check(engine.platform()===platform,"Backup and Docker platforms differ");
  const present=restore && engine.list();
  const staged=new Map();
  try {
    for (const {id,bytes,sha256:pin} of images) {
      const file=archive(dir,id);
      const stage=restore && !present.has(id);
      const path=join(home,id.slice(7));
      const fd=stage?openSync(path,"wx",0o600):undefined;
      try {
        const actual=fingerprint(file,fd);
        check(actual.bytes===bytes && actual.sha256===pin,"Archive digest mismatch");
      } finally { if (stage) closeSync(fd); }
      if (stage) {
        staged.set(id,openSync(path,"r"));
        unlinkSync(path);
      } else if (restore) engine.inspect(id,platform);
    }
    if (!restore) return result;
    for (const [id,fd] of staged) {
      engine.load(fd);
      engine.inspect(id,platform);
    }
    const after=engine.list();
    check(images.every(i=>after.has(i.id)),"Restored ID missing from Docker inventory");
    return {...result,loaded:staged.size,remaining:ids.filter(id=>!after.has(id)).length};
  } finally { for (const fd of staged.values()) closeSync(fd); }
}

export function backup(argv,run=spawnSync) {
  const [mode,dir]=argv,split=argv.indexOf("--");
  check(["save","verify","restore"].includes(mode) && split>=2 && isAbsolute(dir) &&
    resolve(dir)===dir && dir!=="/" && (process.env.ALCHEMI_PAUSED??"false")==="false");
  const string={type:"string"};
  const options=mode==="save"?{image:string}:{sha256:string,...mode==="verify" && {platform:string}};
  const {values,tokens}=parseArgs({args:argv.slice(2,split),tokens:true,options});
  check(tokens.length===Object.keys(values).length);
  const config=configuration(argv.slice(split+1));
  const projects=imageReport(config,null).projects;
  const ids=[...new Set(projects.flatMap(p=>p.images.map(i=>i.image)))].sort();
  const home=mkdtempSync(join(tmpdir(),"alchemi-image-backup-"));
  try {
    const ctx={config,dir,home,ids,engine:engine(config,home,run)};
    const result=mode==="save"?save(ctx,values.image):readBackup(ctx,values.sha256,mode==="restore",values.platform);
    return {version:1,kind:"image-backup",mode,required:ids.length,...result};
  } finally { rmSync(home,{recursive:true,force:true}); }
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  process.umask(0o077);
  try { console.log(JSON.stringify(backup(process.argv.slice(2)))); }
  catch (error) {
    console.error(error instanceof BackupError?error.message:"Image backup failed. Check flags, plan and private storage.");
    process.exitCode=2;
  }
}
