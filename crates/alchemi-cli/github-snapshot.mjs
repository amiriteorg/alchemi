// Operator-side acquisition only. Fetch into an empty repository without checking out files.
// The Rust reviewer gets a commit and a path, never a GitHub token or a configured remote.
import {spawn} from "node:child_process";
import {closeSync, mkdtempSync, openSync, rmSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";

const binary = fileURLToPath(new URL("../../target/release/alchemi", import.meta.url));

export function run(command, args, settings, timeout, stdout="ignore") {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {...settings, detached:true, stdio:["ignore",stdout,"ignore"]});
    let expired = false;
    const timer = setTimeout(() => {
      expired = true;
      // The transport can have a remote helper and index-pack running.
      try { process.kill(-child.pid, "SIGKILL"); } catch { child.kill("SIGKILL"); }
    }, timeout);
    child.once("error", err => { clearTimeout(timer); reject(err); });
    child.once("close", code => {
      clearTimeout(timer);
      resolve(expired ? null : code);
    });
  });
}

export async function inspect({repository, head, base, output, runtime, render, selected, embeddedPython, env}, execute = run) {
  const commit = id => typeof id==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(id);
  if (!/^[a-z0-9-]+\/[a-z0-9_.-]+$/i.test(repository) || /^\.+$/.test(repository.split("/")[1]) ||
      !commit(head) || (base!==undefined && !commit(base))) throw Error("Invalid snapshot");
  if (embeddedPython && (embeddedPython!==true || base || runtime || render || selected))
    throw Error("Embedded hints require a static nightly inventory");
  if (selected && (typeof selected!=="function" || !base || render || runtime || env.ALCHEMI_GITHUB_TOKEN))
    throw Error("Invalid selection scope");
  if (render && (!base || runtime || env.ALCHEMI_GITHUB_TOKEN)) throw Error("Invalid render scope");
  const cwd = mkdtempSync(join(tmpdir(), "alchemi-org-"));
  const clean = {
    PATH:env.PATH, GIT_CONFIG_GLOBAL:"/dev/null", GIT_CONFIG_NOSYSTEM:"1",
    GIT_TERMINAL_PROMPT:"0", GIT_ALLOW_PROTOCOL:"https", GIT_NO_LAZY_FETCH:"1",
  };
  try {
    if (await execute("git", ["init","--quiet","--template=","--object-format=sha1"],
      {cwd,env:clean}, 10000) !== 0) return {error:"init"};
    const auth = {...clean};
    if (env.ALCHEMI_GITHUB_TOKEN) {
      const basic = Buffer.from("x-access-token:" + env.ALCHEMI_GITHUB_TOKEN).toString("base64");
      auth.GIT_CONFIG_COUNT = "1";
      auth.GIT_CONFIG_KEY_0 = "http.https://github.com/.extraHeader";
      auth.GIT_CONFIG_VALUE_0 = "Authorization: Basic " + basic;
    }
    // A background repack can still be writing when this disposable repository is removed.
    const fetch = id => execute("git", ["-c","http.followRedirects=false","-c","fetch.fsckObjects=true",
      "fetch","--no-auto-maintenance","--depth=1","--no-tags","--no-recurse-submodules","--no-write-fetch-head",
      "https://github.com/" + repository + ".git", id], {cwd,env:auth}, 120000);
    if (await fetch(head) !== 0) return {error:"download"};
    if (selected) {
      if (base!==head && await fetch(base)!==0) return {error:"base-download"};
      return await selected({binary,cwd,env:clean});
    }
    if (render) {
      if (base!==head && await fetch(base)!==0) return {error:"base-download"};
      const args=["render",cwd,"--head",head,"--plan",render.plan,"--python-image",render.python,
        "--browser-image",render.browser,"--docker-socket",render.socket];
      const fd=openSync(output,"wx",0o600);
      try { return {code:await execute(binary,args,{cwd,env:clean},1200000,fd)}; }
      finally { closeSync(fd); }
    }
    const review = async (scope,dir) => {
      const args = ["ci", cwd, ...scope, "--head", head, "--output", dir];
      if (embeddedPython) args.push("--embedded-python");
      if (runtime) args.push("--spec", runtime.spec, "--sandbox-image", runtime.image,
        "--docker-socket", runtime.socket);
      if (runtime?.workspace) {
        if (base) throw Error("Workspace checks require a nightly snapshot");
        args.push("--workspace",runtime.workspace);
        if (runtime.diagnostics) {
          const fd=openSync(runtime.diagnostics,"wx",0o600);
          try { return await execute(binary,[...args,"--workspace-diagnostics"],{cwd,env:clean},900000,fd); }
          finally { closeSync(fd); }
        }
      }
      return execute(binary, args, {cwd,env:clean}, runtime ? 900000 : 120000);
    };
    const code = await review(["--nightly"],output);
    if (!base || base===head || ![0,1].includes(code)) return {code};
    // Keep the head inventory even when the previous commit is no longer available.
    try {
      if (await fetch(base)!==0) return {code,changeError:"base-download"};
      return {code,changeCode:await review(["--base",base],join(output,"changes"))};
    } catch {
      return {code,changeError:"comparison"};
    }
  } finally {
    rmSync(cwd, {recursive:true,force:true});
  }
}
