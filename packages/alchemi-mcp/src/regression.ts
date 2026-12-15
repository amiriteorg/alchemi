import {commitId} from "./bisect.js";
import {z} from "zod";

// The worker and MCP reader check the same evidence. Neither accepts
// arbitrary filenames, messages, or source in the exported proof.
const digest=z.string().regex(/^[a-f0-9]{64}$/);
const positive=z.number().int().positive();
const witness=z.strictObject({requirement:positive.max(32),case:positive.max(32)});
export const regressionPin=z.discriminatedUnion("status",[
  z.strictObject({status:z.literal("proven"),receiptSha256:digest,diffId:digest,
    pytestDiscovery:z.literal(true).optional(),pytestSuite:z.literal("passed").optional()}),
  z.strictObject({status:z.literal("withheld"),receiptSha256:digest,diffId:digest,
    pytestDiscovery:z.literal(true),pytestSuite:z.enum(["failed","unverified"])}),
  z.strictObject({status:z.literal("unverified")}),
]);
const discovery=z.strictObject({
  attemptsPerSnapshot:z.literal(2),beforeCollected:positive.max(1_000_000),afterCollected:positive.max(1_000_001),
  beforeSuiteId:digest,afterSuiteId:digest,originalCollectionPreserved:z.literal(true),
  original:z.literal("passed"),mutation:z.literal("detected"),otherTestsExecuted:z.literal(false),
});
const count=z.number().int().min(0).max(1_000_001);
const counts=z.strictObject({passed:count,failed:count,skipped:count,xfailed:count,xpassed:count});
const suite=z.strictObject({
  attemptsPerSnapshot:z.literal(2),before:counts,after:counts,originalOutcomesPreserved:z.boolean(),
  addedTest:counts.keyof(),verdict:z.enum(["passed","failed","unverified"]),
});
type Verdict=z.infer<typeof suite>["verdict"];

function checkSuite(s:z.infer<typeof suite>,d:z.infer<typeof discovery>) {
  const total=(c:z.infer<typeof counts>)=>Object.values(c).reduce((a,b)=>a+b,0);
  const verdict=s.after.failed?"failed":
    s.originalOutcomesPreserved && s.after.passed===d.afterCollected?"passed":"unverified";
  if (s.verdict!==verdict || total(s.before)!==d.beforeCollected || total(s.after)!==d.afterCollected ||
      !s.after[s.addedTest] || (s.originalOutcomesPreserved && counts.keyof().options.some(key=>
        s.before[key]+Number(key===s.addedTest)!==s.after[key])))
    throw Error("Inconsistent pytest comparison");
}

export const regressionSummary=z.strictObject({
  pytestSuite:suite.optional(),
  mutationId:digest,diffId:digest,testFile:z.string().regex(/^(?:[A-Za-z0-9_][A-Za-z0-9_-]{0,31}\/){0,8}test_alchemi_[a-f0-9]{16}\.py$/),
  pytestDiscovery:discovery.omit({beforeSuiteId:true,afterSuiteId:true}).optional(),
  assertionLine:positive.max(65536),witness,attemptsPerControl:z.literal(2),
});
const proof=regressionSummary.extend({
  pytestDiscovery:discovery.optional(),
  version:z.literal(1),headCommit:commitId,selectionId:digest,snapshotId:digest,
  image:z.string().regex(/^sha256:[a-f0-9]{64}$/),reportSha256:digest,specSha256:digest,
  suiteId:digest,contractMismatches:positive.max(32),originalFiles:positive.max(64),
  originalCollectionPreserved:z.literal(true),verifiedPatch:z.boolean(),behavior:z.literal("unverified"),
  controls:z.strictObject({original:z.literal("passed"),mutant:z.literal("failed"),
    invertedOriginal:z.literal("failed"),invertedMutant:z.literal("passed")}),
});
type Challenge=Pick<z.infer<typeof proof>,"headCommit"|"selectionId"|"snapshotId"|"image"|"reportSha256"|"specSha256">&{
  baseline:{testFiles:number},trials:{id:string,status:string,witnesses:z.infer<typeof witness>[]|null}[],
};
export function checkRegression(raw:unknown,challenge:Challenge,diffId:string,tests:{test:string}[],
  requireDiscovery=false,expectedSuite?:Verdict) {
  const r=proof.parse(raw);
  const d=r.pytestDiscovery,s=r.pytestSuite;
  if (s?.verdict!==expectedSuite || (s && !d) || r.verifiedPatch!==(!s || s.verdict==="passed"))
    throw Error("Unexpected pytest gate");
  if (s && d) checkSuite(s,d);
  if (!!d!==requireDiscovery || d && (d.beforeCollected+1!==d.afterCollected || d.beforeSuiteId===d.afterSuiteId))
    throw Error("Inconsistent pytest discovery");
  const dir=r.testFile.slice(0,r.testFile.lastIndexOf("/")+1);
  if (dir && !tests.some(({test})=>test.slice(0,test.lastIndexOf("/")+1)===dir))
    throw Error("Regression directory outside the reviewed selection");
  const gap=challenge.trials.find(t=>t.status==="gap"),first=gap?.witnesses?.[0];
  const keys=["headCommit","selectionId","snapshotId","image","reportSha256","specSha256"] as const;
  if (!gap || !first || keys.some(k=>r[k]!==challenge[k]) || r.mutationId!==gap.id ||
      r.diffId!==diffId || r.originalFiles!==challenge.baseline.testFiles ||
      r.contractMismatches!==gap.witnesses?.length || r.witness.requirement!==first.requirement ||
      r.witness.case!==first.case) throw Error("Inconsistent regression proof");
  const {mutationId,testFile,assertionLine,witness,attemptsPerControl}=r;
  const summary=regressionSummary.parse({mutationId,diffId,testFile,assertionLine,witness,attemptsPerControl,
    ...(s && {pytestSuite:s}),
    ...(d && {pytestDiscovery:{attemptsPerSnapshot:d.attemptsPerSnapshot,beforeCollected:d.beforeCollected,
      afterCollected:d.afterCollected,originalCollectionPreserved:d.originalCollectionPreserved,
      original:d.original,mutation:d.mutation,otherTestsExecuted:d.otherTestsExecuted}})});
  return {proof:r,summary};
}
