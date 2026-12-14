// Shared, bounded HTTPS transport and review identity checks for self-hosted forges.
const id = n => Number.isSafeInteger(n) && n>0;
class ReviewError extends Error {}
function check(ok,message) {
  if (!ok) throw new ReviewError(message);
}
function validateForge(v) {
  const server = new URL(v.server);
  check(server.protocol==="https:" && !server.username && !server.password &&
    !server.search && !server.hash && /^[/a-zA-Z0-9_.-]+$/.test(server.pathname),
    "Expected a trusted HTTPS installation URL.");
  v.server = server.href.replace(/\/$/,"");
  const parts = v.repo.split("/");
  check(parts.length>=2 && (parts.length===2 || v.forge==="gitlab") &&
    parts.every(p=>/^[a-zA-Z0-9_.-]+$/.test(p) && !/^\.+$/.test(p)),
    "Invalid repository path.");
}

export async function bounded(response) {
  const chunks = [];
  let size = 0;
  for await (const chunk of response.body) {
    size+=chunk.length;
    check(size<=8*1024*1024,"Forge response exceeded the size limit.");
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

function client(v,token,request,deadline) {
  const lab = v.forge==="gitlab";
  const url = v.server+(lab?"/api/v4":"/api/v1");
  const headers = {"Content-Type":"application/json",Accept:"application/json",
    ...(lab?{"PRIVATE-TOKEN":token}:{Authorization:"token "+token})};
  return async (path,method="GET",body) => {
    const left = deadline-Date.now();
    check(left>0,"Review deadline reached.");
    const response = await request(url+path,{method,headers,redirect:"error",
      signal:AbortSignal.timeout(Math.min(left,20000)),
      body:body===undefined?undefined:JSON.stringify(body)});
    check(response.status===(method==="POST"?201:200),"Forge refused the request.");
    return {data:JSON.parse((await bounded(response)).toString("utf8")),headers:response.headers};
  };
}

function pinned(v,send) {
  const lab = v.forge==="gitlab";
  const repo = lab?"/projects/"+encodeURIComponent(v.repo):"/repos/"+v.repo;
  const pull = repo+(lab?"/merge_requests/":"/pulls/")+v.pr;
  let projectId;
  async function current(previous) {
    if (lab && !previous) {
      const {data:project} = await send(repo);
      check(id(project.id) && project.path_with_namespace===v.repo,"Unexpected GitLab project.");
      projectId = project.id;
    }
    const {data:p} = await send(pull);
    const source = lab?p.source_branch:p.head?.ref;
    const target = lab?p.target_branch:p.base?.ref;
    const local = lab ?
      p.state==="opened" && String(p.iid)===v.pr && p.project_id===projectId &&
        p.source_project_id===p.project_id && p.target_project_id===p.project_id && p.sha===v.head :
      p.state==="open" && String(p.number)===v.pr && p.head?.sha===v.head && p.base?.sha===v.base &&
        p.head.repo?.full_name===v.repo && p.base.repo?.full_name===v.repo;
    check(local && source && target && source!==target && !source.toLowerCase().startsWith("alchemi/") &&
      (!previous || (previous.source===source && previous.target===target)),
      "Expected an open same-project review at the pinned revisions.");
    const branches = repo+(lab?"/repository/branches/":"/branches/");
    let message;
    for (const [name,expected] of [[source,v.head],[target,v.base]]) {
      check(name!=="." && name!=="..","Invalid branch.");
      const {data:branch} = await send(branches+encodeURIComponent(name));
      check(branch.name===name && branch.commit?.id===expected,"A reviewed branch moved.");
      if (name===source) message = branch.commit.message;
    }
    return {source,target,projectId,message};
  }

  return {lab,repo,pull,current};
}

export {check, client, id, pinned, ReviewError, validateForge};
