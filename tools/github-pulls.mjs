// Static PR discovery only. Never fetch a URL, branch or fork supplied by a PR.
import {mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {isDeepStrictEqual} from "node:util";

const limit=10;
const id=value=>Number.isSafeInteger(value) && value>0;
const commit=value=>typeof value==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(value);
function requireValid(value) {
  if (!value) throw Error("Inconsistent pull metadata");
}

export function validPullScope(names,selected) {
  const lower=names.map(n=>n.toLowerCase());
  return names.length<=limit && new Set(lower).size===names.length &&
    lower.every(n=>/^[a-z0-9_.-]{1,100}$/.test(n) && !/^\.+$/.test(n) &&
      (!selected.length || selected.some(s=>s.toLowerCase()===n)));
}

async function list(get,path,repo,repository) {
  const {data,next}=await get(path+"/pulls?state=open&per_page=11&sort=created&direction=asc");
  requireValid(Array.isArray(data) && !next);
  const numbers=new Set(), ids=new Set();
  return data.map(p=>{
    const ref=p.base?.ref;
    requireValid(p.state==="open" && id(p.number) && id(p.id) && !numbers.has(p.number) && !ids.has(p.id) &&
      typeof p.draft==="boolean" && p.base.repo?.id===repo.id &&
      p.base.repo.full_name.toLowerCase()===repository.toLowerCase() && commit(p.head?.sha) &&
      typeof ref==="string" && ref.length>0 && ref.length<=255 && !ref.split("/").some(s=>!s || /^\.+$/.test(s)));
    numbers.add(p.number);
    ids.add(p.id);
    return {number:p.number,id:p.id,draft:p.draft,head:p.head.sha,ref};
  }).sort((a,b)=>a.number-b.number);
}

// A pull's base.sha may still describe a previous tip of its target.
async function targets(get,path,pulls) {
  const tips=new Map();
  for (const {ref} of pulls) {
    if (tips.has(ref)) continue;
    const {data}=await get(path+"/branches/"+encodeURIComponent(ref));
    requireValid(data.name===ref && commit(data.commit?.sha));
    tips.set(ref,data.commit.sha);
  }
  return tips;
}

async function commonAncestor(get,path,target,head) {
  const route=path+"/compare/"+target+"..."+head;
  const {data}=await get(route+"?per_page=1");
  const base=data.merge_base_commit?.sha;
  requireValid(data.url?.toLowerCase()==="https://api.github.com"+route.toLowerCase() &&
    data.base_commit?.sha===target && commit(base) && base!==head && id(data.ahead_by) &&
    (data.status==="ahead" ? base===target : data.status==="diverged" && base!==target));
  return base;
}

export async function reviewPulls(root,owner,names,known,pins,get,review) {
  const dir=join(root,"pulls");
  mkdirSync(dir,{mode:0o700});
  let remaining=limit,exitCode=0;
  const projects=[];
  for (const name of names) {
    const key=name.toLowerCase(),repo=known.get(key);
    const project={name:repo?.name??name,id:repo?.id,requests:[]};
    projects.push(project);
    let stage="not-visible",work;
    try {
      requireValid(repo && !repo.excluded);
      stage="repository-changed";
      if (pins) requireValid(![...pins].some(([n,p])=>(n===key)!==(p.id===repo.id)));
      const repository=owner+"/"+repo.name,path="/repos/"+repository;
      stage="discovery";
      const pulls=await list(get,path,repo,repository);
      stage="limit";
      requireValid(pulls.length<=remaining);
      remaining-=pulls.length;
      if (!pulls.length) continue;
      stage="target";
      const before=await targets(get,path,pulls);
      stage="snapshot";
      work=mkdtempSync(join(dir,".pending-"));
      const requests=[];
      for (const {ref,...pull} of pulls) {
        const target=before.get(ref);
        const row={...pull,target,behavior:"unverified",verdict:"incomplete"};
        requests.push(row);
        let failure="comparison";
        try {
          row.base=await commonAncestor(get,path,target,row.head);
          failure="review";
          const prefix="pulls/repo-"+repo.id+"/pr-"+row.number;
          const destination=join(work,"pr-"+row.number);
          mkdirSync(destination,{mode:0o700});
          const result=await review(repo,destination,row.head,row.base);
          requireValid(!result.error && result.changes?.digest && result.changes.verdict!=="incomplete");
          row.verdict=result.verdict;
          row.findings=result.findings;
          row.blockers=result.blockers;
          row.changes={...result.changes,digest:prefix+"/"+result.changes.digest};
          row.brief=prefix+"/agents/"+key+".json";
          exitCode=Math.max(exitCode,row.changes.verdict==="no-new-findings"?0:1);
        } catch {
          row.error=failure;
          exitCode=2;
          rmSync(join(work,"pr-"+row.number),{force:true,recursive:true});
        }
      }
      stage="tips-changed";
      requireValid(isDeepStrictEqual(before,await targets(get,path,pulls)) &&
        isDeepStrictEqual(pulls,await list(get,path,repo,repository)));
      renameSync(work,join(dir,"repo-"+repo.id));
      work=undefined;
      project.requests=requests;
    } catch {
      project.error=stage;
      exitCode=2;
    } finally {
      if (work) rmSync(work,{force:true,recursive:true});
    }
  }
  // Only projects whose final tip check succeeded have published requests.
  // Read one private file per PR so agents never need the owner summary.
  for (const project of projects) {
    const name=project.name.toLowerCase();
    for (const row of project.requests) {
      if (!row.brief) continue;
      const brief=JSON.parse(readFileSync(join(root,row.brief),"utf8"));
      const data=pullBrief(owner,project,row,brief);
      const folder=join(dir,"inbox",name);
      mkdirSync(folder,{recursive:true,mode:0o700});
      writeFileSync(join(folder,"pr-"+row.number+".json"),JSON.stringify(data,null,2)+"\n",
        {flag:"wx",mode:0o600});
      row.inbox="pulls/inbox/"+name+"/pr-"+row.number+".json";
    }
  }
  return {projects,exitCode};
}

export function pullBrief(owner,project,row,brief) {
  requireValid(brief.head===row.head && brief.base===row.base && brief.behavior==="unverified" &&
    brief.repository===owner+"/"+project.name && brief.newFindings===row.changes.findings &&
    brief.comparison===row.changes.verdict && brief.verifiedPatch===false);
  return {...brief,pull:{number:row.number,id:row.id,repositoryId:project.id,target:row.target,
    draft:row.draft,newBlockers:row.changes.blockers}};
}

export function pullDigest(pulls) {
  const lines=["## Open pull requests","","| Project | Pull | Head | Changes | New | Blockers | Agent |",
    "| --- | --- | --- | --- | ---: | ---: | --- |"];
  for (const p of pulls.projects) {
    const label="`"+p.name+"`";
    if (!p.requests.length) lines.push("| "+label+" | — | — | "+(p.error?"incomplete ("+p.error+")":"none open")+" | — | — | — |");
    for (const r of p.requests) {
      const c=r.changes;
      lines.push("| "+[label,"#"+r.number+(r.draft?" (draft)":""),r.head.slice(0,12),
        c?"["+c.verdict+"]("+c.digest+")":"incomplete ("+r.error+")",c?.findings??"—",c?.blockers??"—",
        r.brief?"[Brief]("+r.brief.replace(/\.json$/,".md")+")":"—"].join(" | ")+" |");
    }
  }
  return [...lines,""];
}
