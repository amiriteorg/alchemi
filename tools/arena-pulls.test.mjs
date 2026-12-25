import {execFileSync,spawnSync} from "node:child_process";
import {mkdtempSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import {merge,print,pulls} from "./arena-pulls.mjs";

const tool=fileURLToPath(new URL("arena-pulls.mjs",import.meta.url));
const person={NAME:"Ada",EMAIL:"ada@example.com",DATE:"2026-01-02T03:04:05Z"};
const env={...process.env,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1",
  ...Object.fromEntries(Object.entries(person).flatMap(([k,v])=>[["GIT_AUTHOR_"+k,v],["GIT_COMMITTER_"+k,v]]))};

const store=(body,note="")=>`${note}export function store(file, text) {
  try {
    file.write(text);
  } catch (error) {${body}
  }
}
`;

// One merged branch, one squash, one branch from elsewhere and one commit without a pull request.
function project(t) {
  const path=mkdtempSync(join(tmpdir(),"alchemi-pulls-"));
  t.after(()=>rmSync(path,{recursive:true,force:true}));
  const git=(...args)=>execFileSync("git",["-C",path,...args],{encoding:"utf8",env}).trim();
  const commit=(text,title)=>{
    writeFileSync(join(path,"store.mjs"),text);
    git("add","store.mjs");
    git("commit","-qm",title);
    return git("rev-parse","HEAD");
  };
  const branch=(name,title,...texts)=>{
    git("checkout","-qb",name);
    const tip=texts.map(text=>commit(text,"Change the store")).at(-1);
    git("checkout","-q","main");
    git("merge","-q","--no-ff",name,"-m",title);
    return tip;
  };
  git("init","-qb","main");
  writeFileSync(join(path,"store.test.mjs"),'import {store} from "./store.mjs";\nstore({write() {}}, "");\n');
  git("add","store.test.mjs");
  const start=commit(store("\n    report(error);"),"Start (#7)");
  const merged=branch("quiet","Merge pull request #11 from ada/quiet",store("\n    warn(error);"),store(""));
  const first=git("rev-parse","HEAD");
  const squash=commit(store("","// Keeps a text.\n"),"Say what it does (#12)");
  branch("sync/main","Merge pull request #13 from ada/sync/main",store("","// Keeps any text.\n"));
  commit(store("","// Keeps a text in a file.\n"),"Say it better");
  return {path,start,first,merged,squash,head:git("rev-parse","HEAD")};
}

test("each merged pull request is read with the commits that its author proposed",t=>{
  const {path,start,first,merged,squash,head}=project(t);
  const both=[{pull:11,base:start,head:merged},{pull:12,base:first,head:squash}];
  assert.deepEqual(pulls(path,{head,skip:"sync/"}),both);
  assert.deepEqual(pulls(path,{after:first,head,skip:"sync/"}),both.slice(1));
  assert.deepEqual(pulls(path,{head,skip:null}).map(({pull})=>pull),[11,12,13]);
});

test("a finding keeps its reason, and one that a rule stops reporting stays in the list",()=>{
  const at=(pull,line,rest={})=>({pull,rule:"quality.stub",file:"a.py",line,...rest});
  const earlier=[at(1,3,{why:"peer"}),at(2,5,{why:"gap"}),at(9,1,{why:"gap",gone:true})];
  assert.deepEqual(merge(earlier,[at(2,5),at(9,1),at(2,4)]),[
    at(1,3,{why:"peer",gone:true}),at(2,4,{why:null}),at(2,5,{why:"gap"}),at(9,1,{why:"gap"}),
  ]);
});

test("a replay asks for a reason until somebody gives one",t=>{
  const {path,head}=project(t), file=join(path,"corpus.json");
  const corpus={firstRun:"0",reasons:{},repositories:[
    {name:"ada/other",reports:[]},
    {name:"ada/store",after:null,head,skip:"sync/",exclude:[],large:false,reports:[]},
  ]};
  const run=(change=()=>{})=>{
    change(corpus.repositories[1]);
    writeFileSync(file,print(corpus));
    const {status,stdout,stderr}=spawnSync(process.execPath,[tool,file,"ada/store="+path],{encoding:"utf8",env});
    const text=readFileSync(file,"utf8");
    Object.assign(corpus,JSON.parse(text));
    assert.equal(text,print(corpus));
    return {status,stdout,stderr,now:corpus.repositories[1]};
  };
  const report={pull:11,rule:"quality.empty-catch",file:"store.mjs",line:4};
  const summary="ada/store: 2 pull requests, 1 without a finding, 1 findings\n";

  let {status,stdout,now}=run();
  assert.equal(status,1);
  assert.equal(stdout,summary+"  no reason yet: #11 store.mjs:4 quality.empty-catch\n");
  assert.deepEqual([now.pulls,now.clean,now.lines,now.reports],[2,1,1,[{...report,why:null}]]);

  ({status,stdout,now}=run(r=>{ r.reports[0].why="gap"; }));
  assert.deepEqual([status,stdout,now.reports],[0,summary,[{...report,why:"gap"}]]);

  const broken=run(r=>{ r.exclude=["vendor"]; });
  assert.equal(broken.status,2);
  assert.match(broken.stderr,/^#1[12]: .*"vendor" matches no supported file/);
  assert.deepEqual(broken.now.reports,[{...report,why:"gap"}]);
});
