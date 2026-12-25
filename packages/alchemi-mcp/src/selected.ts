import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { commitId } from "./bisect.js";
import { readExternal } from "./inbox.js";
import { consistentTrial, testInput, trial } from "./review.js";
import { path, planInput } from "./trace.js";

const hash = z.string().regex(/^[a-f0-9]{64}$/);
export const testImage = z.string().regex(/^sha256:[a-f0-9]{64}$/);
const status = z.enum(["passed", "failed", "unverified"]);
const count = z.number().int().nonnegative();
const state = z.enum(["repeated", "changed", "incomplete"]);
export const actions = {
  assertion: "Reproduce the expected behavior with a minimal input and check the contract.",
  missingFile: "Check fixture pins and required tools in the guest.",
  import: "Check the Python import root, selected helpers and guest dependencies.",
  permission: "Check file modes and writable guest paths without weakening isolation.",
  timeout: "Check guest deadlines and external service assumptions.",
  process: "Repeat the child process in isolation with the same offline tools.",
  multiple: "Inspect setup, subtests and teardown separately.",
  other: "Reproduce the failing case in isolation with the same revision and dependencies.",
};
const failureKind=z.enum(Object.keys(actions) as (keyof typeof actions)[]);
const failures = z.partialRecord(failureKind, count.positive());
const lines=z.array(z.strictObject({
  line:count.positive().max(2*1024*1024),kind:failureKind,count:count.positive(),
})).max(16);
const locations=z.strictObject({commit:commitId,lines}).optional();
export const inputActions = {
  fixture: "Review the data for secrets and verify its SHA-256 before pinning it.",
  shellSource: "Review the script. Use shellSources for packaged hooks and other text. Only eligible launchers already in the trusted Docker image can use imageTools.",
  python: "Review the Python paths and import root in the input manifest.",
  executable: "Check for a reviewed shell launcher under bin. Use imageTools only if the trusted Docker image contains an identical copy.",
  unsupported: "Check the prerequisite independently. Keep credentials and unsupported files out of the guest.",
};
const visiblePath = path.refine(p=>p.split("/").every(part=>
  !part.startsWith(".") && !["node_modules","target","dist","coverage"].includes(part)));
const missingInputs = z.array(z.strictObject({
  path:visiblePath.refine(p=>Buffer.byteLength(p)<=512),
  kind:z.enum(Object.keys(inputActions) as (keyof typeof inputActions)[]),
  count:count.positive(),
})).max(16).optional();
const diagnostics = z.strictObject({
  missingInputs, lines:lines.optional(),
  state, failures, next:z.array(z.string().max(512)).max(10),
});
const file = z.strictObject({
  test:path.refine(p=>p.endsWith(".py")), status, diagnostics,
  first:trial.nullable(), second:trial.nullable(),
});
export const selectedFile=file;
const tests=z.array(file).min(1).max(64);
const groupSchema=z.strictObject({selectionId:hash,tests});
const replayScope=z.strictObject({
  baseCommit:commitId,baseSnapshotId:hash,
  files:z.array(visiblePath.refine(p=>testInput(p,false))).max(256),
});
const hook=(p:string)=>/(?:^|\/)hooks\/(?:pre-commit|pre-push)$/.test(p);
const shellSource=(p:string)=>p.endsWith(".sh") || hook(p);
const versionFile=(p:string)=>/(?:^|\/)(?:VERSION|versions\.env)$/.test(p);
const dataFile=(p:string)=>/\.(txt|json|jsonl|csv|order|svg|yaml|yml|md|toml|conf)$/.test(p) || versionFile(p);
const probePins=z.record(visiblePath.refine(p=>Buffer.byteLength(p)<=512 && dataFile(p)),hash);
export const transition=z.strictObject({nowPassing:count,nowFailing:count,stillFailing:count}).nullable();
const imageTools=z.record(visiblePath.refine(p=>Buffer.byteLength(p)<=512 &&
  /(?:^|\/)(?:bin\/[A-Za-z0-9_-]+|[A-Za-z0-9_-]+\.sh)$/.test(p)),hash).optional();
const descriptors=[".claude-plugin/plugin.json",".claude-plugin/marketplace.json",
  ".codex-plugin/plugin.json",".agents/plugins/marketplace.json"];
function packagePath(p:string) {
  if (Buffer.byteLength(p)>512) return false;
  if (p==="skills") return true;
  if (p.endsWith(".js")) return visiblePath.safeParse(p).success &&
    p.split("/").some(part=>part==="fixtures" || part.endsWith("-fixtures"));
  return descriptors.some(d=>p===d || (p.endsWith("/"+d) && visiblePath.safeParse(p.slice(0,-d.length-1)).success));
}
const packageFiles=z.record(path.refine(packagePath),hash).optional();
export const inputManifest=z.strictObject({
  version:z.literal(1),pythonPaths:z.array(path).min(1).max(512),fixtures:probePins,
  shellSources:z.record(visiblePath.refine(shellSource),hash).optional(),imageTools,packageFiles,
});
const selected = z.strictObject({
  imageTools, packageFiles,
  generatedHelpers:z.literal(true).optional(),
  fixtureProbe:groupSchema.extend({fixtures:probePins,changes:z.array(transition).min(1).max(64)}).optional(),
  testReplay:replayScope.extend({control:groupSchema.optional(),original:groupSchema.optional(),
    caseChanges:z.array(transition).min(1).max(64).optional()}).optional(),
  version:z.literal(1), headCommit:commitId, snapshotId:hash, selectionId:hash, diagnose:z.literal(true),
  diagnoseInputs:z.literal(true).optional(),failureLines:z.literal(true).optional(),
  backend:z.enum(["docker","rootless","microvm","macos-vm","enclosing-vm"]), image:testImage,
  framework:z.enum(["unittest","pytest"]), pytestAsyncio:z.literal(true).optional(),
  minTests:count.positive().max(1_000_000), pythonRoot:path.optional(),
  pythonPaths:z.array(path).min(1).max(512).optional(), fixtures:z.record(path,hash),
  shellSources:inputManifest.shape.shellSources,
  tests, status,
});
export type Selected = z.infer<typeof selected>;
type File = z.infer<typeof file>;

function validFile(f:File, min:number, probing=false) {
  const {first:a,second:b,diagnostics:d} = f;
  if (probing && [a,b].some(t=>t && t.failed+t.skipped>4096)) return false;
  if ((a && !consistentTrial(a,false)) || (b && !consistentTrial(b,false))) return false;
  const total = Object.values(d.failures).reduce((sum,n)=>sum+n,0);
  if (!a || !b) return d.state==="incomplete" && !total && f.status==="unverified";
  // A changed category assignment can be hidden behind equal public trial counts.
  if (d.state==="changed") return !total && f.status==="unverified" &&
    (!isDeepStrictEqual(a,b) || a.failed>0 || (probing && a.skipped>0));
  if (d.state!=="repeated" || !isDeepStrictEqual(a,b) || total!==a.failed) return false;
  return f.status===(a.skipped || a.collected<min ? "unverified" : a.failed ? "failed" : "passed");
}

const inputGroups=["fixtures","shellSources","imageTools","packageFiles"] as const;
function inputPaths(r:Selected) {
  return inputGroups.flatMap(group=>Object.keys(r[group]??{}));
}

function validLines(d:Pick<File["diagnostics"],"lines"|"failures">) {
  if (d.lines) {
    const remaining={...d.failures},seen=new Set<string>();
    let previous=0;
    for (const {line,kind,count} of d.lines) {
      const key=line+"/"+kind;
      const available=remaining[kind]??0;
      if (line<previous || seen.has(key) || count>available) return false;
      remaining[kind]=available-count;
      seen.add(key);
      previous=line;
    }
  }
  return true;
}

// The compact handoff omits all diagnostic prose and missing input names.
export const deliveredTest=file.extend({
  diagnostics:diagnostics.omit({next:true,missingInputs:true}),
});
export function validDeliveredTest(t:z.infer<typeof deliveredTest>,minimum:number) {
  const d=t.diagnostics;
  return !!d.lines===(d.state==="repeated") && validLines(d) &&
    validFile({...t,diagnostics:{...d,next:[]}},minimum);
}

function consistentInputs(r:Selected) {
  const staged=new Set([...r.tests.map(f=>f.test),...inputPaths(r)]);
  return r.tests.every(({diagnostics:d})=>{
    if (!!d.lines!==(!!r.failureLines && d.state==="repeated")) return false;
    if (!validLines(d)) return false;
    if (!r.diagnoseInputs || d.state!=="repeated") return d.missingInputs===undefined;
    if (!d.missingInputs) return false;
    let remaining=d.failures.missingFile??0;
    let previous="";
    for (const {path:p,kind,count} of d.missingInputs) {
      // Older producers classified packaged hooks by mode.
      if (count>remaining || staged.has(p) || Buffer.compare(Buffer.from(previous),Buffer.from(p))>=0 ||
          (kind==="python")!==p.endsWith(".py") ||
          (kind==="shellSource" ? !shellSource(p) : p.endsWith(".sh")) ||
          (kind==="fixture" && !dataFile(p))) return false;
      previous=p;
      remaining-=count;
    }
    return true;
  });
}

export function aggregate(files:File[]) {
  return files.some(f=>f.status==="unverified") ? "unverified" :
    files.some(f=>f.status==="failed") ? "failed" : "passed";
}

export function checkTransition(base:File,file:File,delta:NonNullable<z.infer<typeof transition>>,min:number) {
  const a=base.first, b=file.first;
  if (!a || !b || base.diagnostics.state!=="repeated" || file.diagnostics.state!=="repeated" ||
      a.suiteId!==b.suiteId || a.collected!==b.collected || a.collected<min ||
      a.skipped!==b.skipped || delta.nowPassing+delta.stillFailing!==a.failed ||
      delta.nowFailing+delta.stillFailing!==b.failed ||
      a.failed+delta.nowFailing+a.skipped>a.collected ||
      (a.failureId===b.failureId)!==(delta.nowPassing===0 && delta.nowFailing===0))
    throw Error("Inconsistent case comparison counts");
}

function probeVerdict(r:Selected) {
  const probe=r.fixtureProbe!;
  const pins=Object.keys(probe.fixtures);
  if (!r.pythonPaths || r.testReplay || !pins.length || pins.length>32 ||
      pins.length+Object.keys(r.fixtures).length+Object.keys(r.shellSources??{}).length+Object.keys(r.imageTools??{}).length+Object.keys(r.packageFiles??{}).length>512 ||
      pins.some(p=>Object.hasOwn(r.fixtures,p)) || probe.selectionId===r.selectionId ||
      probe.tests.length!==r.tests.length || probe.changes.length!==r.tests.length ||
      !consistentInputs({...r,fixtures:{...r.fixtures,...probe.fixtures},tests:probe.tests}))
    throw Error("Invalid fixture comparison scope");
  for (const [i,file] of probe.tests.entries()) {
    const base=r.tests[i]!, delta=probe.changes[i];
    if (file.test!==base.test || !validFile(file,r.minTests,true))
      throw Error("Inconsistent fixture comparison file");
    if (!delta) continue;
    checkTransition(base,file,delta,r.minTests);
  }
  return probe.changes.includes(null) ? "unverified" : aggregate([...r.tests,...probe.tests]);
}

// The approved report supplies the original selection, never an agent argument.
function replayVerdict(r:Selected,approved?:Selected) {
  const proof=r.testReplay;
  if (!proof && !approved) return aggregate(r.tests);
  if (!proof || !approved || proof.baseCommit!==approved.headCommit ||
      proof.baseSnapshotId!==approved.snapshotId || r.selectionId===approved.selectionId)
    throw Error("Invalid original test scope");
  const {files,control,original,caseChanges}=proof;
  if (!files.length && !control && !original && !caseChanges) return aggregate(r.tests);
  if (!control || !!files.length!==!!original || (!files.length && !caseChanges) ||
      (caseChanges && caseChanges.length!==r.tests.length) ||
      (original && (approved.snapshotId===r.snapshotId ||
        [r.selectionId,control.selectionId].includes(original.selectionId))) ||
      control.selectionId!==approved.selectionId ||
      files.reduce((n,p)=>n+Buffer.byteLength(p),0)>65536 ||
      files.some((p,i)=> (i>0 && Buffer.compare(Buffer.from(files[i-1]!),Buffer.from(p))>=0) ||
        (r.pythonPaths && !r.pythonPaths.some(root=>p===root || p.startsWith(root+"/")))))
    throw Error("Invalid original test evidence");
  for (const g of original ? [control,original] : [control]) {
    if (g.tests.length!==r.tests.length || !consistentInputs({...r,tests:g.tests}) ||
        !g.tests.every((f,i)=>f.test===r.tests[i]!.test && validFile(f,r.minTests,!!caseChanges)))
      throw Error("Inconsistent original test group");
  }
  for (const [i,c] of control.tests.entries()) {
    const pinned=approved.tests[i];
    if (!pinned || pinned.test!==c.test || !isDeepStrictEqual(pinned.first,c.first) ||
        !isDeepStrictEqual(pinned.second,c.second) || pinned.status!==c.status ||
        pinned.diagnostics.state!==c.diagnostics.state ||
        !isDeepStrictEqual(pinned.diagnostics.failures,c.diagnostics.failures) ||
        !isDeepStrictEqual(pinned.diagnostics.lines,c.diagnostics.lines) ||
        !isDeepStrictEqual(pinned.diagnostics.missingInputs,c.diagnostics.missingInputs))
      throw Error("Original control did not reproduce");
    const delta=caseChanges?.[i];
    if (delta) checkTransition(c,(original?.tests??r.tests)[i]!,delta,r.minTests);
  }
  if (caseChanges?.includes(null) || control.tests.some((f,i)=>f.status==="unverified" ||
      [(original?.tests??r.tests)[i]!,r.tests[i]!].some(t=>t.status==="unverified" ||
        t.first?.suiteId!==f.first?.suiteId || t.first?.collected!==f.first?.collected))) return "unverified";
  return original ? aggregate([...r.tests,...original.tests]) : aggregate(r.tests);
}

export function parseSelected(data:unknown,approved?:Selected) {
  return checkedSelection(data,approved,false);
}

// Comparisons carry private case positions, even for skipped tests. Validate
// the group without turning either side into a replay approval.
export function checkComparisonGroup(data:unknown) {
  checkedSelection(data,undefined,true);
}

function checkedSelection(data:unknown,approved:Selected|undefined,comparison:boolean) {
  const r = selected.parse(data);
  planInput.parse({paths:r.tests.map(f=>f.test)});
  const scripts=Object.keys(r.shellSources??{});
  const tools=Object.keys(r.imageTools??{});
  const packages=Object.keys(r.packageFiles??{});
  if (r.packageFiles && (r.backend!=="docker" || !r.pythonPaths || r.testReplay ||
      !packages.length || packages.length>32 ||
      packages.some(p=>scripts.includes(p) || tools.includes(p) || Object.hasOwn(r.fixtures,p)) ||
      (packages.includes("skills") && !Object.keys(r.fixtures).some(p=>
        /^[A-Za-z0-9_-]+\/skills\/[^/]+\/SKILL\.md$/.test(p) && !p.startsWith("skills/") &&
        visiblePath.safeParse(p).success &&
        createHash("sha256").update(p.split("/")[0]+"/skills").digest("hex")===r.packageFiles?.skills))))
    throw Error("Invalid package inputs");
  if (approved && r.fixtureProbe) throw Error("Cannot combine fixture and original test comparisons");
  const overall=r.fixtureProbe ? probeVerdict(r) : replayVerdict(r,approved);
  if (overall!==r.status || !consistentInputs(r) || !r.tests.every(f=>validFile(f,r.minTests,comparison || !!r.fixtureProbe || !!r.testReplay?.caseChanges)) ||
      (r.generatedHelpers && (r.backend!=="docker" || !r.pythonPaths || r.tests.length!==1 || r.testReplay)) ||
      (r.pytestAsyncio && r.framework!=="pytest") ||
      (r.imageTools && (r.tests.length>4 || r.backend!=="docker" || !r.pythonPaths || !tools.length || tools.length>8 ||
        tools.some(p=>scripts.includes(p) || Object.hasOwn(r.fixtures,p)))) ||
      (r.shellSources && (!r.pythonPaths || !scripts.length || scripts.length>32)) ||
      Object.keys(r.fixtures).some(p=>!visiblePath.safeParse(p).success || !dataFile(p) ||
        ((versionFile(p) || p.endsWith(".jsonl")) && !r.pythonPaths)) ||
      Object.keys(r.fixtures).length+scripts.length+tools.length+packages.length>(r.pythonPaths ? 512 : 32) ||
      (r.pythonPaths && new Set(r.pythonPaths).size!==r.pythonPaths.length)) throw Error("Invalid test evidence");
  return r;
}

export function readSelected(root:string, report:string, digest:string, budget?:{remaining:number}) {
  return parseSelected(readExternal(root,report,digest,1024*1024,true,budget));
}

const pinCounts = z.strictObject({matched:count,changed:count,missing:count,invalid:count});
export const inputReview = z.strictObject({
  version:z.literal(1), headCommit:commitId, baseCommit:commitId, reportSha256:hash,
  fixtures:pinCounts, shellSources:pinCounts, imageTools:pinCounts, packageFiles:pinCounts.optional(),
  matches:z.boolean(), behavior:z.literal("unverified"), verifiedPatch:z.literal(false),
});

export function checkInputReview(raw:unknown,code:number,head:string,pin:string,approved:Selected) {
  const review=inputReview.parse(raw);
  if (approved.backend!=="docker" || approved.fixtureProbe || approved.testReplay ||
      review.headCommit!==head || review.baseCommit!==approved.headCommit ||
      review.reportSha256!==pin || code!==(review.matches?0:1)) throw Error("Different review scope");
  let total=0, differences=0;
  if (!!review.packageFiles!==!!approved.packageFiles) throw Error("Different package inputs");
  for (const group of inputGroups) {
    const counts=review[group];
    if (!counts) continue;
    const {matched,changed,missing,invalid}=counts;
    const expected=Object.keys(approved[group]??{}).length;
    if (matched+changed+missing+invalid!==expected) throw Error("Incomplete pin review");
    total+=expected;
    differences+=expected-matched;
  }
  if (!total || review.matches!==(differences===0) || (head===approved.headCommit && differences))
    throw Error("Inconsistent pin review");
  return review;
}

type ReplayMode=boolean|"cases";

export function replaySelected(root:string, r:Selected, head:string, snapshot:string, socket:string, originals:ReplayMode=false) {
  if (r.packageFiles) throw Error("Package inputs require an explicit operator run");
  if (r.generatedHelpers) throw Error("Generated helpers require an explicit operator run");
  const args = ["run-tests",root,"--head",head,"--snapshot-id",snapshot,"--diagnose",
    "--framework",r.framework,"--min-tests",String(r.minTests),"--sandbox-image",r.image,
    "--docker-socket",socket,...r.tests.map(f=>"--test="+f.test)];
  if (r.fixtureProbe) {
    if (originals) throw Error("Cannot combine fixture and original test comparisons");
    for (const [file,pin] of Object.entries(r.fixtureProbe.fixtures)) args.push("--probe-fixture="+file+"="+pin);
  }
  if (originals) args.push("--replay-from",r.headCommit,"--replay-snapshot-id",r.snapshotId);
  if (originals==="cases") args.push("--compare-cases");
  if (r.diagnoseInputs) args.push("--diagnose-inputs");
  if (r.failureLines) args.push("--failure-lines");
  if (r.pythonRoot) args.push("--python-root="+r.pythonRoot);
  if (r.pytestAsyncio) args.push("--pytest-asyncio");
  let stdin;
  if (r.pythonPaths) {
    args.push("--input-manifest");
    stdin=JSON.stringify({version:1,pythonPaths:r.pythonPaths,fixtures:r.fixtures,shellSources:r.shellSources,imageTools:r.imageTools});
  } else {
    for (const [file,pin] of Object.entries(r.fixtures)) args.push("--fixture="+file+"="+pin);
  }
  const perFile = r.imageTools ? 90_000 : 30_000;
  return {args,stdin,timeout:60_000+(originals?3:r.fixtureProbe?2:1)*perFile*r.tests.length,allowReport:true};
}

export function checkedReplay(data:unknown,code:number,base:Selected,head:string,snapshot:string,test?:string,originals:ReplayMode=false) {
  if (test!==undefined && originals) throw Error("Original tests require the full selection");
  const r=parseSelected(data,originals?base:undefined);
  if (base.packageFiles || r.packageFiles) throw Error("Unexpected package replay");
  if (base.generatedHelpers || r.generatedHelpers) throw Error("Unexpected generated helper replay");
  if ((originals==="cases")!==!!r.testReplay?.caseChanges) throw Error("Unexpected case comparison mode");
  const scope=({testReplay,fixtureProbe,selectionId,headCommit,snapshotId,status,tests,...rest}:Selected)=>
    ({...rest,probePins:fixtureProbe?.fixtures,tests:tests.map(f=>f.test)});
  const expected=scope(base);
  if (test!==undefined) expected.tests=expected.tests.filter(path=>path===test);
  const sameSelection=!originals && base.snapshotId===snapshot && expected.tests.length===base.tests.length &&
    (!base.diagnoseInputs || base.headCommit===head);
  if (r.headCommit!==head || r.snapshotId!==snapshot || !isDeepStrictEqual(expected,scope(r)) ||
      sameSelection!==(r.selectionId===base.selectionId) ||
      (r.fixtureProbe && sameSelection!==(r.fixtureProbe.selectionId===base.fixtureProbe?.selectionId)) ||
      code!==({passed:0,failed:1,unverified:2})[r.status]) throw Error("Inconsistent rerun");
  return r;
}

const change=z.enum(["baseline","unchanged","nowPassing","nowFailing","differentFailures","collectionChanged","unverified"]);
const totals=z.strictObject({status,observedFiles:count,collected:count,passed:count,failed:count,skipped:count});
function repeatedCounts(group?:z.infer<typeof groupSchema>) {
  if (!group) return undefined;
  const repeated=group.tests.filter(f=>f.diagnostics.state==="repeated");
  const sum=(key:"collected"|"failed"|"skipped")=>repeated.reduce((n,f)=>n+f.first![key],0);
  const collected=sum("collected"),failed=sum("failed"),skipped=sum("skipped");
  return {status:aggregate(group.tests),observedFiles:repeated.length,collected,failed,skipped,
    passed:collected-failed-skipped};
}
export const selectedSummary=z.strictObject({
  imageTools, packageFiles,
  generatedHelpers:z.literal(true).optional(),
  fixtureProbe:z.strictObject({fixtures:probePins,baselineStatus:status,expanded:totals}).optional(),
  testReplay:replayScope.extend({
    currentStatus:status,control:totals.optional(),original:totals.optional(),
  }).optional(),
  reportSha256:hash, baselineCommit:commitId, headCommit:commitId, snapshotId:hash, selectionId:hash,
  candidate:commitId.nullable(), status, scope:z.literal("selected-python"), verifiedPatch:z.literal(false),
  reportFiles:count, partial:z.boolean(), observedFiles:count, collected:count, passed:count, failed:count, skipped:count,
  files:z.array(z.strictObject({
    test:path,status,state,change,failures,missingInputs,locations,caseChange:transition.optional(),next:z.array(z.string()),
    observation:trial.nullable(),
    fixtureProbe:z.strictObject({status,change:transition,observation:trial.nullable(),failures,locations,missingInputs}).optional(),
    original:z.strictObject({control:trial.nullable(),observation:trial.nullable(),status,failures,change,
      locations,controlLocations:locations}).optional(),
  })),
});

function compare(f:File, old?:File):z.infer<typeof change> {
  if (!old) return "baseline";
  if (old.diagnostics.state!=="repeated" || f.diagnostics.state!=="repeated") return "unverified";
  if (old.first!.suiteId!==f.first!.suiteId || old.first!.collected!==f.first!.collected) return "collectionChanged";
  if (old.status==="unverified" || f.status==="unverified") return "unverified";
  if (f.status!==old.status) return f.status==="passed" ? "nowPassing" : "nowFailing";
  if (old.first!.failureId!==f.first!.failureId ||
      !isDeepStrictEqual(old.diagnostics.missingInputs,f.diagnostics.missingInputs) ||
      !isDeepStrictEqual(old.diagnostics.failures,f.diagnostics.failures)) return "differentFailures";
  return "unchanged";
}

export function summarizeSelected(r:Selected, digest:string, candidate:string|null, base?:Selected) {
  let observedFiles=0, collected=0, failed=0, skipped=0;
  const files=r.tests.map((f,i)=>{
    const {test,status,diagnostics:{state,failures,missingInputs}}=f;
    const observation=state==="repeated" ? f.first : null;
    let change=compare(f,base?.tests.find(old=>old.test===test));
    const next:string[]=[];
    if (change==="collectionChanged") next.push("Review changed test identities before comparing outcomes.");
    if (!observation) {
      next.push("Recheck collection and guest availability in fresh isolated runs.");
      if (r.imageTools) next.push("Check every imageTools digest against the committed launcher and the root-owned executable under /opt/alchemi/tools in the pinned image.");
    } else {
      observedFiles++;
      collected+=observation.collected;
      failed+=observation.failed;
      skipped+=observation.skipped;
      if (observation.collected<r.minTests) next.push("Check test discovery and the collection minimum.");
      if (observation.skipped) next.push("Review skip conditions and guest prerequisites.");
      for (const kind of Object.keys(failures) as (keyof typeof actions)[]) next.push(actions[kind]);
      for (const kind of new Set(missingInputs?.map(m=>m.kind))) next.push(inputActions[kind]);
    }
    const caseChange=r.testReplay?.caseChanges?.[i];
    const current={...(f.diagnostics.lines && {locations:{commit:r.headCommit,lines:f.diagnostics.lines}}),
      ...(caseChange!==undefined && {caseChange})};
    if (caseChange===null) next.unshift("Check collection, skipped identities and repeatability before comparing cases.");
    if (caseChange?.nowFailing) next.unshift("Investigate newly failing cases against the original assertions, even if other tests recovered.");
    if (caseChange?.nowPassing) next.push("Confirm the recovered cases against the intended behavior. Review remaining failures separately.");
    if (r.fixtureProbe) {
      const probe=r.fixtureProbe.tests[i]!, delta=r.fixtureProbe.changes[i]!;
      const extra=probe.diagnostics;
      const fixtureProbe={status:probe.status,change:delta,failures:extra.failures,missingInputs:extra.missingInputs,
        observation:extra.state==="repeated" ? probe.first : null,
        ...(extra.lines && {locations:{commit:r.headCommit,lines:extra.lines}})};
      if (!delta) next.unshift("Check discovery, skipped identities and repeated results before comparing fixtures.");
      else {
        if (delta.nowPassing) next.unshift("Review the extra data pins individually and confirm they belong in the required inputs.");
        if (delta.nowFailing) next.unshift("Investigate new failures with the extra data before adopting any fixture.");
      }
      return {test,status,state,change,failures,next,observation,missingInputs,fixtureProbe,...current};
    }
    const control=r.testReplay?.control?.tests[i], replay=r.testReplay?.original?.tests[i];
    if (control && replay && r.testReplay) {
      // Both runs use the approved test file, even when the code comes from the candidate.
      const commit=r.testReplay.baseCommit;
      const original={
        ...(control.diagnostics.lines && {controlLocations:{commit,lines:control.diagnostics.lines}}),
        ...(replay.diagnostics.lines && {locations:{commit,lines:replay.diagnostics.lines}}),
        control:control.diagnostics.state==="repeated"?control.first:null,
        observation:replay.diagnostics.state==="repeated"?replay.first:null,
        status:replay.status,failures:replay.diagnostics.failures,change:compare(replay,control),
      };
      if (original.change==="collectionChanged" || original.change==="unverified" ||
          change==="collectionChanged" || change==="unverified") {
        change="unverified";
        next.unshift("Check original test identities, skips and repeatability before comparing the change.");
      } else if (replay.status==="failed") {
        change=original.change;
        next.unshift("Original tests failed twice on the proposed code. Check whether the expected behavior changed before proposing a fix.");
      }
      return {test,status,state,change,failures,next,observation,missingInputs,original,...current};
    }
    return {test,status,state,change,failures,next,observation,...current,...(missingInputs && {missingInputs})};
  });
  const scope=r.testReplay && replayScope.parse({
    baseCommit:r.testReplay.baseCommit,baseSnapshotId:r.testReplay.baseSnapshotId,files:r.testReplay.files,
  });
  return selectedSummary.parse({
    ...(r.imageTools && {imageTools:r.imageTools}),
    ...(r.packageFiles && {packageFiles:r.packageFiles}),
    ...(r.generatedHelpers && {generatedHelpers:true}),
    ...(r.fixtureProbe && {fixtureProbe:{fixtures:r.fixtureProbe.fixtures,baselineStatus:aggregate(r.tests),
      expanded:repeatedCounts(r.fixtureProbe)}}),
    ...(scope && {testReplay:{...scope,currentStatus:aggregate(r.tests),
      control:repeatedCounts(r.testReplay?.control),original:repeatedCounts(r.testReplay?.original)}}),
    reportSha256:digest,baselineCommit:base?.headCommit??r.headCommit,headCommit:r.headCommit,
    snapshotId:r.snapshotId,selectionId:r.selectionId,candidate:(r.generatedHelpers || r.packageFiles) ? null : candidate,status:r.status,
    reportFiles:base?.tests.length??files.length,partial:!!base && base.tests.length!==files.length,
    scope:"selected-python",verifiedPatch:false,observedFiles,collected,passed:collected-failed-skipped,
    failed,skipped,files,
  });
}
