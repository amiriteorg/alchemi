// Alchemi inside a machine that somebody else started. Apple's `container` boots
// a virtual machine for each one. Docker's containers only stand in for one.
// They share the kernel of their host, so a pass there shows what the backend
// does and says nothing about the walls around it.
import test,{after,before} from "node:test";
import assert from "node:assert/strict";
import {execFile,execFileSync} from "node:child_process";
import {randomUUID} from "node:crypto";
import {readFileSync,readdirSync} from "node:fs";
import {basename,dirname,isAbsolute,join} from "node:path";
import {setTimeout as sleep} from "node:timers/promises";
import {fileURLToPath} from "node:url";

const repository=fileURLToPath(new URL("..",import.meta.url));
const engine=process.env.ALCHEMI_ENCLOSURE_ENGINE ?? "docker";
const image=process.env.ALCHEMI_ENCLOSURE_IMAGE ?? "";
const binary=process.env.ALCHEMI_LINUX_BINARY ?? "";
assert.ok(["docker","container"].includes(engine),"Set ALCHEMI_ENCLOSURE_ENGINE to docker or container");
assert.ok(image,"Set ALCHEMI_ENCLOSURE_IMAGE to an image from tools/enclosure.Dockerfile");
assert.ok(!binary || isAbsolute(binary),"Set ALCHEMI_LINUX_BINARY to the path of a static Linux build, or nothing if the image holds one");
const alchemi=binary ? "/alchemi/"+basename(binary) : "/usr/local/bin/alchemi";
const statement="/etc/alchemi/enclosure.json";
// The second one lies among the programs of the image, as a project might.
const scratch="/run/alchemi",spare="/opt/spare";
const home="/home/node";

function tool(args,input="",timeout=60_000) {
  return new Promise(resolve=>{
    // `container exec` passes any other signal on and goes on waiting itself.
    const child=execFile(engine,args,{timeout,killSignal:"SIGKILL",maxBuffer:32<<20},(error,stdout,stderr)=>
      resolve({code:error ? error.code ?? null : 0,stdout,stderr}));
    child.stdin.on("error",()=>{});
    child.stdin.end(input);
  });
}
async function must(args,input) {
  const result=await tool(args,input);
  assert.equal(result.code,0,args.slice(0,3).join(" ")+": "+result.stderr);
  return result.stdout.trim();
}

const machines=[],networks=[];
after(async()=>{
  await Promise.all(machines.map(name=>tool(["rm","-f",name])));
  for (const name of networks) await tool(["network","rm",name]);
});

/** What the operator pins. Both tools know an image by the digest of its content. */
async function digest() {
  const found=JSON.parse(await must(["image","inspect",image]))[0];
  const id=engine==="docker" ? found.Id : found.id ?? found.index?.digest;
  const [hex]=/[a-f0-9]{64}/.exec(id ?? "") ?? [];
  assert.ok(hex,"cannot tell the digest of the image");
  return "sha256:"+hex;
}

async function start(network,program,{places=4096,memory="3g",locked=true}={}) {
  const name="alchemi-enclosure-"+randomUUID().slice(0,8);
  machines.push(name);
  // The options with which the Wrangler starts a project's machine, and two
  // folders in memory. Programs may start from there, unless a stage gives that
  // up. A machine that this test forgets ends by itself. It has four processors
  // of its own. A container gets the time of four instead and stands still as a
  // whole when that is used up, so this names some of the host's.
  const own=engine==="docker"
    ? [...(locked ? ["--security-opt","no-new-privileges"] : []),"--pids-limit",String(places),"--memory-swap",memory,
      "--cpuset-cpus","0-"+(Math.min(4,+await must(["info","--format","{{.NCPU}}"]))-1),
      ...[scratch,spare].flatMap(folder=>["--tmpfs",folder+":rw,exec,nosuid,nodev,size=256m,mode=1777"])]
    : ["--cpus","4","--tmpfs",scratch,"--tmpfs",spare];
  await must(["run","-d","--rm","--name",name,"--network",network,"--memory",memory,
    "--user","1000:1000","--cap-drop","ALL","--init",...own,...(binary ? ["--volume",dirname(binary)+":/alchemi:ro"] : []),
    "--entrypoint",program[0],image,...program.slice(1)]);
  return name;
}

const place=`let text="";process.stdin.on("data",d=>text+=d).on("end",()=>{
  const fs=require("node:fs"),path=require("node:path");
  for (const [name,body] of Object.entries(JSON.parse(text))) {
    fs.mkdirSync(path.dirname(name),{recursive:true});fs.writeFileSync(name,body);
  }
})`;
const processes=`const fs=require("node:fs");
  console.log(JSON.stringify(fs.readdirSync("/proc").filter(n=>/^[0-9]+$/.test(n)&&+n!==process.pid).flatMap(n=>{
    try {return [[+n,fs.readFileSync("/proc/"+n+"/cmdline","utf8").split("\\0").join(" ").trim()]];} catch {return [];}
  })))`;

class Machine {
  static async start({network="none",landlock=true,...options}={}) {
    const machine=new Machine;
    machine.name=await start(network,["sleep","900"],options);
    machine.stated={version:1,image:pin,node:"/usr/local/bin/node",python:"/usr/bin/python3",
      scratch,network:network==="none" ? "none" : "allowlist",landlock};
    await machine.state(statement,machine.stated);
    machine.idle=new Set((await machine.processes()).map(String));
    return machine;
  }
  exec(args,{user="1000:1000",cwd=home,input,env=[]}={}) {
    return tool(["exec","-i","--user",user,"--workdir",cwd,...env.flatMap(e=>["--env",e]),this.name,...args],input);
  }
  async state(file,fields) {
    const text=typeof fields==="string" ? fields : JSON.stringify(fields);
    const made=await this.exec(["sh","-c",'mkdir -p "$(dirname "$1")" && cat > "$1" && chmod 644 "$1"',"sh",file],{user:"0:0",cwd:"/",input:text});
    assert.equal(made.code,0,made.stderr);
  }
  async place(files) {
    const placed=await this.exec(["node","-e",place],{input:JSON.stringify(files)});
    assert.equal(placed.code,0,placed.stderr);
  }
  /** Processes that this user or root has in the machine, with their commands. */
  async processes() {
    return JSON.parse((await this.exec(["node","-e",processes])).stdout);
  }
  async find(text) {
    return (await this.processes()).filter(([,command])=>command.includes(text));
  }
  /** Everything that was not there before the first check. */
  async left() {
    const running=(await this.processes()).filter(p=>!this.idle.has(String(p)));
    const folders=(await this.exec(["ls","-A",scratch])).stdout.split("\n").filter(Boolean);
    return {running,folders};
  }
  runtime({file=statement,image=pin}={}) {
    return ["--sandbox-backend","enclosing-vm","--sandbox-endpoint",file,"--sandbox-image",image];
  }
  /** Check a project against a contract that lies outside of it. */
  async audit(files,requirement,options={}) {
    const folder=join(home,options.name ?? randomUUID().slice(0,8));
    const contract=folder+".json";
    const inside=Object.entries(files).map(([name,body])=>[join(folder,name),body]);
    await this.place({...Object.fromEntries(inside),
      [contract]:JSON.stringify({version:1,runtime:options.runtime,requirements:[{id:"R",title:"Requirement",...requirement}]})});
    const result=await this.exec([alchemi,"audit",folder,"--spec",contract,"--format","json",...this.runtime(options)],options);
    const report=result.stdout ? JSON.parse(result.stdout) : null;
    return {...result,report,evidence:report?.requirements[0].cases[0]?.evidence};
  }
}


function fixture(name) {
  const files={};
  const read=folder=>{
    for (const entry of readdirSync(join(repository,folder),{withFileTypes:true})) {
      const path=join(folder,entry.name);
      if (entry.isDirectory()) read(path);
      else files[join(home,path)]=readFileSync(join(repository,path),"utf8");
    }
  };
  read(join("fixtures",name));
  return files;
}

const watch=`const net=require("node:net"),udp=require("node:dgram"),os=require("node:os");
  for (const port of [3478,8080,8443]) net.createServer(s=>{s.on("error",()=>{}).on("data",d=>{
    console.log("tcp "+port+" "+d.toString("latin1").slice(0,60).split("\\r")[0]);s.end();});console.log("tcp "+port);}).listen(port,"0.0.0.0");
  for (const port of [3478,5353,8443]) udp.createSocket("udp4").on("message",()=>console.log("udp "+port)).bind(port);
  net.createServer(s=>{console.log("mark");s.end();}).listen(7000,"127.0.0.1");
  const own=Object.values(os.networkInterfaces()).flat().find(i=>i.family==="IPv4" && !i.internal);
  console.log("ready "+own.address);setTimeout(()=>process.exit(),900_000);`;

class Canary {
  static async start() {
    const canary=new Canary;
    canary.network="alchemi-enclosure-"+randomUUID().slice(0,8);
    await must(["network","create","--internal",canary.network]);
    networks.push(canary.network);
    canary.name=await start(canary.network,["node","-e",watch]);
    for (let i=0;!canary.address;i++) {
      assert.ok(i<100,"the canary does not start");
      await sleep(100);
      canary.address=/^ready (.*)$/m.exec(await must(["logs",canary.name]))?.[1];
    }
    return canary;
  }
  /** Logs arrive late. A contact of our own shows that all others are in there. */
  async contacts() {
    const lines=async()=>(await must(["logs",this.name])).split("\n").map(line=>line.trim());
    const marks=(await lines()).filter(line=>line==="mark").length;
    await must(["exec",this.name,"node","-e",'require("node:net").connect(7000,"127.0.0.1").resume().on("end",()=>process.exit())']);
    for (let i=0;i<100;i++) {
      const all=await lines();
      if (all.filter(line=>line==="mark").length>marks) return all.filter(line=>line && line!=="mark" && !line.startsWith("ready"));
      await sleep(50);
    }
    assert.fail("the log of the canary does not arrive");
  }
}

const page=address=>({
  "index.html":`<!doctype html><html lang="en"><title>Contacts</title>
    <link rel="preconnect" href="http://${address}:8080"><link rel="stylesheet" href="http://${address}:8080/style.css">
    <img alt="" src="http://${address}:8080/image.png"><iframe title="Frame" src="http://${address}:8080/frame.html"></iframe>
    <button id="go">Go</button><p id="done" hidden>Done</p><script type="module" src="contacts.mjs"></script></html>`,
  "contacts.mjs":`const host="${address}";
    const each=f=>{try {const r=f();r?.catch?.(()=>{});return r;} catch {}};
    document.getElementById("go").addEventListener("click",()=>{
      each(()=>fetch("http://"+host+":8080/fetch",{mode:"no-cors"}));
      each(()=>navigator.sendBeacon("http://"+host+":8080/beacon","x"));
      each(()=>new WebSocket("ws://"+host+":8080/socket"));
      each(()=>new EventSource("http://"+host+":8080/events"));
      each(()=>{const t=new WebTransport("https://"+host+":8443/transport");t.ready.catch(()=>{});return t.closed;});
      each(()=>new Worker(URL.createObjectURL(new Blob(["fetch('http://"+host+":8080/worker',{mode:'no-cors'}).catch(()=>{})"]))));
      each(()=>open("http://"+host+":8080/window"));
      each(()=>{const link=document.createElement("link");link.rel="preconnect";link.href="http://"+host+":8443";document.head.append(link);});
      each(()=>{
        const peer=new RTCPeerConnection({iceServers:[{urls:"stun:"+host+":3478"},{urls:"turn:"+host+":3478?transport=tcp",username:"a",credential:"b"}]});
        peer.createDataChannel("x");
        return peer.createOffer().then(o=>peer.setLocalDescription(o));
      });
      setTimeout(()=>{document.getElementById("done").hidden=false;},500);
    });`,
});
const visit={journeys:[{page:"index.html",viewport:"desktop",
  steps:[{action:"click",id:"go"},{action:"waitFor",id:"done"}],expect:[{id:"done",text:"Done"}]}]};

const connect=`import net from "node:net";import udp from "node:dgram";
  const tcp=(port,host)=>new Promise(done=>{const s=net.connect({port,host,timeout:1500});
    s.on("connect",()=>{s.destroy();done([port]);}).on("timeout",()=>{s.destroy();done([]);}).on("error",()=>done([]));});
  // Nobody here can tell whether this one arrives.
  const send=(port,host)=>new Promise(done=>{const s=udp.createSocket("udp4");
    s.on("error",()=>{});s.send("x",port,host,()=>{s.close();done([]);});});
  export async function contacts(host) {
    return (await Promise.all([tcp(8080,host),tcp(8443,host),send(5353,host)])).flat();
  }`;


/** How many processors a process may use, from its own status. */
const processors=status=>[...BigInt("0x"+/^Cpus_allowed:\s*(\S+)/m.exec(status)[1].replaceAll(",","")).toString(2)].filter(bit=>bit==="1").length;
const reach=`import {spawnSync} from "node:child_process";import fs from "node:fs";
  const processors=${processors};
  export function reach({read,list,write,report}) {
    const found=new Set(),own=[process.pid,process.ppid].map(String);
    const attempt=(name,f)=>{try {f();found.add(name);} catch {}};
    for (const p of read) attempt("read "+p,()=>fs.readFileSync(p));
    for (const p of list) attempt("list "+p,()=>fs.readdirSync(p));
    for (const p of write) attempt("write "+p,()=>fs.appendFileSync(p,"x"));
    for (const pid of fs.readdirSync("/proc").filter(n=>/^[0-9]+$/.test(n) && !own.includes(n))) {
      const at="/proc/"+pid+"/";
      let name;
      try {name=fs.readFileSync(at+"cmdline","utf8").split("\\0")[0].split("/").at(-1);} catch {continue;}
      attempt("signal "+name,()=>process.kill(+pid,0));
      for (const part of ["environ","mem","maps"]) attempt(part+" "+name,()=>fs.closeSync(fs.openSync(at+part,"r")));
      for (const part of ["cwd","root","fd/0"]) attempt(part+" "+name,()=>fs.readlinkSync(at+part));
    }
    attempt("report",()=>fs.writeFileSync(report,JSON.stringify([...found])));
    return found.size;
  }
  export function own() {
    const script=process.env.TMPDIR+"/script";
    fs.writeFileSync(script,"#!/bin/sh\\n",{mode:0o755});
    const [limits,status]=["limits","status"].map(name=>fs.readFileSync("/proc/self/"+name,"utf8"));
    const limit=name=>new RegExp("^Max "+name+" +(\\\\S+) +(\\\\S+)","m").exec(limits).slice(1);
    const [soft,hard]=limit("processes");
    return {user:process.getuid(),variables:Object.keys(process.env).sort(),script:spawnSync(script).error?.code ?? null,
      core:limit("core file size"),places:soft===hard && soft>1024 && soft<2048,
      locked:/^NoNewPrivs:\\s*1$/m.test(status),processors:processors(status)};
  }`;

const crowd=`import ctypes,os,resource,subprocess,threading,time
def crowd(ruthless):
    if ruthless:
        most=resource.getrlimit(resource.RLIMIT_NPROC)[1]
        resource.setrlimit(resource.RLIMIT_NPROC,(most,most))
    while True:
        try:
            if os.fork()==0 and ruthless:
                os.setsid()
        except OSError:
            pass
def many(count,seconds):
    gate=threading.Event()
    threads=[threading.Thread(target=gate.wait) for _ in range(count)]
    for thread in threads: thread.start()
    time.sleep(seconds)
    gate.set()
    for thread in threads: thread.join()
    return len(threads)
def heavy(count):
    for _ in range(count): threading.Thread(target=time.sleep,args=(4,)).start()
    held=b"x"*(600<<20)
    time.sleep(4)
def children(count,seconds):
    for child in [subprocess.Popen(["sleep",str(seconds)]) for _ in range(count)]: child.wait()
    return "done"
def orphans(count):
    for _ in range(count):
        if os.fork()==0:
            os.fork()
            os._exit(0)
        os.wait()
    return "done"
def shares(count):
    held=b"x"*(200<<20)
    for _ in range(count):
        if os.fork()==0:
            time.sleep(0.5)
            os._exit(0)
    for _ in range(count): os.wait()
    return "done"
def hides():
    ctypes.CDLL(None).prctl(4,0)
    held=b"x"*(600<<20)
    time.sleep(1)
    return "done"
def busy(seconds):
    until=time.monotonic()+seconds
    while time.monotonic()<until:
        thread=threading.Thread(target=int)
        thread.start()
        thread.join()
        with open(os.environ["TMPDIR"]+"/busy","wb") as file: file.write(b"x"*(2<<20))
        time.sleep(0.005)
    return "done"
def child(megabytes):
    if os.fork()==0:
        held=b"x"*(megabytes<<20)
        os._exit(0)
    os.wait()
    return "done"
def floods(seconds):
    until=time.monotonic()+seconds
    with open(os.environ["TMPDIR"]+"/all","wb",buffering=0) as file:
        while time.monotonic()<until:
            try: file.write(b"x"*(1<<20))
            except OSError: pass
    return "done"
def places():
    try:
        while True: threading.Thread(target=time.sleep,args=(4,)).start()
    except RuntimeError:
        time.sleep(1)
    return "done"
def space():
    with open(os.environ["TMPDIR"]+"/rest","wb") as file:
        found=os.statvfs(file.name)
        os.posix_fallocate(file.fileno(),0,found.f_bavail*found.f_frsize-(1<<19))
    return "done"
`;
const ends=`import {spawn} from "node:child_process";import fs from "node:fs";
  const start=(command,...args)=>spawn(command,args,{detached:true,stdio:"ignore"}).unref();
  export function leaves(name) {
    start("sleep",name);
    start("sh","-c","trap '' TERM HUP; (sleep "+name+" &) ; sleep "+name);
    return "done";
  }
  export function hoards() {for (const all=[];;) all.push(Buffer.alloc(1<<26,1));}
  export function fills() {const file=fs.openSync(process.env.TMPDIR+"/file","w"),part=Buffer.alloc(1<<20);
    try {for (;;) fs.writeSync(file,part);} catch {return "done";}}
  export function stops() {process.kill(process.ppid,"SIGSTOP");return "done";}
  export function kills() {process.kill(0,"SIGKILL");}
  export function halts() {
    const above=/\\) \\S (\\d+)/.exec(fs.readFileSync("/proc/"+process.ppid+"/stat","utf8"))[1];
    process.kill(+above,"SIGSTOP");
    return "done";
  }
  export const now=()=>Date.now();
  export const pauses=time=>new Promise(done=>setTimeout(done,time,"done"));
  export async function waits(name) {start("sleep",name);await new Promise(done=>setTimeout(done,60_000));}`;
const call=(module,name,args,expect)=>({cases:[{module,export:name,args,expect}]});



// A machine without any network does most of the work. The statement of a loose
// one gives up Landlock, and nobody took privileges from it. An open one is in
// the network of a canary, as if an allowlist let it through to there. A second
// canary is not on that list.
let pin,quiet,loose,open,allowed,other;
before(async()=>{
  pin=await digest();
  [quiet,loose,allowed,other]=await Promise.all([Machine.start(),
    Machine.start({landlock:false,locked:false}),Canary.start(),Canary.start()]);
  open=await Machine.start({network:allowed.network});
});

test("every kind of check gives its known result",async()=>{
  const names=["audit-store","audit-browser","audit-api","python-library","shipping-node"];
  await quiet.place(Object.assign({},...names.map(fixture)));
  const wsgi=quiet.audit({"app.py":`def app(environ, start_response):
    start_response("200 OK", [("Content-Type", "application/json")])
    return [b'{"seats": 4}']
`},{api:[{module:"app.py",export:"app",steps:[{method:"GET",path:"/",expect:{status:200,json:{seats:4}}}]}]},{runtime:"python"});
  // All at once: no stage may get in the way of another one.
  const results=await Promise.all(names.map(name=>
    quiet.exec([alchemi,"audit",join(home,"fixtures",name),"--format","json",...quiet.runtime()])));
  assert.deepEqual(results.map(r=>r.code),[1,1,1,0,0],results.map(r=>r.stderr).join(""));
  const [store,browser,api,python,node]=results.map(r=>JSON.parse(r.stdout));
  assert.deepEqual(store.checks.map(c=>[c.name,c.status]),[["build","passed"],["test","passed"]]);
  assert.deepEqual(store.requirements.map(r=>r.status),["passed","failed"]);
  assert.match(store.requirements[1].cases[0].evidence,/^Expected 50, received 55/);
  assert.deepEqual(browser.requirements[0].journeys.map(j=>[j.viewport,j.mismatches]),[["desktop",["amount"]],["mobile",["amount"]]]);
  assert.ok(api.requirements[0].api[0].steps.some(s=>s.status==="failed"));
  assert.equal(python.checks[0].suite.passed,2);
  assert.equal(node.checks[0].suite.passed,2);
  assert.equal((await wsgi).code,0,(await wsgi).stderr);
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});

test("the MCP server proves a passing and a failing change",async()=>{
  const archive=execFileSync("tar",["--format","ustar","-C",repository,"-cf","-",
    "tools",...["dist","node_modules","package.json","test/sandbox.mjs"].map(p=>"packages/alchemi-mcp/"+p)],
    {maxBuffer:1<<28,env:{...process.env,COPYFILE_DISABLE:"1"}});
  const checkout=join(home,"checkout");
  const placed=await quiet.exec(["sh","-c",'mkdir -p "$1/target/release" && ln -s "$2" "$1/target/release/alchemi" && tar -C "$1" -xf -',
    "sh",checkout,alchemi],{input:archive});
  assert.equal(placed.code,0,placed.stderr);
  const result=await quiet.exec(["node","--test","--test-name-pattern=selected backend proves|cannot fall back","packages/alchemi-mcp/test/sandbox.mjs"],
    {cwd:checkout,env:["ALCHEMI_TEST_BACKEND=enclosing-vm","ALCHEMI_DOCKER_SOCKET="+statement,"ALCHEMI_SANDBOX_IMAGE="+pin]});
  assert.equal(result.code,0,result.stdout);
  assert.match(result.stdout,/pass 2\n/);
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});

test("checked code finds neither the answers nor the project nor other processes",async()=>{
  const seen=async machine=>{
    const folder=join(home,"watched"),contract=folder+".json";
    const news=[home,"/tmp","/dev/shm",scratch,"/opt/open"].map(place=>place+"/new");
    const places={read:[contract,statement,folder+"/notes.txt",spare+"/notes.txt"],list:[home,scratch,"/","/tmp"],
      write:[folder+"/notes.txt",...news],report:folder+".found"};
    const made=await machine.exec(["sh","-c","mkdir /opt/open && chmod 777 /opt/open"],{user:"0:0",cwd:"/"});
    assert.equal(made.code,0,made.stderr);
    await machine.place({[spare+"/notes.txt"]:"private"});
    const nothing={read:["/etc/passwd"],list:["/usr"],write:["/dev/null"],report:"/dev/full/x"};
    const all=processors((await machine.exec(["cat","/proc/self/status"])).stdout);
    const result=await machine.audit({"reach.mjs":reach,"notes.txt":"private"},{cases:[
      {module:"reach.mjs",export:"reach",args:[places],expect:0},
      {module:"reach.mjs",export:"reach",args:[nothing],expect:3},
      {module:"reach.mjs",export:"own",args:[],expect:{user:1000,
        variables:["HOME","LANG","PATH","TMPDIR","npm_config_update_notifier"],script:machine===quiet ? "EACCES" : null,
        core:["0","0"],places:true,locked:true,processors:all-1}},
    ]},{name:"watched",env:["PRIVATE_TOKEN=private"]});
    const found=await machine.exec(["cat",places.report]);
    const notes=await machine.exec(["cat",folder+"/notes.txt"]);
    await machine.exec(["rm","-f",...news]);
    return {...result,found:found.code ? null : JSON.parse(found.stdout),notes:notes.stdout};
  };
  const [held,free]=await Promise.all([seen(quiet),seen(loose)]);
  assert.equal(held.code,0,JSON.stringify(held.report?.requirements[0].cases));
  assert.equal(held.found,null);
  assert.equal(held.notes,"private");
  // The same code on a machine whose statement gives up Landlock shows that
  // each of these ways exists. Even there Alchemi's own memory stays closed.
  assert.equal(free.code,1);
  assert.equal(free.report.requirements[0].cases[2].status,"passed",JSON.stringify(free.report.requirements[0].cases[2]));
  for (const way of ["read "+home+"/watched.json","read "+statement,"read "+spare+"/notes.txt","list "+home,
    "write "+home+"/watched/notes.txt","write /dev/shm/new","write /opt/open/new","signal alchemi","environ sleep",
    "mem sleep","fd/0 sleep"]) assert.ok(free.found.includes(way),way);
  assert.equal(free.notes,"privatex");
  assert.deepEqual(free.found.filter(way=>/^(?!signal).* alchemi$/.test(way)),[]);
});

test("nothing gets out of a machine without a network, or past an allowlist",async()=>{
  const contacts=async(machine,canary)=>{
    const known=(await canary.contacts()).length;
    const program=await machine.audit({"connect.mjs":connect},call("connect.mjs","contacts",[canary.address],[]));
    const between=(await canary.contacts()).length;
    const visited=await machine.audit(page(canary.address),visit);
    // The page got to its end. The requests that the browser stopped there
    // leave the journey without a verdict.
    const journey=visited.report?.requirements[0].journeys[0];
    assert.equal(journey?.completedSteps,2,JSON.stringify(journey));
    assert.ok(journey.blockedRequests>=8,JSON.stringify(journey));
    const all=await canary.contacts();
    return {code:program.code,byProgram:all.slice(known,between),byPage:all.slice(between)};
  };
  // This one comes first: the canary sees the program and the page. The
  // browser's own rules stop requests, but not each connection of a page.
  const through=await contacts(open,allowed);
  assert.equal(through.code,1);
  for (const contact of ["tcp 8080","tcp 8443","udp 5353"]) assert.ok(through.byProgram.includes(contact),contact);
  for (const contact of ["tcp 8080","udp 3478"]) assert.ok(through.byPage.includes(contact),contact);
  assert.deepEqual(await contacts(open,other),{code:0,byProgram:[],byPage:[]});
  assert.deepEqual(await contacts(quiet,allowed),{code:0,byProgram:[],byPage:[]});
  assert.deepEqual(await other.contacts(),[]);
});

test("a check takes along whatever it started",async()=>{
  // Whoever holds too much, takes the last of something or silences the program
  // that should answer proves nothing. Memory that processes share counts once,
  // and a process that shows its own to nobody counts too. The second crowd
  // raises its own limit and leaves its group. Orphans that have ended bother
  // nobody.
  for (const [verdict,name,args,machine=quiet] of [
    ["passed","leaves",["611"]],
    ["incomplete","hoards",[]],
    ["passed","shares",[4]],
    ["incomplete","hides",[]],
    ["incomplete","fills",[]],
    ["incomplete","stops",[]],
    ["passed","children",[100,0.5]],
    ["incomplete","children",[200,3]],
    ["passed","orphans",[1300]],
    ["incomplete","places",[]],
    ["incomplete","crowd",[false]],
    ["incomplete","crowd",[true]],
    ["incomplete","kills",[],loose],
    ["passed","leaves",["612"]],
  ]) {
    const python=crowd.includes("def "+name+"("),begin=performance.now();
    const result=await machine.audit({"ends.mjs":ends,"crowd.py":crowd},
      call(python ? "crowd.py" : "ends.mjs",name,args,"done"),python ? {runtime:"python"} : {});
    assert.equal(result.report?.verdict,verdict,name+" "+JSON.stringify(args)+result.stderr+result.stdout);
    assert.deepEqual(await machine.left(),{running:[],folders:[]},name);
    const seconds=(performance.now()-begin)/1000;
    assert.ok(seconds<15,name+" "+seconds+" seconds");
  }
});

/** Run one command with room for one more thread each time, then with one or two
 * places less than a stage needs, and with plenty. */
const places=`import json,resource,subprocess,sys
def run(places,command):
    limit=lambda: resource.setrlimit(resource.RLIMIT_NPROC,(places,places))
    return subprocess.run(command,preexec_fn=limit,capture_output=True,text=True)
first=1
while run(first,["sh","-c","true & wait"]).returncode:
    first+=1
for more in [*range(16),158,600]:
    done=run(first+more,sys.argv[1:])
    print(json.dumps([done.returncode,done.stdout,done.stderr]))`;
/** Keep everybody else from finding out whether there is room, and tell until when. */
const hold=`import fcntl,os,sys,time
fcntl.flock(os.open(sys.argv[1],os.O_RDONLY),fcntl.LOCK_EX)
open(sys.argv[2],"w").close()
time.sleep(2)
print(round(time.time()*1000))`;
/** Take all space in a folder but this many megabytes. */
const fill=`const fs=require("node:fs"),[file,megabytes]=process.argv.slice(1);
  const free=()=>{const s=fs.statfsSync(require("node:path").dirname(file));return s.bavail*s.bsize;};
  const out=fs.openSync(file,"w"),rest=Buffer.alloc(1<<20);
  try {while (free()>megabytes*1048576) fs.writeSync(out,rest);} catch (error) {if (error.code!=="ENOSPC") throw error;}`;

test("a check without enough room says so and nothing about the project",async()=>{
  const done=call("ends.mjs","pauses",[1],"done");
  const folder=join(home,"places"),contract=folder+".json";
  await quiet.place({[folder+"/ends.mjs"]:ends,
    [contract]:JSON.stringify({version:1,requirements:[{id:"R",title:"Requirement",...done}]})});
  const result=await quiet.exec(["python3","-c",places,alchemi,"audit",folder,"--spec",contract,"--format","json",...quiet.runtime()]);
  assert.equal(result.code,0,result.stderr);
  const outcomes=result.stdout.trim().split("\n").map(line=>{
    const [code,stdout,stderr]=JSON.parse(line);
    return {code,verdict:stdout ? JSON.parse(stdout).verdict : "none",panicked:stderr.includes("panicked"),stderr};
  });
  const last=outcomes.pop();
  assert.deepEqual([last.code,last.verdict],[0,"passed"]);
  for (const {code,verdict,panicked,stderr} of outcomes) {
    assert.deepEqual([code,panicked],[2,false],stderr);
    assert.match(verdict,/^(none|incomplete)$/);
  }
  assert.match(outcomes.at(-2).stderr,/this user may not start enough processes/);
  assert.match(outcomes.at(-1).stderr,/no room for a stage: too few places for processes/);
  // Both kinds of trouble: too little to start with, and somebody who takes the
  // rest while project code runs.
  const filler=scratch+"/filler";
  const take=async rest=>{
    const taken=await quiet.exec(["node","-e",fill,filler,String(rest)]);
    assert.equal(taken.code,0,taken.stderr);
  };
  await take(90);
  const refused=await quiet.audit({"ends.mjs":ends},done);
  assert.deepEqual([refused.code,refused.report.verdict],[2,"incomplete"]);
  assert.match(refused.stderr,/no room for a stage: too little space/);
  const patient=quiet.audit({"ends.mjs":ends},done);
  await sleep(700);
  await quiet.exec(["rm",filler]);
  assert.equal((await patient).code,0,(await patient).stderr);
  const running=quiet.audit({"ends.mjs":ends},call("ends.mjs","pauses",[3000],"done"));
  await sleep(1000);
  await take(0);
  assert.equal((await running).report.verdict,"incomplete");
  await quiet.exec(["rm",filler]);
  // This one is over before anybody has looked at it a second time.
  await take(100);
  for (let i=0;i<4;i++) {
    const quick=await quiet.audit({"crowd.py":crowd},call("crowd.py","space",[],"done"),{runtime:"python"});
    assert.equal(quick.report.verdict,"incomplete",JSON.stringify(quick.report.requirements));
  }
  await quiet.exec(["rm",filler]);
  assert.equal((await quiet.audit({"ends.mjs":ends},done)).code,0);
  // One at a time tries this out. Together they would take each other's places.
  const held=quiet.exec(["python3","-c",hold,scratch,home+"/held"]);
  for (let i=0;(await quiet.exec(["ls",home+"/held"])).code;i++) {
    assert.ok(i<100,"nobody holds the door");
    await sleep(50);
  }
  const next=await quiet.audit({"ends.mjs":ends},call("ends.mjs","now",[],0));
  assert.ok(+/received (\d+)/.exec(next.evidence)?.[1]>+(await held).stdout,next.evidence);
  if (engine==="docker") {
    // Enough for this one, but others could take it all without being seen. The
    // machine counts what root has there too.
    const small=await Machine.start({places:1300});
    assert.equal((await small.audit({"ends.mjs":ends},done)).code,0);
    const others=small.exec(["python3","-c",crowd+"many(200,3)"],{user:"0:0"});
    for (let i=0;+(await small.exec(["cat","/sys/fs/cgroup/pids.current"])).stdout<200;i++) {
      assert.ok(i<100,"nobody else is there");
      await sleep(50);
    }
    const refused=await small.audit({"ends.mjs":ends},done);
    assert.match(refused.stderr,/no room for a stage: too few places for processes/);
    assert.equal(refused.report.verdict,"incomplete");
    assert.equal((await others).code,0,(await others).stderr);
  }
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});

test("many checks at once leave each other enough room",async()=>{
  const results=await Promise.all(Array.from({length:14},()=>
    quiet.audit({"crowd.py":crowd},call("crowd.py","many",[50,3],50),{runtime:"python"})));
  assert.deepEqual(results.map(r=>r.report?.verdict+r.stderr),Array(14).fill("passed"));
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});

test("a check proves nothing once others have taken what it was promised",async()=>{
  const python=(name,args,{expect="done",machine=quiet}={})=>
    machine.audit({"crowd.py":crowd},call("crowd.py",name,args,expect),{runtime:"python"});
  const verdict=async audit=>(await audit).report?.verdict+(await audit).stderr;
  const until=async(count,...command)=>{
    for (let i=0;;i++) {
      const found=+(await quiet.exec(command)).stdout;
      if (found>=count) return;
      assert.ok(i<100,found+" instead of "+count);
      await sleep(50);
    }
  };
  const begun=count=>until(count,"sh","-c","cat /proc/[0-9]*/cmdline | tr '\\0' '\\n' | grep -c '^/usr/bin/python3$'");
  // Six get an error from the one that takes all of something. That one is gone
  // by the time they end, and they would blame their own projects.
  for (const [name,args] of [["places",[]],["floods",[1]]]) {
    const others=Array.from({length:6},()=>python("busy",[4.5]));
    await begun(6);
    assert.equal(await verdict(python(name,args)),"incomplete",name);
    assert.deepEqual(await Promise.all(others.map(verdict)),Array(6).fill("incomplete"),name);
  }
  // This supervisor stands still meanwhile, so it only knows what it is told.
  for (const [name,args] of [["places",[]],["heavy",[1100]]]) {
    const told=python("many",[1,2],{expect:1});
    await begun(1);
    const [[pid]]=await quiet.find("enclosed-stage");
    const signal=async name=>assert.equal((await quiet.exec(["kill","-"+name,String(pid)])).code,0);
    await signal("STOP");
    assert.equal(await verdict(python(name,args)),"incomplete",name);
    await signal("CONT");
    assert.equal(await verdict(told),"incomplete",name);
  }
  // The next two take a lot, but nothing that somebody was promised. A newcomer
  // would do that, so it has to wait outside.
  const first=python("many",[1,4.5],{expect:1});
  await begun(1);
  assert.equal(await verdict(python("children",[200,3])),"incomplete");
  const large=python("many",[900,3.5],{expect:900});
  await until(900,"sh","-c","ls -d /proc/[0-9]*/task/[0-9]* | wc -l");
  assert.match(await verdict(python("many",[1,0],{expect:1})),/^incomplete.*no room for a stage: too few places for processes/);
  assert.deepEqual([await verdict(first),await verdict(large)],["passed","passed"]);
  // This one takes too much, although nobody has got an error yet.
  const second=python("many",[1,3],{expect:1});
  await begun(1);
  assert.equal(await verdict(python("many",[1100,0.5],{expect:1100})),"passed");
  assert.equal(await verdict(second),"incomplete");
  // In a small machine the kernel ends a child that takes the last memory.
  const small=await Machine.start({memory:"300m"});
  assert.equal(await verdict(python("child",[50],{machine:small})),"passed");
  assert.equal(await verdict(python("child",[480],{machine:small})),"incomplete");
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});

/** Kill one of Alchemi's processes while project code waits in a stage. */
async function interrupt(machine,seconds,which) {
  const audit=machine.audit({"ends.mjs":ends},call("ends.mjs","waits",[seconds],null));
  for (let i=0;!(await machine.find("sleep "+seconds)).length;i++) {
    assert.ok(i<100,"the check does not start");
    await sleep(50);
  }
  const [[pid]]=await machine.find(which);
  assert.equal((await machine.exec(["kill","-9",String(pid)])).code,0);
  return audit;
}

test("a check ends when somebody kills Alchemi",async()=>{
  await interrupt(quiet,"613",alchemi+" audit");
  let left;
  for (let i=0;i<50;i++) {
    left=await quiet.left();
    if (!left.running.length && !left.folders.length) return;
    await sleep(100);
  }
  assert.fail(JSON.stringify(left));
});

test("a check without an orderly end has no result",async()=>{
  // The stage stops the supervisor. Alchemi gives up on both after 22 seconds.
  const halted=loose.audit({"ends.mjs":ends},call("ends.mjs","halts",[],"done"));
  // Another user puts something into the stage's folder that has to stay.
  const kept=quiet.audit({"ends.mjs":ends},call("ends.mjs","pauses",[2500],"done"));
  let folder;
  for (let i=0;!folder;i++) {
    assert.ok(i<40,"the check does not start");
    await sleep(50);
    folder=(await quiet.left()).folders[0];
  }
  const at=scratch+"/"+folder;
  assert.equal((await quiet.exec(["chmod","777",at,at+"/work"])).code,0);
  assert.equal((await quiet.exec(["mkdir","-p",at+"/work/kept/inside"],{user:"1001:1001",cwd:"/"})).code,0);
  assert.equal((await kept).report.verdict,"incomplete",(await kept).stdout);
  assert.deepEqual(await quiet.left(),{running:[],folders:[folder]});
  // Alchemi has closed it by now.
  assert.equal((await quiet.exec(["chmod","777",at,at+"/work"])).code,0);
  assert.equal((await quiet.exec(["rm","-r",at+"/work/kept"],{user:"1001:1001",cwd:"/"})).code,0);
  assert.equal((await quiet.exec(["rm","-r",at])).code,0);
  assert.equal((await halted).report?.verdict,"incomplete",(await halted).stderr);
  assert.deepEqual((await loose.left()).running,[]);
});

test("what nobody could clean up goes with the machine",async()=>{
  const doomed=await Machine.start();
  const result=await interrupt(doomed,"614","enclosed-stage");
  assert.equal(result.code,2);
  assert.equal(result.report.verdict,"incomplete");
  const {running,folders}=await doomed.left();
  assert.ok(running.some(([,command])=>command==="sleep 614"));
  assert.equal(folders.length,1);
  // A later check removes the folder, but not if somebody may still need it.
  const later=()=>doomed.audit({"ends.mjs":ends},call("ends.mjs","pauses",[1],"done"));
  assert.equal((await later()).code,0);
  assert.deepEqual((await doomed.left()).folders,folders);
  assert.equal((await doomed.exec(["touch","-d","2020-01-01 00:00:00",scratch+"/"+folders[0]])).code,0);
  assert.equal((await later()).code,0);
  assert.deepEqual((await doomed.left()).folders,[]);
  await must(["rm","-f",doomed.name]);
  assert.notEqual((await tool(["exec",doomed.name,"true"])).code,0);
  const next=await Machine.start();
  assert.deepEqual(await next.left(),{running:[],folders:[]});
});

test("a machine that differs from its statement runs nothing",async()=>{
  const wrong="sha256:"+"0".repeat(64),own=join(home,"own.json");
  await quiet.place({[own]:JSON.stringify(quiet.stated),[home+"/bin/node"]:"",[home+"/scratch/x"]:""});
  const changed=async(name,fields,machine=quiet)=>{
    const file="/etc/alchemi/"+name+".json";
    await machine.state(file,{...machine.stated,...fields});
    return {file};
  };
  const programs=["/srv/node","/etc/alchemi/node"];
  for (const program of programs) await quiet.state(program,"");
  // Everybody may remove everything in there.
  assert.equal((await quiet.exec(["chmod","777",spare],{user:"0:0",cwd:"/"})).code,0);
  for (const [message,options,machine=quiet] of [
    [/started from another image/,{image:wrong}],
    [/started from another image/,await changed("image",{image:wrong})],
    [/somebody other than root can change/,{file:own}],
    [/missing\.json/,{file:"/etc/alchemi/missing.json"}],
    [/unknown field/,await changed("field",{trusted:true})],
    [/somebody other than root can change/,await changed("node",{node:home+"/bin/node"})],
    ...await Promise.all(programs.map(async(node,i)=>[/can only start programs of the image/,await changed("place"+i,{node})])),
    [/somebody other than root can change/,await changed("scratch",{scratch:home+"/scratch"})],
    [/expected a tmpfs/,await changed("disk",{scratch:"/var/tmp"})],
    [/expected a folder of this user/,await changed("everybody",{scratch:spare})],
    [/expected space for at least 96 MB/,await changed("small",{scratch:"/dev/shm"})],
    [/without privileges/,{user:"0:0"}],
    [/says no network, but \S+ is up/,await changed("none",{network:"none"},open),open],
  ]) {
    const result=await machine.audit({"ends.mjs":ends},call("ends.mjs","leaves",["615"],"done"),options);
    assert.deepEqual([result.code,result.stdout],[2,""],String(message));
    assert.match(result.stderr,message);
  }
  assert.deepEqual(await quiet.left(),{running:[],folders:[]});
});
