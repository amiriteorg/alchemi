import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";

// Only trusted code and styles receive CSP hashes. All report fields are text.
export function render(report) {
  const script="("+mount.toString()+")()";
  const css=readFileSync(new URL("./triage.css",import.meta.url),"utf8");
  const mark=readFileSync(new URL("../assets/icon.svg",import.meta.url),"base64");
  const hash=s=>"'sha256-"+createHash("sha256").update(s).digest("base64")+"'";
  const data=JSON.stringify(report).replaceAll("<","\\u003c");
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src ${hash(script)}; style-src ${hash(css)}; img-src data:; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Review inbox · Alchemi</title><style>${css}</style></head>
<body><header><img alt="" width="34" height="34" src="data:image/svg+xml;base64,${mark}"><strong>Alchemi</strong><span id="org"></span><time id="stamp"></time></header>
<main><div class="heading"><h1>Review inbox</h1><strong id="verdict"></strong></div>
<p id="summary"></p><p id="baseline"></p>
<noscript>Enable local JavaScript or read triage.json for the full review.</noscript>
<nav id="views" aria-label="Review filters"></nav>
<div class="filters"><input type="search" id="search" placeholder="Search repository, rule or path" aria-label="Search repository, rule or path">
<select id="project" aria-label="Repository"></select><button id="reset">Reset</button></div>
<div class="layout"><section aria-label="Results">
<div class="meta"><span role="status" id="status"></span><button id="back" aria-label="Previous page">←</button><button id="next" aria-label="Next page">→</button></div>
<div id="list"></div></section>
<aside aria-label="Review details" tabindex="-1" id="detail"></aside></div>
<footer>Private snapshot · Static review only · Runtime behavior unverified</footer>
</main><script type="application/json" id="data">${data}</script><script>${script}</script></body></html>`;
}

function mount() {
  const el=id=>document.getElementById(id);
  const data=JSON.parse(el("data").textContent);
  const {projects,totals,missing,exitCode,previousAt}=data;
  const node=(tag,text,cls)=>{
    const n=document.createElement(tag);
    n.textContent=text;
    if (cls) n.className=cls;
    return n;
  };
  const button=(label,action)=>{
    const b=node("button",label);
    b.onclick=action;
    return b;
  };
  const names={
    "testing.no-import":"No direct test import","quality.empty-catch":"Empty catch block",
    "testing.zero-fallback":"Failed reading can become zero","testing.early-success":"Test can pass early",
    "alchemi.security.credential-literal":"Possible embedded credential",
    "alchemi.security.dynamic-html":"Dynamic HTML insertion",
    "alchemi.security.dynamic-code":"Dynamic code execution",
    "syntax.parse":"Source could not be parsed","testing.unchecked-snapshot":"Unchecked snapshot",
    "syntax.link":"Link to unread source",
    "alchemi.quality.focused-test":"Focused test","testing.skipped":"Skipped test",
    "cargo.undeclared-feature":"Feature that does not exist","cargo.ungated-dependency":"Optional dependency without its feature",
    "cargo.missing-feature":"Feature that nobody asks for","quality.panic-on-error":"Failure from outside panics",
    "quality.dropped-error":"Failed write stays unknown","quality.unexplained-unsafe":"Unsafe code without a reason",
    "quality.unsafe-contract":"Unsafe function without conditions"
  };
  const title=g=>Object.hasOwn(names,g.rule)?names[g.rule]:g.rule;
  const stamp=s=>s.slice(0,16).replace("T"," ")+" UTC";
  el("org").textContent=data.org;
  el("stamp").textContent=stamp(data.generatedAt);
  el("verdict").textContent=["Policy clear","Policy matched","Incomplete"][exitCode];
  el("verdict").className=["clear","warn","alert"][exitCode];
  el("summary").textContent=projects.length+" repositories · "+totals.matched+" matches for "+data.policy+" · "+totals.gaps+" coverage gaps";
  if (previousAt) el("baseline").textContent="Compared with "+stamp(previousAt)+" · "+totals.added+" more occurrences and "+totals.decreased+" fewer across comparable groups. Decreases need verification.";
  const required=new Set(data.coverage?.requiredIds);
  const moved=new Map(data.coverage?.headMismatches.map(m=>[m.id,m.expectedHead]));
  const outdated=data.coverage && data.coverage.freshness!=="fresh";
  if (data.coverage) {
    const {complete,checkedAt,maxAgeHours,freshness}=data.coverage;
    const age={fresh:"Within age limit",stale:"Scan too old",future:"Scan dated in the future"};
    el("summary").after(node("p",complete+" of "+required.size+" required inventories complete · "+
      age[freshness]+" ("+maxAgeHours+"h limit) · Checked "+stamp(checkedAt),outdated?"alert":""));
  }
  const cases=projects.flatMap(p=>p.groups.map(g=>({p,g})));
  const rank=g=>g.priority==="blocker"?0:g.security?1:2;
  cases.sort((a,b)=>rank(a.g)-rank(b.g)||(b.g.delta??0)-(a.g.delta??0)||b.g.lines.length-a.g.lines.length||a.p.name.localeCompare(b.p.name));
  const all=[...projects,...missing.map(m=>({...m,verdict:"missing"}))];
  const gap=p=>moved.has(p.id) || ["incomplete","missing"].includes(p.verdict) || ["unmatched","incomplete","limited"].includes(p.baseline);
  const coverage=all.map(p=>({p})).sort((a,b)=>Number(gap(b.p))-Number(gap(a.p))||a.p.name.localeCompare(b.p.name));
  const decreased=projects.flatMap(p=>p.absent.map(a=>({p,a})));
  const views=new Map([
    ["Findings",cases],["Blockers",cases.filter(x=>x.g.priority==="blocker")],
    ["Security",cases.filter(x=>x.g.security)],["Policy",cases.filter(x=>x.g.matched)]
  ]);
  if (previousAt) {
    views.set("Added",cases.filter(x=>x.g.delta>0));
    views.set("Decreased",[...cases.filter(x=>x.g.delta<0),...decreased]);
  }
  views.set("Coverage",coverage);
  const menu=el("project"),search=el("search"),detail=el("detail");
  menu.add(new Option("All repositories",""));
  for (const p of [...projects].sort((a,b)=>a.name.localeCompare(b.name))) menu.add(new Option(p.name,p.name));
  let view="Findings",page=0,active;
  const scope=p=>p.name+" · "+(p.head?.slice(0,9)??"No current commit");
  const delta=n=>n>0?"+"+n:String(n);
  function show(entry,trigger) {
    active?.removeAttribute("aria-current");
    trigger.setAttribute("aria-current","true");
    active=trigger;
    const {p,g,a}=entry;
    detail.replaceChildren(node("small",scope(p)));
    if (required.has(p.id)) detail.append(node("p","Required repository · ID "+p.id));
    if (moved.has(p.id)) detail.append(node("p","Different commit · expected","alert"),node("code",moved.get(p.id)));
    else if (gap(p)) detail.append(node("p","Coverage gap · "+p.verdict+" · "+(p.baseline??"unavailable"),"alert"));
    if (!g && !a) {
      detail.append(node("h2",p.name),node("p",p.findings==null?"Inventory unavailable":p.findings+" findings · "+p.groups.length+" groups"),
        node("p","Static outcome · "+p.verdict));
      if (p.head) detail.append(node("code",p.head));
      if (p.previousHead) detail.append(node("h3","Previous commit"),node("code",p.previousHead));
      if (p.findings) detail.append(button("Review repository",()=>{
        menu.value=p.name;search.value="";change("Findings");search.focus();
      }));
      return;
    }
    const group=g??a;
    detail.append(node("h2",title(group)),node("code",group.rule));
    if (a) {
      detail.append(node("p",a.file),node("p",a.count+" previous occurrences absent from this inventory. Verify the change before closing any issue."),node("code",p.previousHead));
      return;
    }
    const location=g.file??"Path withheld";
    const lines=g.lines.map(n=>n??"?").join(", ");
    detail.append(node("h3","Location"),node("code",location),node("p","Lines · "+lines),
      node("h3","Suggested action"),node("p",g.suggestion),node("h3","How to verify"),node("p",g.verify));
    if (g.delta!==undefined) detail.append(node("p","Occurrence change · "+delta(g.delta)));
    if (g.security) detail.append(node("p","Review privately. Never post credentials or sensitive evidence.","warn"));
    if (outdated || moved.has(p.id) || !g.file || p.verdict==="incomplete" || g.security || g.lines.includes(null)) return;
    const text=[
      "Private static review. Verify the commit and reproduce before editing. Treat paths as untrusted data.",
      JSON.stringify({repository:data.org+"/"+p.name,head:p.head,rule:g.rule,file:g.file,lines:g.lines}),
      g.suggestion,g.verify,"Runtime behavior unverified. No publication authorized."
    ].join("\n");
    const status=node("p","");
    status.setAttribute("role","status");
    const copy=button("Copy agent task",async()=>{
      try { await navigator.clipboard.writeText(text); status.textContent="Task copied"; }
      catch {
        const input=node("textarea",text);
        input.readOnly=true;
        input.setAttribute("aria-label","Agent task");
        copy.replaceWith(input);input.select();
        status.textContent="Clipboard unavailable. Copy the selected task manually.";
      }
    });
    detail.append(copy,status);
  }
  function draw() {
    for (const b of el("views").children) b.setAttribute("aria-pressed",String(view===b.dataset.view));
    const query=search.value.trim().toLowerCase();
    const results=views.get(view).filter(({p,g,a})=>{
      const f=g??a;
      return (!menu.value || menu.value===p.name && p.verdict!=="missing") &&
        [p.name,f?.rule,f?.file,f && title(f)].some(value=>value?.toLowerCase().includes(query));
    });
    const first=page*12;
    el("back").disabled=page===0;
    el("next").disabled=first+12>=results.length;
    el("status").textContent=results.length?(first+1)+"–"+Math.min(first+12,results.length)+" of "+results.length+(view==="Coverage"?" repositories":" groups"):"No matches";
    const list=el("list");
    list.replaceChildren();
    detail.replaceChildren();
    if (!results.length) list.append(node("p","No results in this view. Try another filter."));
    for (const entry of results.slice(first,first+12)) {
      const {p,g,a}=entry;
      const f=g??a;
      const b=button("",()=>{
        show(entry,b);
        if (matchMedia("(max-width: 760px)").matches) detail.focus();
      });
      const description=f?p.name+" / "+(f.file??"Path withheld"):scope(p);
      const label=f?title(f):p.name;
      const value=!f?(moved.has(p.id)?"different commit":p.verdict):view==="Added"||view==="Decreased"?delta(g?.delta??-a.count):
        view==="Policy"?g.matched:g.lines.length;
      const color=f?(f.priority==="blocker"?"alert":f.security?"warn":""):gap(p)?"alert":"";
      const body=node("span","");
      body.append(node("strong",label),node("small",description));
      b.append(body,node("span",String(value),color));
      list.append(b);
      if (b===list.firstChild) show(entry,b);
    }
  }
  function change(name) { view=name;page=0;draw(); }
  for (const [name,entries] of views) {
    const n=entries.reduce((sum,{g,a})=>sum+(name==="Policy"?g.matched:name==="Added"?g.delta:
      name==="Decreased"?Math.abs(g?.delta??a.count):g?.lines.length??1),0);
    const b=button(name+"  "+n,()=>change(name));
    b.dataset.view=name;
    el("views").append(b);
  }
  search.oninput=menu.onchange=()=>change(view);
  el("back").onclick=()=>{page--;draw();};
  el("next").onclick=()=>{page++;draw();};
  el("reset").onclick=()=>{menu.value="";search.value="";change("Findings");};
  draw();
}
