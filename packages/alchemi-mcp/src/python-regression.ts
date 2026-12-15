// Historical regression evidence. Only a pinned, independently reconstructed
// scope can reach the agent. Outcome labels are checked against both trials.
import {z} from "zod";
import {commitId} from "./bisect.js";
import {fingerprint} from "./fingerprint.js";
import {aggregate,checkComparisonGroup,checkTransition,selectedFile,testImage,transition} from "./selected.js";
import {path} from "./trace.js";

const digest=z.string().regex(/^[0-9a-f]{64}$/);
const pins=z.record(path,digest);
export const outcome=z.enum(["distinguished","noFailure","candidateFailed","unconfirmedFailure","inconclusive"]);
const file=z.strictObject({test:path,baseline:selectedFile,candidate:selectedFile,outcome,changes:transition});
export const regressionReceipt=z.strictObject({
  version:z.literal(1),kind:z.literal("pythonRegression"),backend:z.literal("docker"),image:testImage,
  headCommit:commitId,baseCommit:commitId,snapshotId:digest,baseSnapshotId:digest,baselineWithTestsId:digest,
  baselineSelectionId:digest,candidateSelectionId:digest,comparisonId:digest,
  framework:z.enum(["unittest","pytest"]),minTests:z.int().min(1).max(1_000_000),pytestAsyncio:z.boolean(),
  pythonRoot:path.nullable(),pythonPaths:z.array(path).min(1).max(512).nullable(),
  fixtures:pins,imageTools:pins,shellSources:pins,
  files:z.array(file).min(1).max(64),status:z.enum(["passed","failed","unverified"]),
  behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
});
type Receipt=z.infer<typeof regressionReceipt>;
type File=z.infer<typeof file>;

export const inputResult=z.strictObject({
  version:z.literal(1),headCommit:commitId,baseCommit:commitId,reportSha256:digest,
  comparisonId:digest,inputsMatch:z.literal(true),behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
});

function side(r:Receipt,baseline:boolean) {
  const tests=r.files.map(f=>baseline?f.baseline:f.candidate);
  const group={image:r.image,status:aggregate(tests),
    selectionId:baseline?r.baselineSelectionId:r.candidateSelectionId};
  checkComparisonGroup({
    version:1,headCommit:baseline?r.baseCommit:r.headCommit,backend:r.backend,...group,
    snapshotId:baseline?r.baselineWithTestsId:r.snapshotId,framework:r.framework,
    minTests:r.minTests,diagnose:true,failureLines:true,pytestAsyncio:r.pytestAsyncio||undefined,
    pythonRoot:r.pythonRoot??undefined,pythonPaths:r.pythonPaths??undefined,fixtures:r.fixtures,
    shellSources:Object.keys(r.shellSources).length?r.shellSources:undefined,
    imageTools:Object.keys(r.imageTools).length?r.imageTools:undefined,tests,
  });
  return group;
}

function classify({test,baseline:a,candidate:b}:File) {
  if (a.test!==test || b.test!==test) throw Error("Different regression targets");
  if (a.status==="unverified" || b.status==="unverified" || !a.first || !b.first ||
      a.first.suiteId!==b.first.suiteId || a.first.collected!==b.first.collected) return "inconclusive";
  if (b.status==="failed") return "candidateFailed";
  if (a.status==="passed") return "noFailure";
  const located=a.diagnostics.lines?.reduce((n,l)=>n+(l.kind==="assertion"?l.count:0),0);
  return located===a.first.failed && a.first.failed>0 ? "distinguished" : "unconfirmedFailure";
}

export function validateRegression(r:Receipt) {
  const before=side(r,true),after=side(r,false);
  if (r.headCommit===r.baseCommit || before.selectionId===after.selectionId ||
      fingerprint("python-regression/v1",r.baseCommit,r.baseSnapshotId,r.headCommit,
        before.selectionId,after.selectionId)!==r.comparisonId) throw Error("Invalid regression scope");
  let verdict:Receipt["status"]="passed";
  for (const f of r.files) {
    if (classify(f)!==f.outcome) throw Error("Contradictory regression outcome");
    if (f.outcome==="inconclusive" || f.outcome==="unconfirmedFailure") {
      if (f.changes!==null) throw Error("Unverified case transitions");
      verdict="unverified";
    } else {
      if (!f.changes) throw Error("Missing case transitions");
      checkTransition(f.baseline,f.candidate,f.changes,r.minTests);
      if (verdict==="passed" && f.outcome!=="distinguished") verdict="failed";
    }
  }
  if (r.status!==verdict) throw Error("Inconsistent regression status");
  return {before,after};
}

export function regressionAdvice(f:File) {
  const verify="Repeat both revisions with the same tests and inputs. Run the full project suite before accepting the change.";
  // The added file only exists at the candidate. A baseline location
  // therefore points into the same file at head.
  const source=f.outcome==="candidateFailed"?f.candidate:f.baseline;
  const top=source.diagnostics.lines?.slice().sort((a,b)=>b.count-a.count || a.line-b.line)[0];
  const location=top?{line:top.line,lineCases:top.count,side:"head" as const}:{};
  switch (f.outcome) {
    case "candidateFailed": return {reason:"candidate-failed" as const,verify,...location,cases:f.candidate.first!.failed,
      suggestion:"The added test still fails on the candidate. Reproduce the failure and check the implementation against the expected result."};
    case "noFailure": return {reason:"missed-regression" as const,verify,
      suggestion:"The new tests pass on both revisions. Add an input that triggers the original defect and assert the expected result."};
    case "distinguished": return {reason:"regression-detected" as const,verify,...location,cases:f.changes!.nowPassing,
      suggestion:"Review the failing baseline assertions against the requirement. The same tests pass on the candidate. Check for unrelated changes before accepting the fix."};
    case "unconfirmedFailure": return {reason:"unconfirmed-failure" as const,verify,...location,
      suggestion:"Some baseline failures lack an assertion location. Check imports, setup and test errors before crediting the new tests."};
    case "inconclusive": return {reason:"incomparable" as const,verify,
      suggestion:"Check both collections, skips, minimum counts and repeated outcomes before interpreting the new tests."};
  }
}
