// The trusted worker alone writes this tree. Give each agent a read-only
// mount of its numeric directory, never the parent or a resolved generation.
import {createHash,randomUUID} from "node:crypto";
import {lstatSync,mkdirSync,readdirSync,readFileSync,readlinkSync,realpathSync,renameSync,
  symlinkSync,writeFileSync} from "node:fs";
import {basename,dirname,join,sep} from "node:path";
import {workerLock} from "./worker-lock.mjs";

function check(ok) {
  if (!ok) throw Error("Invalid private agent directory or delivery scope");
}
const stat=path=>lstatSync(path,{throwIfNoEntry:false});
const owned=info=>info?.uid===process.getuid() && !(info.mode&0o077);
function directory(path) {
  if (!stat(path)) mkdirSync(path,{mode:0o700});
  const info=stat(path);
  check(owned(info) && info.isDirectory());
  return realpathSync(path);
}

function pointer(folder) {
  const link=join(folder,"current");
  const info=stat(link);
  if (!info) return;
  check(info.isSymbolicLink() && info.uid===process.getuid());
  const target=readlinkSync(link);
  check(/^review-[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(target));
  const child=stat(join(folder,target));
  check(owned(child) && child.isDirectory());
  return target;
}

// Bind a dedicated location to one batch writer and a fixed set of projects.
// A revised approval or a changed ordering does not require agent setup.
function bind(root,identity) {
  const bytes=JSON.stringify(identity);
  const digest=createHash("sha256").update(bytes).digest("hex")+"\n";
  const marker=join(root,".scope");
  const info=stat(marker);
  if (!info) {
    check(readdirSync(root).every(name=>name===".delivery-lock"));
    writeFileSync(marker,digest,{flag:"wx",mode:0o600});
  } else {
    check(owned(info) && info.isFile() && info.nlink===1 && info.size===digest.length &&
      readFileSync(marker,"utf8")===digest);
  }
}

function scope(root,config,output) {
  const projects=config.projects.map(p=>[p.id,p.name]).sort(([a],[b])=>a-b);
  // App runs use fresh output directories. Bind their stable installation
  // instead, keeping the original batch marker byte-for-byte compatible.
  bind(root,config.app
    ? ["app-delivery/v1",config.app,config.owner,projects]
    : ["agent-delivery/v1",output,config.owner,projects]);
  return new Map(config.projects.map(({id,name})=>{
    const folder=directory(join(root,String(id)));
    bind(folder,["project/v1",config.owner,name,id]);
    const original=stat(folder);
    const validate=()=>{
      const info=stat(folder);
      check(owned(info) && info.isDirectory() && info.ino===original.ino && info.dev===original.dev &&
        realpathSync(folder)===folder);
    };
    return [id,{folder,validate,previous:pointer(folder),name:"review-"+randomUUID()}];
  }));
}

export function startDelivery(config,service=false) {
  if (!config.agentDirectory) return;
  const path=config.agentDirectory,output=realpathSync(config.dir);
  const root=join(realpathSync(dirname(path)),basename(path));
  check(root!==output && !root.startsWith(output+sep) && !output.startsWith(root+sep));
  for (let parent=root; ;parent=dirname(parent)) {
    check(!stat(join(parent,".git")));
    if (parent===dirname(parent)) break;
  }
  check(directory(root)===root);
  const close=workerLock(join(root,".delivery-lock"),service);
  try {
    const targets=scope(root,config,output);
    return {
      current(id) {
        const {folder,validate}=targets.get(id);
        validate();
        return pointer(folder);
      },
      generation(id) {
        const {folder,name,validate}=targets.get(id);
        validate();
        return join(folder,name);
      },
      publish(ids) {
        const selected=ids.map(id=>targets.get(id));
        // Check every destination before switching any. Links are relative
        // so each ID directory can be mounted under a different absolute path.
        for (const {folder,previous,name,validate} of selected) {
          validate();
          check(pointer(folder)===previous);
          const info=stat(join(folder,name));
          check(owned(info) && info.isDirectory());
        }
        for (const {folder,name} of selected) {
          const pending=join(folder,"."+name);
          symlinkSync(name,pending);
          renameSync(pending,join(folder,"current"));
        }
      },
      close,
    };
  } catch (error) {
    close();
    throw error;
  }
}
