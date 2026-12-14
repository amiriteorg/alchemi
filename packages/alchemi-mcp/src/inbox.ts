import { closeSync, constants, fstatSync, lstatSync, openSync, readSync, realpathSync } from "node:fs";
import { isAbsolute, relative, sep } from "node:path";
import { z } from "zod";
import { item, selectTasks } from "../../../tools/agent-brief.mjs";
import { reviewReport } from "./review.js";

const sha = z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const count = z.number().int().nonnegative();
export const projectName = z.string().regex(/^[a-z0-9][a-z0-9-]{0,38}\/(?!\.+$)[a-z0-9_.-]{1,100}$/i);
const verdict = reviewReport.shape.verdict;
const comparison = z.enum([...verdict.options, "unchanged"]);
const task = z.strictObject({
  scope:z.enum(["inventory","new"]), rule:z.string().regex(/^[a-z0-9._-]{1,128}$/i),
  priority:z.enum(["blocker","review"]), file:z.string().max(300).nullable(),
  line:count.positive().nullable(), side:z.enum(["base","head"]),
  suggestion:z.string(), verify:z.string(),
});
const source = z.strictObject({
  version:z.literal(1), repository:projectName, head:sha, base:sha.nullable(),
  generatedAt:z.iso.datetime(), verdict, behavior:reviewReport.shape.behavior,
  findings:count, blockers:count, comparison:comparison.optional(),
  newFindings:count.optional(), regressions:count.optional(), fixed:count.optional(),
  verifiedPatch:z.literal(false), tasks:z.array(task).max(12),
  // The standalone reader adds these fields for the exporting checkout.
  checkoutChecked:z.boolean().optional(), warnings:z.array(z.string()).optional(),
});
type Brief = z.infer<typeof source>;

// Only operator files outside the checkout. Read one bounded descriptor even
// if the scheduler rotates its latest symlink during the request.
export function readBrief(root:string, file:string, repo:string):Brief {
  if (!lstatSync(file).isFile()) throw Error("Expected a regular file");
  const path = realpathSync(file);
  const rel = relative(realpathSync(root), path);
  if (!(isAbsolute(rel) || rel.startsWith(".."+sep))) throw Error("In-tree brief");
  const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const info = fstatSync(fd);
    if (!info.isFile() || !info.size || info.size > 65536) throw Error("Invalid brief file");
    const bytes = Buffer.alloc(info.size);
    if (readSync(fd,bytes,0,bytes.length,0)!==bytes.length || fstatSync(fd).size!==info.size)
      throw Error("Incomplete brief");
    const b = source.parse(JSON.parse(bytes.toString("utf8")));
    const inventory=b.tasks.filter(t=>t.scope==="inventory");
    const delta=b.tasks.length-inventory.length;
    if (b.repository.toLowerCase()!==repo.toLowerCase() || b.blockers>b.findings ||
        inventory.length>b.findings || inventory.filter(t=>t.priority==="blocker").length>b.blockers ||
        (b.verdict==="no-new-findings" && (b.findings || b.behavior==="failed")) ||
        (b.blockers && b.verdict!=="blocked" && b.verdict!=="incomplete") ||
        (b.comparison==="unchanged" && (b.base!==b.head || b.newFindings)) ||
        (delta && (!b.base || !b.comparison || delta>(b.newFindings??0)))) throw Error("Inconsistent brief");
    return b;
  } finally { closeSync(fd); }
}

export const inboxReport = z.strictObject({
  repository:projectName, reviewedCommit:sha, previousCommit:sha.nullable(), generatedAt:z.iso.datetime(),
  warnings:z.array(z.enum(["stale","clock-skew","incomplete-brief","working-changes","incomplete-review"])),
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

export function summarize(b:Brief, r:z.infer<typeof reviewReport>) {
  const warnings:string[] = [];
  const age = Date.now()-Date.parse(b.generatedAt);
  if (age>7200000) warnings.push("stale");
  if (age< -60000) warnings.push("clock-skew");
  if (b.verdict==="incomplete" || b.comparison==="incomplete") warnings.push("incomplete-brief");
  if (r.impact.changed.length) warnings.push("working-changes");
  if (r.verdict==="incomplete") warnings.push("incomplete-review");
  return inboxReport.parse({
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
