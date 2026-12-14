// Operator-only entry point. The CLI creates the pack without credentials or network.
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {check, control, description, FixError, options, prove, sha} from "./fix-proof.mjs";
import {bounded, client, id, pinned, ReviewError, validateForge} from "./forge-api.mjs";

const script = fileURLToPath(import.meta.url);
const zero = "0".repeat(40);
const service = "git-receive-pack";
const media = "application/x-"+service+"-";

// Only the original smart HTTP push protocol and report-status are negotiated.
function packets(bytes) {
  const lines = [];
  for (let at=0; at<bytes.length;) {
    const header = bytes.toString("latin1",at,at+4);
    check(/^[0-9a-f]{4}$/.test(header) && lines.length<100000,"Invalid Git packet.");
    const size = parseInt(header,16);
    if (!size) {
      lines.push(null);
      at+=4;
      continue;
    }
    check(size>4 && size<=65520 && at+size<=bytes.length,"Invalid Git packet length.");
    lines.push(bytes.toString("utf8",at+4,at+size).replace(/\n$/,""));
    at+=size;
  }
  return lines;
}

async function createBranch(v,user,token,request,refs,branch,tree) {
  const {commit,packHex} = tree;
  check(sha.test(commit) && commit!==zero && commit!==v.head &&
    typeof packHex==="string" && packHex.startsWith("5041434b") &&
    packHex.length%2===0 && packHex.length<=16*1024*1024 && !/[^0-9a-f]/.test(packHex),
    "Missing verified Git pack.");
  const ref = "refs/heads/"+branch;
  const url = v.server+"/"+v.repo+".git/";
  const auth = "Basic "+Buffer.from(user+":"+token).toString("base64");
  async function exchange(body) {
    const type = media+(body?"result":"advertisement");
    const headers = {Authorization:auth,Accept:type,"Cache-Control":"no-cache"};
    if (body) headers["Content-Type"]=media+"request";
    const response = await request(url+(body?service:"info/refs?service="+service),{
      method:body?"POST":"GET",headers,redirect:"error",body,signal:AbortSignal.timeout(20000),
    });
    check(response.status===200 && response.headers.get("content-type")===type,
      "Forge refused Git access. Inspect the fix branch before retrying.");
    return packets(await bounded(response));
  }

  const lines = await exchange();
  check(lines[0]==="# service="+service && lines[1]===null && lines.at(-1)===null &&
    lines[2]?.split("\0")[1]?.split(" ").includes("report-status"),"Unsupported Git advertisement.");
  const tips = new Map();
  for (const line of lines.slice(2,-1)) {
    const [oid,name] = (line??"").split("\0")[0].split(" ");
    check(sha.test(oid) && name && !tips.has(name),"Invalid Git reference.");
    tips.set(name,oid);
  }
  check(!tips.has(ref) && tips.get("refs/heads/"+refs.source)===v.head &&
    tips.get("refs/heads/"+refs.target)===v.base,"Fix branch exists or reviewed tips moved.");

  // A zero old ID is a create even if another writer races the advertisement.
  // Never send an update, deletion, push option, or second command.
  const command = zero+" "+commit+" "+ref+"\0report-status\n";
  const length = (command.length+4).toString(16).padStart(4,"0");
  const reply = await exchange(Buffer.concat([
    Buffer.from(length+command+"0000"),Buffer.from(packHex,"hex"),
  ]));
  check(reply.length===3 && reply[0]==="unpack ok" && reply[1]==="ok "+ref && reply[2]===null,
    "Git did not confirm creation. Inspect the fix branch before retrying.");
}

export async function fix(args,env,request=fetch) {
  const v = options(args,script,true);
  check((env.ALCHEMI_PAUSED??"false")==="false","Alchemi paused or invalid pause setting.");
  if (v.mode==="suggest") return prove(v,env);
  const token = env.ALCHEMI_FIX_TOKEN;
  check(["gitlab","forgejo"].includes(v.forge) && /^[1-9]\d{0,14}$/.test(v["bot-id"]) &&
    token,"Expected a forge, bot ID and scoped fix token.");
  validateForge(v);
  const {active,reserve} = control(v);
  const guarded = (...args)=>{ active(); return request(...args); };
  const send = client(v,token,guarded,Date.now()+30*60*1000);
  const {data:bot} = await send("/user");
  const {lab,repo,current} = pinned(v,send);
  const user = lab?bot.username:bot.login;
  check(bot.id===Number(v["bot-id"]) && typeof user==="string" && /^[\w.-]+$/.test(user),
    "Unexpected forge account.");
  const refs = await current();
  check(typeof refs.message==="string" && !refs.message.includes("Alchemi-Fix:"),
    "Missing commit message or previous Alchemi fix.");
  reserve();
  const proof = prove(v,env,"git-pack");
  if (proof.code===1) return proof;
  const branch = "alchemi/fix-"+v.pr+"-"+v.head;
  const {commit} = proof.tree;
  await current(refs);
  await createBranch(v,user,token,guarded,refs,branch,proof.tree);

  const project = v.server+"/"+v.repo+(lab?"/-":"");
  const result = {mode:v.mode,branch,commit,diffId:proof.diff,url:project+"/commit/"+commit};
  async function fresh() {
    await current(refs);
    const {data:r} = await send(repo+(lab?"/repository/branches/":"/branches/")+encodeURIComponent(branch));
    check(r.name===branch && r.commit?.id===commit,"Unexpected fix branch.");
  }
  await fresh();
  if (v.mode==="stacked-pr") {
    const title = "Verified repair for "+(lab?"!":"#")+v.pr;
    const body = description(v,proof);
    const path = lab?"/merge_requests":"/pulls";
    const {data:p} = await send(repo+path,"POST",lab?
      {title,description:body,source_branch:branch,target_branch:refs.source}:
      {title,body,head:branch,base:refs.source});
    const number = lab?p.iid:p.number;
    const local = lab ?
      p.state==="opened" && p.project_id===refs.projectId && p.target_project_id===refs.projectId &&
        p.source_project_id===refs.projectId && p.source_branch===branch &&
        p.target_branch===refs.source && p.sha===commit :
      p.state==="open" && p.head?.repo?.full_name===v.repo && p.base?.repo?.full_name===v.repo &&
        p.head.ref===branch && p.head.sha===commit && p.base.ref===refs.source && p.base.sha===v.head;
    check(local && id(number) && number!==Number(v.pr),"Unexpected stacked review. Inspect the repository.");
    await fresh();
    result.url=project+path+"/"+number;
  }
  return {code:0,body:JSON.stringify(result)+"\n"};
}

if (process.argv[1] && resolve(process.argv[1])===script) {
  try {
    const {body,code} = await fix(process.argv.slice(2),process.env);
    process.stdout.write(body);
    process.exitCode=code;
  } catch (e) {
    console.error(e instanceof FixError || e instanceof ReviewError ? e.message :
      "Fix delivery failed. Check trusted inputs and remote state.");
    process.exitCode=2;
  }
}
