// Service roots are dedicated to this protocol. Never remove a lock on
// timeout or try to identify an owner by PID. Other workers use mkdir.
import {spawnSync} from "node:child_process";
import {closeSync,constants,fstatSync,lstatSync,mkdirSync,openSync,readdirSync,
  readSync,rmdirSync,writeFileSync} from "node:fs";
import {dirname} from "node:path";

const marker="alchemi-service-lock/v1\n";
function valid(info) {
  return info.isFile() && info.uid===process.getuid() && (info.mode&0o7777)===0o600 &&
    info.nlink===1 && info.size===marker.length;
}

export function workerLock(path,service) {
  if (!service) {
    mkdirSync(path,{mode:0o700});
    return ()=>rmdirSync(path);
  }

  const before=lstatSync(path,{throwIfNoEntry:false});
  if (process.platform!=="linux" || (before?!valid(before):readdirSync(dirname(path)).length))
    throw Error("Expected an empty service root or a private service lock");
  const flags=constants.O_RDWR|constants.O_NOFOLLOW|constants.O_NONBLOCK;
  const fd=openSync(path,before?flags:flags|constants.O_CREAT|constants.O_EXCL,0o600);
  try {
    if (!before) writeFileSync(fd,marker);
    const check=()=>{
      const bytes=Buffer.alloc(marker.length);
      const file=fstatSync(fd),entry=lstatSync(path);
      if (!valid(file) || entry.ino!==file.ino || entry.dev!==file.dev ||
          (before && (before.ino!==file.ino || before.dev!==file.dev)) ||
          readSync(fd,bytes,0,bytes.length,0)!==bytes.length || bytes.toString()!==marker)
        throw Error("Invalid service lock");
    };
    check();
    // util-linux flock locks the inherited open file description. The
    // parent's descriptor keeps it locked after the helper exits.
    const result=spawnSync("/usr/bin/flock",["--exclusive","--nonblock","3"],{
      stdio:["ignore","ignore","ignore",fd],env:{},timeout:5000,
    });
    if (result.status===1) throw Object.assign(Error("Service lock held"),{code:"EEXIST"});
    if (result.status!==0) throw Error("Cannot lock service directory");
    check();
    return ()=>closeSync(fd);
  } catch (error) {
    closeSync(fd);
    throw error;
  }
}
