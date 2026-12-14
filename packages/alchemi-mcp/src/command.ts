// Validate the exact CLI plan and verdict on both sides of the worker boundary.
import {createHash} from "node:crypto";
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const commit=z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const fields=["exitCode","stdout","stderr","generatedFiles"] as const;
const count=z.number().int().min(0).max(1024);
const drift=z.strictObject({missing:count,changed:count,unexpected:count});
const behavior=z.enum(["passed","failed","unverified"]);
const item=z.strictObject({
  id:z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/),
  behavior,reason:z.enum(["plan","match","mismatch","inconsistent","incomplete"]),
  completed:z.number().int().min(0).max(2),mismatches:z.array(z.enum(fields)).max(4),drift:drift.optional(),
});
const cases=z.array(item).min(1).max(16);
const common={headCommit:commit,snapshotId:digest,image:z.string().regex(/^sha256:[a-f0-9]{64}$/),cases,behavior};
const modules=(suffix:RegExp)=>z.array(z.string().max(1023).regex(suffix)).min(1).max(17);
const report=z.discriminatedUnion("version",[
  z.strictObject({...common,version:z.literal(1),inputs:modules(/^[a-zA-Z0-9_.\/-]+\.(?:js|ts|mjs|cjs)$/)}),
  z.strictObject({...common,version:z.literal(2),inputs:modules(/^[a-zA-Z0-9_.\/-]+\.py$/),generatedFiles:count.positive()}),
]);
export type CommandPlan=z.infer<typeof report>;

export function commandPlan(raw:unknown) {
  const plan=report.parse(raw);
  if (plan.behavior!=="unverified" || new Set(plan.inputs).size!==plan.inputs.length ||
      new Set(plan.cases.map(c=>c.id)).size!==plan.cases.length ||
      plan.cases.some(c=>c.behavior!=="unverified" || c.reason!=="plan" || c.completed || c.drift || c.mismatches.length))
    throw Error("Expected an unexecuted command plan");
  return plan;
}

export function checkedCommand(raw:unknown,code:number,plan:CommandPlan) {
  const run=validatedRun(raw,plan);
  if (code!==({passed:0,failed:1,unverified:2})[run.behavior]) throw Error("Inconsistent command exit");
  return run;
}

function validatedRun(raw:unknown,plan:CommandPlan) {
  const run=report.parse(raw);
  const projected={...run,behavior:"unverified",cases:run.cases.map(({id})=>({
    id,behavior:"unverified",reason:"plan",completed:0,mismatches:[],
  }))};
  if (!isDeepStrictEqual(projected,plan)) throw Error("Command selection changed");
  for (const c of run.cases) {
    const d=c.drift;
    if (c.mismatches.includes("generatedFiles")!==Boolean(d) ||
        (d && (plan.version!==2 || !(d.missing+d.changed+d.unexpected) ||
          d.missing+d.changed>plan.generatedFiles || plan.generatedFiles-d.missing+d.unexpected>1024)))
      throw Error("Inconsistent generator drift");
    const expected=c.reason==="mismatch"?"failed":c.reason==="match"?"passed":"unverified";
    if (c.reason==="plan" || c.behavior!==expected || (c.reason==="incomplete")!==(c.completed<2) ||
        (c.reason==="mismatch")!==(c.mismatches.length>0) ||
        !isDeepStrictEqual(c.mismatches,fields.filter(f=>c.mismatches.includes(f))))
      throw Error("Invalid command observation");
  }
  const status=run.cases.some(c=>c.behavior==="unverified")?"unverified":
    run.cases.some(c=>c.behavior==="failed")?"failed":"passed";
  if (run.behavior!==status)
    throw Error("Inconsistent command verdict");
  return run;
}

const ids=z.array(item.shape.id).max(16);
const comparisonFields={
  snapshotId:digest,changedFiles:z.number().int().min(1).max(17),
  resolved:ids,regressed:ids,stillFailing:ids,unverified:ids,
  outcome:z.enum(["resolved","regressed","stillFailing","baselinePassed","incomplete"]),
  verifiedPatch:z.literal(false),
};
const pair=z.strictObject({version:z.union([z.literal(1),z.literal(2)]),original:report,candidate:report,...comparisonFields});
export const commandComparison=z.strictObject({
  ...comparisonFields,candidateCommit:commit,candidateSnapshotId:digest,
  candidateBehavior:behavior,cases,
});

export const commandSummary=z.strictObject({
  headCommit:commit,snapshotId:digest,approvalSha256:digest,
  reviewedAt:z.iso.datetime(),generatedAt:z.iso.datetime(),
  cases,behavior,generatedFiles:count.positive().optional(),verifiedPatch:z.literal(false),comparison:commandComparison.optional(),
});

export function commandAdvice(c:z.infer<typeof item>) {
  if (c.reason==="incomplete") return "Check the image, command timeout and output limits. Collect two complete observations.";
  if (c.reason==="inconsistent") return "Check nondeterministic ordering, timing and generated values across clean runs.";
  const advice={
    generatedFiles:c.drift?
      `Regenerate in a clean guest and compare the file set (${c.drift.missing} missing, ${c.drift.changed} changed, ${c.drift.unexpected} unexpected). Check the generator and its inputs before updating references.`:"",
    exitCode:"Check argument handling and exit paths.",
    stdout:"Check result values, ordering and final newlines on stdout.",
    stderr:"Check diagnostic routing and unexpected warnings on stderr.",
  };
  return c.mismatches.map(f=>advice[f]).join(" ");
}

// Same length-prefixed UTF-8 bytes as alchemi_core::fingerprint.
function pairId(version:number,original:string,candidate:string) {
  const hash=createHash("sha256");
  for (const value of [version===2?"python-generator-comparison/v2":"node-command-comparison/v1",original,candidate]) {
    const length=Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(Buffer.byteLength(value)));
    hash.update(length).update(value);
  }
  return hash.digest("hex");
}

export function summarizeComparison(raw:unknown,plan:CommandPlan,scheduled:z.infer<typeof commandSummary>) {
  const {original,candidate,version,...fields}=pair.parse(raw);
  validatedRun(original,plan);
  validatedRun(candidate,{...plan,headCommit:candidate.headCommit,snapshotId:candidate.snapshotId});
  if (version!==plan.version || original.headCommit!==scheduled.headCommit || original.snapshotId!==scheduled.snapshotId ||
      original.behavior!==scheduled.behavior || !isDeepStrictEqual(original.cases,scheduled.cases) ||
      candidate.headCommit===original.headCommit || candidate.snapshotId===original.snapshotId ||
      fields.changedFiles>original.inputs.length || fields.snapshotId!==pairId(version,original.snapshotId,candidate.snapshotId))
    throw Error("Command comparison does not match the reviewed run");

  const changes={resolved:[] as string[],regressed:[] as string[],stillFailing:[] as string[],unverified:[] as string[]};
  for (const [i,a] of original.cases.entries()) {
    const b=candidate.cases[i]!;
    if (a.behavior==="unverified" || b.behavior==="unverified") changes.unverified.push(a.id);
    else if (a.behavior==="failed") (b.behavior==="passed"?changes.resolved:changes.stillFailing).push(a.id);
    else if (b.behavior==="failed") changes.regressed.push(a.id);
  }
  const expected=changes.unverified.length?"incomplete":changes.regressed.length?"regressed":
    changes.stillFailing.length?"stillFailing":changes.resolved.length?"resolved":"baselinePassed";
  if (fields.outcome!==expected || !isDeepStrictEqual(changes,{
    resolved:fields.resolved,regressed:fields.regressed,stillFailing:fields.stillFailing,unverified:fields.unverified,
  })) throw Error("Inconsistent command changes");
  return commandComparison.parse({...fields,candidateCommit:candidate.headCommit,candidateSnapshotId:candidate.snapshotId,
    candidateBehavior:candidate.behavior,cases:candidate.cases});
}
