// The second fixture image sets ALCHEMI_FIXTURE_GUARD=1. Both are operator supplied.
import {test} from "node:test";
import assert from "node:assert/strict";
import {mkdtempSync, rmSync, writeFileSync} from "node:fs";
import {execFileSync, spawnSync} from "node:child_process";
import {join, resolve} from "node:path";
import {tmpdir} from "node:os";

const {ALCHEMI_RUST_IMAGE:image, ALCHEMI_RUST_COMPARE_IMAGE:other, ALCHEMI_DOCKER_SOCKET:socket}=process.env;
const binary=resolve("target/release/alchemi");

function compare(t,code,exit) {
  assert.ok(image && other && socket);
  const cwd=mkdtempSync(join(tmpdir(),"alchemi-comparison-"));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  const env={PATH:process.env.PATH,GIT_CONFIG_NOSYSTEM:"1",GIT_CONFIG_GLOBAL:"/dev/null"};
  const git=(...args)=>execFileSync("git",args,{cwd,env,encoding:"utf8"}).trim();
  git("init","-q");
  writeFileSync(join(cwd,"Cargo.toml"),"[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n[lib]\npath='lib.rs'\n");
  writeFileSync(join(cwd,"Cargo.lock"),"version=4\n[[package]]\nname='fixture'\nversion='0.1.0'\n");
  writeFileSync(join(cwd,"build.rs"),`fn main(){
    if std::env::var_os("ALCHEMI_FIXTURE_GUARD").is_some(){println!("cargo:rustc-cfg=other");}
  }`);
  writeFileSync(join(cwd,"lib.rs"),code);
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","commit","-qm","fixture");
  const args=["rust-test",cwd,"--head",git("rev-parse","HEAD"),"--package","fixture",
    "--probe-returns","lib.rs","--sandbox-image",image,"--compare-image",other];
  const plan=JSON.parse(execFileSync(binary,[...args,"--plan"],{cwd,env}));
  const r=spawnSync(binary,[...args,"--snapshot",plan.original.snapshotId,
    "--compare-snapshot",plan.alternative.snapshotId,"--docker-socket",socket],{cwd,env,encoding:"utf8"});
  assert.equal(r.status,exit,r.stderr);
  assert.doesNotMatch(r.stdout+r.stderr,/private_|signature|"returns"/i);
  const report=JSON.parse(r.stdout);
  assert.equal(report.verifiedPatch,false);
  assert.equal(report.behavior,["passed","failed","unverified"][exit]);
  return report;
}

test("guard deltas preserve the original gap and flag new and persistent skips",t=>{
  const result=compare(t,`#[test] fn private_a(){if !cfg!(other){return;} assert!(true);}
#[test] fn private_b(){if cfg!(other){return;} assert!(true);}
#[test] fn private_c(){if true{return;} panic!();}
#[test] fn private_d(){if false{return;} assert!(true);}`,2);
  assert.deepEqual(result.comparison,{status:"matched",newlyReached:[1],newlySkipped:[2],stillSkipped:[3]});
  assert.deepEqual(result.original.returnProbe.returnedEarly,[1,3]);
  assert.deepEqual(result.alternative.returnProbe.returnedEarly,[2,3]);
});

test("identical counts cannot mask a changed test identity",t=>{
  const result=compare(t,`#[test] fn private_case(){if false{return;} assert!(true);}
#[cfg(other)] #[test] fn private_new(){}
#[cfg(not(other))] #[test] fn private_old(){}`,2);
  assert.deepEqual(result.original.attempts,result.alternative.attempts);
  assert.deepEqual(result.comparison,{status:"differentSuite"});
});

test("a failed alternative preserves the failure and withholds deltas",t=>{
  const result=compare(t,"#[test] fn private_case(){if false{return;} assert!(!cfg!(other));}",1);
  assert.equal(result.alternative.reason,"testFailure");
  assert.deepEqual(result.comparison,{status:"inconclusive"});
});

test("the same complete suite can pass on both images",t=>{
  const result=compare(t,"#[test] fn private_case(){if false{return;} assert!(true);}",0);
  assert.deepEqual(result.comparison,{status:"matched",newlyReached:[],newlySkipped:[],stillSkipped:[]});
});
