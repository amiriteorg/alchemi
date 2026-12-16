import type {ContractBinding} from "./handoff.js";
import { isDeepStrictEqual } from "node:util";
import { createHash } from "node:crypto";
import { approvePage, renderSummary, summarizeRender } from "./render.js";
import { closeSync, constants, fstatSync, lstatSync, openSync, readSync, realpathSync } from "node:fs";
import { isAbsolute, relative, sep } from "node:path";
import { z } from "zod";
import { item, selectTasks } from "../../../tools/agent-brief.mjs";
import {commandSummary} from "./command.js";
import {rustCheckSummary} from "./rust-check.js";
import {rustSummary,scheduledRustPair} from "./rust.js";
import { reviewReport } from "./review.js";

const sha = z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const count = z.number().int().nonnegative();
// JSON Schema transports the pattern but drops RegExp flags. Keep both cases explicit.
export const projectName = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9-]{0,38}\/(?!\.+$)[A-Za-z0-9_.-]{1,100}$/);
const verdict = reviewReport.shape.verdict;
const comparison = z.enum([...verdict.options, "unchanged"]);
const task = z.strictObject({
  scope:z.enum(["inventory","new"]), rule:z.string().regex(/^[A-Za-z0-9._-]{1,128}$/),
  priority:z.enum(["blocker","review"]), file:z.string().max(300).nullable(),
  line:count.positive().nullable(), side:z.enum(["base","head"]),
  suggestion:z.string(), verify:z.string(),
});
export const pull = z.strictObject({
  number:count.positive(), id:count.positive(), repositoryId:count.positive(),
  draft:z.boolean(), target:sha, newBlockers:count,
});
const source = z.strictObject({
  pull:pull.optional(),
  version:z.literal(1), repository:projectName, head:sha, base:sha.nullable(),
  generatedAt:z.iso.datetime(), verdict, behavior:reviewReport.shape.behavior,
  findings:count, blockers:count, comparison:comparison.optional(),
  newFindings:count.optional(), regressions:count.optional(), fixed:count.optional(),
  verifiedPatch:z.literal(false), tasks:z.array(task).max(12),
  // The standalone reader adds these fields for the exporting checkout.
  checkoutChecked:z.boolean().optional(), warnings:z.array(z.string()).optional(),
});
export type Brief = z.infer<typeof source>;

// Only operator files outside the checkout. Read one bounded descriptor even
// if the scheduler rotates its latest symlink during the request.
export function readExternal(root:string, file:string, expectedDigest?:string, limit=65536, compact:boolean|"pretty"=false,
  budget?:{remaining:number}):unknown {
  const bytes=readExternalBytes(root,file,expectedDigest,limit,budget);
  const data:unknown = JSON.parse(bytes.toString("utf8"));
  // Require the original CLI encoding, without duplicate keys or ambiguous UTF-8.
  if (compact && !bytes.equals(Buffer.from(JSON.stringify(data,null,compact==="pretty"?2:0)+"\n"))) throw Error("Invalid report encoding");
  return data;
}

// Keep the same descriptor, digest and containment checks for JSON Lines.
export function readExternalBytes(root:string,file:string,expectedDigest:string|undefined,limit:number,
  budget?:{remaining:number}) {
  if (!lstatSync(file).isFile()) throw Error("Expected a regular file");
  const path = realpathSync(file);
  const rel = relative(realpathSync(root), path);
  if (!(isAbsolute(rel) || rel.startsWith(".."+sep))) throw Error("In-tree brief");
  const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const info = fstatSync(fd);
    if (!info.isFile() || !info.size || info.size > limit) throw Error("Invalid brief file");
    if (budget) {
      if (info.size>budget.remaining) throw Error("Report byte budget exceeded");
      budget.remaining-=info.size;
    }
    const bytes = Buffer.alloc(info.size);
    if (readSync(fd,bytes,0,bytes.length,0)!==bytes.length || fstatSync(fd).size!==info.size)
      throw Error("Incomplete brief");
    if (expectedDigest !== undefined && createHash("sha256").update(bytes).digest("hex") !== expectedDigest)
      throw Error("Unexpected report digest");
    return bytes;
  } finally { closeSync(fd); }
}

export function readBrief(root:string, file:string, repo:string, pin?:string, encoding?:"pretty"):Brief {
  const b = source.parse(readExternal(root,file,pin,65536,encoding??(pin!==undefined)));
  const inventory=b.tasks.filter(t=>t.scope==="inventory");
  const delta=b.tasks.length-inventory.length;
  if (b.pull) {
    const consistent=(scope:"inventory"|"new", total:number, blockers:number, status?:string)=>{
      const tasks=b.tasks.filter(t=>t.scope===scope);
      return blockers<=total && status===(blockers?"blocked":total?"review":"no-new-findings") &&
        tasks.filter(t=>t.priority==="blocker").length<=blockers &&
        tasks.filter(t=>t.priority==="review").length<=total-blockers;
    };
    if (b.warnings?.length || !b.base || b.head===b.base || b.head===b.pull.target || b.behavior!=="unverified" ||
        b.regressions!==undefined || b.fixed!==undefined || b.newFindings===undefined ||
        !consistent("inventory",b.findings,b.blockers,b.verdict) ||
        !consistent("new",b.newFindings,b.pull.newBlockers,b.comparison)) throw Error("Inconsistent pull brief");
  }
  if (b.repository.toLowerCase()!==repo.toLowerCase() || b.blockers>b.findings ||
      inventory.length>b.findings || inventory.filter(t=>t.priority==="blocker").length>b.blockers ||
      (b.verdict==="no-new-findings" && (b.findings || b.behavior==="failed")) ||
      (b.blockers && b.verdict!=="blocked" && b.verdict!=="incomplete") ||
      (b.comparison==="unchanged" && (b.base!==b.head || b.newFindings)) ||
      (delta && (!b.base || !b.comparison || delta>(b.newFindings??0)))) throw Error("Inconsistent brief");
  return b;
}

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const labels=z.array(z.string().regex(/^[a-zA-Z0-9_. -]{1,128}$/)).max(12);
const tool=z.enum(["bun","eslint","jest","pnpm","tsc","tsx","vite","vitest"]);
const missingTools=z.strictObject({build:tool.optional(),test:tool.optional(),typecheck:tool.optional()});
const record=z.strictObject({
  pull:pull.optional(),base:sha.optional(),briefAt:z.iso.datetime().optional(),
  version:z.literal(1),kind:z.literal("contract"),repository:projectName,id:count.positive(),head:sha,
  generatedAt:z.iso.datetime(),reviewedAt:z.iso.datetime(),contractSha256:digest,workspaceSha256:digest.optional(),
  image:z.string().regex(/^sha256:[a-f0-9]{64}$/),behavior:z.enum(["passed","failed"]),
  total:count.positive(),failed:count,failures:labels,passed:labels,
  missingTools:missingTools.optional(),
  checkoutChecked:z.boolean().optional(),warnings:z.array(z.string()).optional(),
});
const driftCounts=z.strictObject({
  changed:count.positive().max(1000),total:count.min(2).max(1000),workspaceSha256:digest,
});
const interrupted=z.strictObject({
  ...record.pick({version:true,kind:true,repository:true,generatedAt:true,checkoutChecked:true,warnings:true}).shape,
  behavior:z.literal("unverified"),stage:z.literal("review"),head:z.null(),pr:count.positive().optional(),
  workspaceDrift:driftCounts.extend({
    attemptedHead:sha,reviewedAt:z.iso.datetime(),pull:pull.optional(),base:sha.optional(),briefAt:z.iso.datetime().optional(),
  }),
});
const driftSummary=driftCounts.extend({nextStep:z.string()});
const scheduled=z.strictObject({
  ...record.pick({head:true,generatedAt:true,reviewedAt:true,contractSha256:true,workspaceSha256:true,image:true,
    behavior:true,total:true,failed:true,missingTools:true}).shape,
  failedCases:labels,failedProjectChecks:labels,passed:labels,
  unlistedFailures:count,unlistedPasses:count,nextSteps:z.array(z.string()).max(3),
});

// Keep project script exits separate from assertion failures. Only known
// label formats survive, never advice, commands or exporter warnings.
const caseName=/^[a-z0-9_.-]+ (?:case [1-9]\d*(?: inputs)?|journey [1-9]\d*|api [1-9]\d* step [1-9]\d*)$/i;
const projectCheck=/^project (?:build|test|typecheck)$/;
function readScheduled({root,file,binding}:{root:string,file:string,binding?:ContractBinding},b:Brief) {
  if (binding && !binding.sha256) throw Error("Missing contract digest");
  const raw=readExternal(root,file,binding?.sha256??undefined,65536,!!binding);
  const failure=interrupted.safeParse(raw);
  if (failure.success) {
    const {repository,pr,generatedAt,workspaceDrift:d}=failure.data;
    const {changed,total,workspaceSha256,reviewedAt}=d;
    if (repository.toLowerCase()!==b.repository.toLowerCase() || d.attemptedHead!==b.head ||
        changed>total || Date.parse(reviewedAt)>Date.parse(generatedAt) ||
        pr!==b.pull?.number || !isDeepStrictEqual(d.pull,b.pull) || (b.pull
          ? d.base!==b.base || d.briefAt!==b.generatedAt || Date.parse(b.generatedAt)>Date.parse(reviewedAt)
          : d.base!==undefined || d.briefAt!==undefined)) throw Error("Inconsistent workspace diagnostic");
    const nextStep=`${changed} of ${total} pinned workspace inputs changed. Have the operator review the differences before approving a new plan and rerunning the checks.`;
    return {generatedAt,reviewedAt,workspaceDrift:{changed,total,workspaceSha256,nextStep}};
  }
  const c=record.parse(raw);
  const {head,generatedAt,reviewedAt,contractSha256,image,behavior,total,failed}=c;
  if (binding && (c.id!==binding.entry.id || behavior!==binding.entry.behavior || total!==binding.entry.total ||
      failed!==binding.entry.failed || Date.parse(reviewedAt)<Date.parse(b.generatedAt) ||
      Date.parse(generatedAt)>binding.end)) throw Error("Contract outside handoff");
  if (c.repository.toLowerCase()!==b.repository.toLowerCase() || head!==b.head ||
      failed>total || (failed>0)!==(behavior==="failed") ||
      c.failures.length!==Math.min(12,failed) || c.passed.length!==Math.min(12,total-failed) ||
      Date.parse(reviewedAt)>Date.parse(generatedAt)) throw Error("Inconsistent test record");
  // A branch and several PRs can share a head. Require the exact PR scan.
  if (!isDeepStrictEqual(b.pull,c.pull) || (b.pull
    ? c.id!==b.pull.repositoryId || c.base!==b.base || c.briefAt!==b.generatedAt ||
      Date.parse(b.generatedAt)>Date.parse(reviewedAt) || c.warnings?.length
    : c.base!==undefined || c.briefAt!==undefined)) throw Error("Inconsistent test scope");
  const named=[...c.failures,...c.passed].filter(k=>caseName.test(k)||projectCheck.test(k));
  if (new Set(named).size!==named.length) throw Error("Duplicate outcome");
  const failedCases=c.failures.filter(k=>caseName.test(k));
  const failedProjectChecks=c.failures.filter(k=>projectCheck.test(k));
  if (c.missingTools && (!Object.keys(c.missingTools).length ||
      Object.keys(c.missingTools).some(stage=>!failedProjectChecks.includes("project "+stage))))
    throw Error("Inconsistent tool evidence");
  const passed=c.passed.filter(k=>caseName.test(k)||projectCheck.test(k));
  const unlistedFailures=failed-failedCases.length-failedProjectChecks.length;
  const nextSteps=[];
  if (c.missingTools) nextSteps.push("Two clean guests lacked the listed tools on PATH. Provision the pinned toolchain and dependencies, then repeat the project checks in isolation.");
  else if (failedProjectChecks.length) nextSteps.push("Check the sandbox toolchain and dependencies. Reproduce the project check in isolation before attributing the failure to source code.");
  if (failedCases.length) nextSteps.push("Reproduce the failed cases with the pinned contract and image. Keep the expected answers fixed and rerun both attempts after the change.");
  if (unlistedFailures) nextSteps.push("Repeat the pinned nightly review to inspect unlisted failures.");
  return scheduled.parse({head,generatedAt,reviewedAt,contractSha256,image,behavior,total,failed,workspaceSha256:c.workspaceSha256,missingTools:c.missingTools,
    failedCases,failedProjectChecks,passed,unlistedFailures,unlistedPasses:total-failed-passed.length,nextSteps});
}

export function readPageApproval(root:string, brief:string, repo:string, render:string, pin:string,
  runtime:{plan:string,python:string,browser:string}) {
  const b=readBrief(root,brief,repo);
  const raw=readExternal(root,render,pin);
  const {planSha256}=z.object({planSha256:digest}).parse(raw);
  const plan=readExternal(root,runtime.plan,planSha256,2*1024*1024);
  return approvePage(raw,b.head,plan,runtime.python,runtime.browser);
}

// Independent read-only comparison. A match never supplies a scheduled test result.
const delta=z.strictObject({added:count.max(1000),missing:count.max(1000),changed:count.max(1000)});
export const workspaceReview=z.strictObject({
  version:z.literal(1),headCommit:sha,workspaceSha256:digest,approvedFiles:count.min(2).max(1000),
  dependencies:delta,config:delta,extras:delta,matches:z.boolean(),
  behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
});

export function checkWorkspace(raw:unknown,code:number,head:string,pin:string) {
  const r=workspaceReview.parse(raw);
  const sum=(field:keyof z.infer<typeof delta>)=>r.dependencies[field]+r.config[field]+r.extras[field];
  const changed=sum("changed"),missing=sum("missing"),added=sum("added");
  if (r.headCommit!==head || r.workspaceSha256!==pin || code!==(r.matches?0:1) ||
      r.matches!==(changed+missing+added===0) || r.extras.added ||
      changed+missing>r.approvedFiles || r.approvedFiles-missing+added>1000 ||
      r.config.changed+r.config.missing+r.extras.changed+r.extras.missing>r.approvedFiles-2)
    throw Error("Inconsistent workspace review");
  return r;
}

export const imageIssue=z.strictObject({
  status:z.enum(["unavailable","unlisted"]),
  roles:z.array(z.enum(["contract","selection","integration","isolation","rust","comparison"])).min(1).max(6),
});

export const inboxReport = z.strictObject({
  rustCheck:rustCheckSummary.optional(),
  pull:pull.optional(),
  repository:projectName, reviewedCommit:sha, previousCommit:sha.nullable(), generatedAt:z.iso.datetime(),
  warnings:z.array(z.enum(["stale","clock-skew","incomplete-brief","working-changes","incomplete-review",
    "tests-unavailable","tests-stale","render-unavailable","selected-unavailable","operator-tests-unavailable","python-comparisons-unavailable","integration-unavailable","challenge-unavailable","rust-unavailable","rust-check-unavailable","rust-approval-required",
    "workspace-inputs-changed","workspace-review-unavailable","regression-unavailable","regression-unverified",
    "isolation-unverified","isolation-unavailable",
    "command-unavailable","command-approval-required","command-comparison-unavailable"])),
  imageIssue:imageIssue.optional(),
  rendered:renderSummary.optional(),
  rust:z.union([rustSummary,scheduledRustPair]).optional(),
  command:commandSummary.optional(),
  scheduled:scheduled.optional(),
  selectionDrift:z.strictObject({baselineCommit:sha,changed:count.positive(),total:count.positive()}).optional(),
  workspaceDrift:driftSummary.optional(),
  workspaceReview:workspaceReview.optional(),
  autopilot:z.strictObject({
    verdict, findings:count, blockers:count, comparison:comparison.optional(),
    newFindings:count.optional(), tasks:z.array(task).max(12),
  }),
  working:z.strictObject({
    snapshotId:reviewReport.shape.snapshotId, verdict, changedFiles:count,
    findings:count, affectedTests:count, tests:z.array(z.string()).max(20),
    tasks:z.array(task).max(12),
  }),
  behavior:z.literal("unverified"), verifiedPatch:z.literal(false),
});

export function summarize(b:Brief, r:z.infer<typeof reviewReport>, tests?:{root:string,file:string,binding?:ContractBinding},
  render?:{root:string,file:string,digest:string}) {
  const warnings:string[] = [];
  const age = Date.now()-Date.parse(b.generatedAt);
  if (age>7200000) warnings.push("stale");
  if (age< -60000) warnings.push("clock-skew");
  if (b.verdict==="incomplete" || b.comparison==="incomplete") warnings.push("incomplete-brief");
  if (r.impact.changed.length) warnings.push("working-changes");
  if (r.verdict==="incomplete") warnings.push("incomplete-review");
  let results, workspaceDrift;
  if (tests) {
    try {
      const c=readScheduled(tests,b);
      if ([c.generatedAt,c.reviewedAt,...(b.pull?[b.generatedAt]:[])].some(t=>{
        const age=Date.now()-Date.parse(t);
        return age>7200000 || age< -60000;
      })) warnings.push("tests-stale");
      else if ("workspaceDrift" in c) {
        warnings.push("tests-unavailable");
        if (!warnings.includes("stale") && !warnings.includes("clock-skew")) workspaceDrift=c.workspaceDrift;
      } else results=c;
    } catch { warnings.push("tests-unavailable"); }
  }
  let rendered;
  if (render) {
    try {
      rendered=summarizeRender(readExternal(render.root,render.file,render.digest), b.head, render.digest);
    } catch { warnings.push("render-unavailable"); }
  }
  return inboxReport.parse({
    pull:b.pull, scheduled:results, workspaceDrift, rendered,
    repository:b.repository, reviewedCommit:b.head, previousCommit:b.base, generatedAt:b.generatedAt,
    warnings, behavior:"unverified", verifiedPatch:false,
    // Rebuild every suggestion from fixed local text. Never relay input prose.
    autopilot:{verdict:b.verdict,findings:b.findings,blockers:b.blockers,comparison:b.comparison,
      newFindings:b.newFindings,tasks:b.tasks.map(t=>item(t,t.scope))},
    working:{snapshotId:r.snapshotId,verdict:r.verdict,changedFiles:r.impact.changed.length,
      findings:r.findings.length,affectedTests:r.impact.tests.length,
      tests:r.impact.tests.filter(t=>t.length<=300 && !/[\r\n]/.test(t)).slice(0,20),
      tasks:selectTasks(undefined,r)},
  });
}
