// Validate the exact CLI plan and verdict on both sides of the worker boundary.
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const commit=z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const fields=["exitCode","stdout","stderr"] as const;
const behavior=z.enum(["passed","failed","unverified"]);
const item=z.strictObject({
  id:z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/),
  behavior,reason:z.enum(["plan","match","mismatch","inconsistent","incomplete"]),
  completed:z.number().int().min(0).max(2),mismatches:z.array(z.enum(fields)).max(3),
});
const cases=z.array(item).min(1).max(16);
const report=z.strictObject({
  version:z.literal(1),headCommit:commit,snapshotId:digest,image:z.string().regex(/^sha256:[a-f0-9]{64}$/),
  inputs:z.array(z.string().max(1023).regex(/^[a-zA-Z0-9_.\/-]+\.(?:js|ts|mjs|cjs)$/)).min(1).max(17),
  cases,behavior,
});
export type CommandPlan=z.infer<typeof report>;

export function commandPlan(raw:unknown) {
  const plan=report.parse(raw);
  if (plan.behavior!=="unverified" || new Set(plan.inputs).size!==plan.inputs.length ||
      new Set(plan.cases.map(c=>c.id)).size!==plan.cases.length ||
      plan.cases.some(c=>c.behavior!=="unverified" || c.reason!=="plan" || c.completed || c.mismatches.length))
    throw Error("Expected an unexecuted command plan");
  return plan;
}

export function checkedCommand(raw:unknown,code:number,plan:CommandPlan) {
  const run=report.parse(raw);
  const projected={...run,behavior:"unverified",cases:run.cases.map(({id})=>({
    id,behavior:"unverified",reason:"plan",completed:0,mismatches:[],
  }))};
  if (!isDeepStrictEqual(projected,plan)) throw Error("Command selection changed");
  for (const c of run.cases) {
    const expected=c.reason==="mismatch"?"failed":c.reason==="match"?"passed":"unverified";
    if (c.reason==="plan" || c.behavior!==expected || (c.reason==="incomplete")!==(c.completed<2) ||
        (c.reason==="mismatch")!==(c.mismatches.length>0) ||
        !isDeepStrictEqual(c.mismatches,fields.filter(f=>c.mismatches.includes(f))))
      throw Error("Invalid command observation");
  }
  const status=run.cases.some(c=>c.behavior==="unverified")?"unverified":
    run.cases.some(c=>c.behavior==="failed")?"failed":"passed";
  if (run.behavior!==status || code!==({passed:0,failed:1,unverified:2})[status])
    throw Error("Inconsistent command verdict");
  return run;
}

export const commandSummary=z.strictObject({
  headCommit:commit,snapshotId:digest,approvalSha256:digest,
  reviewedAt:z.iso.datetime(),generatedAt:z.iso.datetime(),
  cases,behavior,verifiedPatch:z.literal(false),
});

export function commandAdvice(c:z.infer<typeof item>) {
  if (c.reason==="incomplete") return "Check the image, command timeout and output limits. Collect two complete observations.";
  if (c.reason==="inconsistent") return "Check nondeterministic ordering, timing and generated values across clean runs.";
  const advice={
    exitCode:"Check argument handling and exit paths.",
    stdout:"Check result values, ordering and final newlines on stdout.",
    stderr:"Check diagnostic routing and unexpected warnings on stderr.",
  };
  return c.mismatches.map(f=>advice[f]).join(" ");
}
