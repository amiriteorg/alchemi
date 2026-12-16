import {createHash} from "node:crypto";
import {pytestRange,pythonComparisons,type PythonComparisons} from "./python-comparisons.js";
import {commitId} from "./bisect.js";
import {isolationAdvice} from "./isolation.js";
import type {Integration} from "./integration.js";
import {evidenceSummary,evidenceTotals,type TestEvidence} from "./evidence.js";
import {z} from "zod";
import {commandAdvice,commandComparison} from "./command.js";
import {challengeSummary,witnesses} from "./handoff.js";
import {inboxReport} from "./inbox.js";
import {feedbackSummary,siteKey,type Feedback} from "./feedback.js";
import type {scheduledSelection} from "./scheduled.js";
import {actions as failureActions, inputActions} from "./selected.js";
import {path} from "./trace.js";

type Inbox=z.infer<typeof inboxReport>;
type Selection=z.infer<typeof scheduledSelection>;
const count=z.number().int().nonnegative();
const status=z.enum(["passed","failed","unverified"]);
const action=z.strictObject({
  source:z.enum(["workspace","evidence","working","autopilot","contract","render","selected","original","fixtureProbe","rust","rust-check","command","challenge","operator","integration","python-comparison"]),
  priority:z.enum(["blocker","investigate","review"]),
  reviewState:z.enum(["confirmed","lowered","dismissed"]).optional(),
  reason:z.string(),suggestion:z.string(),verify:z.string(),
  file:z.string().optional(),line:count.positive().optional(),side:z.enum(["base","head"]).optional(),
  cases:count.positive().optional(),lineCases:count.positive().optional(),
  inputMatches:z.array(z.strictObject({path,kind:z.string(),count:count.positive(),suggestion:z.string()})).max(3).optional(),
  omittedInputs:count.optional(),
  column:count.positive().optional(),mutationId:z.string().regex(/^[a-f0-9]{64}$/).optional(),witnesses:witnesses.optional(),
  regression:challengeSummary.shape.regression,
  journey:count.positive().optional(),caseId:z.string().optional(),
  pytestRange:pytestRange.optional(),previousLine:count.positive().optional(),
  comparisonIds:z.array(z.string().regex(/^[0-9a-f]{64}$/)).min(1).max(16).optional(),
  candidateCommit:commandComparison.shape.candidateCommit.optional(),
});
type Action=z.infer<typeof action>;
const cursorToken=z.string().regex(/^[1-9][0-9]{0,5}:[0-9a-f]{64}$/);
export const nextInput=z.strictObject({focus:z.enum(["all","reviewed"]).optional(),cursor:cursorToken.optional()});
export const nextReport=inboxReport.pick({
  repository:true,reviewedCommit:true,previousCommit:true,pull:true,generatedAt:true,
  warnings:true,behavior:true,verifiedPatch:true,
}).extend({
  focus:nextInput.shape.focus.unwrap(),
  feedback:feedbackSummary.optional(),
  snapshotId:inboxReport.shape.working.shape.snapshotId,
  changedFiles:count,reviewedFindings:count,workingFindings:count,
  commandComparison:commandComparison.pick({candidateCommit:true,outcome:true}).optional(),
  command:status.optional(),rust:status.optional(),rustApprovedHead:commitId.optional(),contract:status.optional(),render:status.optional(),selected:status.optional(),
  challenge:challengeSummary.shape.status.optional(),
  rustCheck:inboxReport.shape.rustCheck.unwrap().pick({status:true,reportSha256:true}).optional(),
  operatorTests:evidenceTotals.optional(),integration:evidenceTotals.optional(),
  originalCommit:inboxReport.shape.reviewedCommit.optional(),
  actions:z.array(action).max(5),omittedActions:count,nextCursor:cursorToken.optional(),
});

// Within a tier, prioritize the largest number of affected cases.
// Stable ties preserve input order, including the scanner's rule diversity.
enum Rank {
  Refresh, Blocker, Regression, Evidence, Failure, Recovery, Coverage,
  Change, SecurityReview, Confirmed, Review, TestHint, Tooling, Lowered, Dismissed,
}

function staticRank(t:Inbox["working"]["tasks"][number],state?:Action["reviewState"]) {
  if (t.priority==="blocker") return Rank.Blocker;
  if (t.scope==="new") return Rank.Change;
  if (t.rule.startsWith("alchemi.security.")) return Rank.SecurityReview;
  switch (state) {
    case "confirmed": return Rank.Confirmed;
    case "lowered": return Rank.Lowered;
    case "dismissed": return Rank.Dismissed;
  }
  if (t.file?.startsWith(".agents/")) return Rank.Tooling;
  return t.rule==="testing.no-import" ? Rank.TestHint : Rank.Review;
}

const repeat="Recheck the same selection twice in fresh guests and compare the collected tests and failures.";
function testActions(selection:Selection, add:(rank:Rank,a:Action)=>void) {
  const {results,changedTests}=selection;
  if (selection.behavior==="unverified") add(Rank.Coverage,{
    source:"selected",priority:"investigate",reason:"coverage",
    suggestion:"Check the collection minimum, skipped tests, changed helpers and incomplete trials in alchemi_inbox.",
    verify:repeat,
  });
  for (const f of results.files) {
    const file=f.test;
    const task=(rank:Rank,source:Action["source"],reason:string,suggestion:string,cases?:number)=>
      add(rank,{source,reason,file,priority:"investigate",suggestion,verify:repeat,cases});
    const cases=f.caseChange;
    if (cases?.nowFailing)
      task(Rank.Regression,"original","nowFailing","Reproduce newly failing cases with the approved assertions. Check the implementation even if other tests recovered.",cases.nowFailing);
    if (cases?.stillFailing)
      task(Rank.Failure,"original","stillFailing","Reproduce persistent failures on both revisions. Check the original requirements and prerequisites.",cases.stillFailing);
    if (cases?.nowPassing)
      task(Rank.Recovery,"original","nowPassing","Confirm the recovered cases against the contract. Check remaining failures and skips independently.",cases.nowPassing);
    if (cases===null)
      task(Rank.Evidence,"original","incomparable","Review test collection, skip identities and repeated observations before comparing revisions.");
    if (f.original?.observation?.failed && !cases) {
      const top=f.original.locations?.lines.toSorted((a,b)=>b.count-a.count)[0];
      add(Rank.Regression,{source:"original",priority:"investigate",reason:"originalFailures",file,
        cases:f.original.observation.failed,...(top && {line:top.line,lineCases:top.count}),
        suggestion:"Check the original assertions against the proposed implementation before accepting changed tests.",
        verify:"Repeat the complete selection with original test replay and unchanged expectations."});
    }
    if (changedTests.includes(file) || f.change==="collectionChanged")
      task(Rank.Evidence,"selected","changedTests","Compare the test with its approved version and restore any lost coverage.");
    if (!f.observation) {
      task(Rank.Evidence,"selected",f.state,"Check discovery and guest availability. Reproduce unstable results independently.");
      continue;
    }
    const delta=f.fixtureProbe?.change;
    if (delta?.nowFailing)
      task(Rank.Regression,"fixtureProbe","nowFailing","Isolate the additional data that introduced failures before adopting any pin.",delta.nowFailing);
    if (delta?.nowPassing)
      task(Rank.Recovery,"fixtureProbe","nowPassing","Check each additional pin independently. Keep the original result until the inputs are reviewed.",delta.nowPassing);
    if (delta===null)
      task(Rank.Evidence,"fixtureProbe","incomparable","Review collection, skips and repeatability before interpreting the extra data.");
    if (f.observation.skipped)
      task(Rank.Coverage,"selected","skipped","Review the skip conditions and supply the required environment.",f.observation.skipped);

    // Input matches and traceback lines are independent histograms. Do not
    // attribute a matching path to any particular line or count it twice.
    for (const kind of Object.keys(f.failures) as (keyof typeof failureActions)[]) {
      const matches=kind==="missingFile" ? f.missingInputs?.toSorted((a,b)=>b.count-a.count) : undefined;
      const top=f.locations?.lines.filter(x=>x.kind===kind).sort((a,b)=>b.count-a.count)[0];
      add(Rank.Failure,{source:"selected",priority:"investigate",reason:kind,file,cases:f.failures[kind],
        ...(top && {line:top.line,lineCases:top.count}),
        ...(matches && {
          inputMatches:matches.slice(0,3).map(m=>({...m,suggestion:inputActions[m.kind]})),
          omittedInputs:Math.max(0,matches.length-3),
        }),
        suggestion:failureActions[kind],
        verify:matches?.length
          ? "Confirm each prerequisite independently. Path matches and line counts can overlap. Change one reviewed input at a time."
          : repeat});
    }
  }
}

function operatorTotals({status,observedFiles,collected,passed,failed,skipped,reportFiles}:TestEvidence) {
  return {status,observedFiles,collected,passed,failed,skipped,reportFiles};
}

function evidenceActions(evidence:TestEvidence,selection:Selection|undefined,add:(rank:Rank,a:Action)=>void,
  source:"operator"|"integration",collectionChanges:string[]=[]) {
  const verify="Ask the operator to repeat this selection twice with the reviewed inputs and image. Keep the scheduled controls independent.";
  for (const report of evidence.reports) for (const f of report.files) {
    const file=f.test;
    const task=(rank:Rank,reason:string,suggestion:string,cases?:number,at?:{line:number,count:number})=>
      add(rank,{source,priority:"investigate",reason,file,suggestion,verify,cases,
        ...(at && {line:at.line,lineCases:at.count})});
    const a=f.observation;
    if (!a) {
      task(Rank.Evidence,f.state,"Check collection and repeatability before using these observations.");
      continue;
    }
    // Compare current observations only. An original assertion replay or an
    // overall scheduling decision can legitimately have a different verdict.
    const scheduled=selection?.results.files.find(s=>s.test===file);
    const b=scheduled?.observation;
    if (collectionChanges.includes(file)) {
      task(Rank.Evidence,"different-collection","The expected test set changed. Check test discovery and restore any missing cases before approving a new plan.");
    } else if (b && (a.suiteId!==b.suiteId || a.collected!==b.collected)) {
      task(Rank.Evidence,"different-collection","Compare the collected tests in both environments before interpreting differences.");
    } else if (b && (a.failureId!==b.failureId || a.failed!==b.failed || a.skipped!==b.skipped)) {
      const changed=f.differentSettings;
      const comparison=source==="integration"?"The selection and integration runs disagree. ":"The scheduled and operator runs disagree. ";
      task(Rank.Evidence,"different-results",changed?.length
        ? comparison+"Review changes to "+changed.join(", ")+". Isolate each difference before changing assertions."
        : comparison+"Check repeatability and guest prerequisites before changing assertions.");
    }
    if (a.collected<report.minTests)
      task(Rank.Coverage,"coverage","Check discovery and the minimum expected test count.");
    if (a.skipped) task(Rank.Coverage,"skipped","Review skip conditions and guest prerequisites.",a.skipped);
    for (const kind of Object.keys(f.failures) as (keyof typeof failureActions)[]) {
      const top=f.locations?.lines.filter(x=>x.kind===kind).sort((a,b)=>b.count-a.count)[0];
      task(Rank.Failure,kind,failureActions[kind],f.failures[kind],top);
    }
  }
}

// A full file, a line range and the same lines in a different collection
// are independent scopes. Link controls only within an exact scope.
function comparisonActions(controls:PythonComparisons, add:(rank:Rank,a:Action)=>void, standalone=false) {
  type File=PythonComparisons["reports"][number]["files"][number];
  type Entry={id:string,advice:File["advice"]};
  const grouped=new Map<string,{file:string,scope?:z.infer<typeof pytestRange>,entries:Entry[]}>();
  for (const report of controls.reports) {
    const scope="pytestRange" in report?report.pytestRange:undefined;
    for (const {test,advice} of report.files) {
      const key=JSON.stringify([test,scope]);
      const group=grouped.get(key)??{file:test,scope,entries:[]};
      group.entries.push({id:report.comparisonId,advice});
      grouped.set(key,group);
    }
  }
  const ranks={
    "candidate-failed":Rank.Failure,"missed-regression":Rank.Coverage,
    "regression-detected":Rank.Recovery,"unconfirmed-failure":Rank.Evidence,
    "slow-tests":Rank.Evidence,"helper-recovery":Rank.Evidence,"memory-recovery":Rank.Evidence,"memory-pressure":Rank.Evidence,incomparable:Rank.Evidence,
    "new-failures":Rank.Failure,"failure-location-changed":Rank.Failure,"persistent-failures":Rank.Failure,"changed-outcome":Rank.Recovery,
    "lost-coverage":Rank.Coverage,skipped:Rank.Coverage,"new-coverage":Rank.Coverage,
  };
  for (const {file,scope,entries} of grouped.values()) {
    const rank=(entry:Entry)=>entry.advice?ranks[entry.advice.reason]:Infinity;
    entries.sort((a,b)=>rank(a)-rank(b) || (b.advice?.cases??0)-(a.advice?.cases??0));
    const seen=new Set<string>();
    for (const {id,advice} of entries) {
      if (!advice) continue;
      const key=JSON.stringify([advice.reason,advice.previousLine,advice.line]);
      if (seen.has(key)) continue;
      seen.add(key);
      const comparisonIds=[id,...entries.filter(e=>e.id!==id).map(e=>e.id)];
      const extra=entries.length>1?" Review all "+entries.length+" comparisons for this scope in alchemi_python_comparisons.":"";
      add(ranks[advice.reason],{source:"python-comparison",priority:"investigate",file,comparisonIds,
        ...(scope && {pytestRange:scope}),...advice,suggestion:advice.suggestion+extra});
      // Preserve the single full-file recommendation in the mixed inbox.
      if (!standalone && !scope) break;
    }
  }
}

type Queue={rank:Rank,action:Action}[];
function page(queue:Queue,cursor:string|undefined,binding?:unknown[]) {
  queue.sort((a,b)=>a.rank-b.rank || (b.action.cases??0)-(a.action.cases??0));
  const start=cursor?Number(cursor.split(":")[0]):0;
  const end=start+5;
  let nextCursor:string|undefined;
  if (binding) {
    const digest=createHash("sha256").update(JSON.stringify([...binding,queue])).digest("hex");
    const token=(offset:number)=>offset+":"+createHash("sha256").update(digest+":"+offset).digest("hex");
    if (cursor && (start%5 || start>=queue.length || cursor!==token(start))) throw Error("Expired cursor");
    if (end<queue.length) nextCursor=token(end);
  } else if (cursor) throw Error("Unavailable queue");
  return {actions:queue.slice(start,end).map(x=>x.action),
    omittedActions:Math.max(0,queue.length-end),...(nextCursor && {nextCursor})};
}

export const actionsInput=nextInput.pick({cursor:true});
export const testActionsReport=evidenceSummary.omit({reports:true}).extend({
  actions:z.array(action.pick({source:true,priority:true,file:true,reason:true,suggestion:true,verify:true,
    line:true,lineCases:true,cases:true}).required({file:true}).extend({
      source:z.literal("operator"),priority:z.literal("investigate"),
      reportSha256:evidenceSummary.shape.reports.element.shape.reportSha256,
    })).max(5),
  omittedActions:count,nextCursor:cursorToken.optional(),
});

export function operatorActions(evidence:TestEvidence,cursor?:string) {
  const {reports,...summary}=evidence;
  const queue:Queue=[];
  evidenceActions(evidence,undefined,(rank,action)=>queue.push({rank,action}),"operator");
  // Every file has one owner after the disjoint selection check. Bind
  // passing reports too, even though they have no actions on any page.
  const pins=new Map(reports.flatMap(r=>r.files.map(f=>[f.test,r.reportSha256] as const)));
  const binding=["test-actions/v1",summary,reports.map(r=>r.reportSha256)];
  const result=page(queue,cursor,binding);
  return testActionsReport.parse({...summary,...result,
    actions:result.actions.map(a=>({...a,reportSha256:pins.get(a.file!)}))});
}

export const pythonActionsReport=pythonComparisons.omit({reports:true}).extend({
  actions:z.array(action.pick({source:true,priority:true,file:true,reason:true,suggestion:true,verify:true,
    comparisonIds:true,pytestRange:true,previousLine:true,line:true,lineCases:true,side:true,cases:true})
    .required({file:true,comparisonIds:true}).extend({source:z.literal("python-comparison"),priority:z.literal("investigate")})).max(5),
  omittedActions:count,nextCursor:cursorToken.optional(),
});

export function pythonActions(controls:PythonComparisons,cursor?:string) {
  const {headCommit,snapshotId,verifiedPatch,reports}=controls;
  const queue:Queue=[];
  comparisonActions(controls,(rank,action)=>queue.push({rank,action}),true);
  const binding=["python-actions/v1",headCommit,snapshotId,reports.map(r=>r.reportSha256)];
  return pythonActionsReport.parse({headCommit,snapshotId,verifiedPatch,...page(queue,cursor,binding)});
}

// Only consume the validated inbox. No additional repository access or test execution.
export function prioritize(r:Inbox, selection:Selection|undefined, focus:z.infer<typeof nextInput>["focus"]="all",
  challenge?:z.infer<typeof challengeSummary>,operator?:TestEvidence,integration?:Integration,feedback?:Feedback,controls?:PythonComparisons,
  cursor?:string) {
  const {repository,reviewedCommit,previousCommit,pull,generatedAt,warnings,behavior,verifiedPatch,
    working,autopilot,scheduled,rendered}=r;
  const queue:Queue=[];
  const add=(rank:Rank,action:Action)=>queue.push({rank,action});
  const stale=warnings.includes("stale") || warnings.includes("clock-skew");
  const workspace=r.workspaceReview;
  const drift=!stale && workspace && !workspace.matches;
  if (drift) {
    const total=(group:typeof workspace.config)=>group.added+group.missing+group.changed;
    const dependencies=total(workspace.dependencies);
    const describe=(n:number,s:string)=>n?`${n} ${s}${n===1?"":"s"}`:"";
    const groups=[describe(dependencies,"dependency file"),describe(total(workspace.config),"TypeScript config"),
      describe(total(workspace.extras),"extra input")].filter(Boolean).join(", ");
    const counts=`Workspace differences affect ${groups}.`;
    add(Rank.Refresh,{source:"workspace",priority:"investigate",reason:"workspace-inputs-changed",
      suggestion:counts+(dependencies
        ? " Review manifests and lockfiles, then rebuild the offline image for the approved dependencies."
        : " Review changed inputs with the operator before replacing any pins. Dependency files match."),
      verify:"Have the operator inspect workspace-review --show-paths privately. Repeat the nightly checks after approval."});
  }
  const inputs=!stale && r.selectionDrift;
  if (inputs) add(Rank.Refresh,{source:"selected",priority:"investigate",reason:"selection-inputs",
    suggestion:`${inputs.changed} of ${inputs.total} approved Python inputs differ. Review the changed files privately before replacing pins.`,
    verify:integration?.isolation?.trials.some(t=>t.sourceCommit)
      ? "Check alchemi_test_inputs. Have the operator confirm which input was compared and review its diff before approving a replacement."
      : "Check alchemi_test_inputs. For a single changed fixture or shell helper, ask the operator to compare both versions with test-input-impact before approving a replacement."});
  const issue=!stale && r.imageIssue;
  if (issue) add(Rank.Refresh,{
    source:"evidence",priority:"investigate",reason:"image-"+issue.status,
    suggestion:issue.status==="unlisted"
      ? `Ask the operator to restore the approved Docker images for ${issue.roles.join(", ")}. Keep the existing pins.`
      : "Ask the operator to check local Docker access on the worker. The image inventory was unavailable.",
    verify:"Have the operator run --check-images and confirm a fresh result for this commit in alchemi_inbox.",
  });
  const imageWarnings=new Set(issue?issue.roles.map(role=>({
    contract:"tests-unavailable",selection:"selected-unavailable",integration:"integration-unavailable",
    rust:"rust-unavailable",comparison:"rust-unavailable",isolation:"isolation-unavailable",
  })[role]):[]);
  // Leave tests-unavailable visible even when the workspace action already covers the rerun.
  if (warnings.some(w=>!imageWarnings.has(w) && w!=="working-changes" && w!=="workspace-inputs-changed" &&
      !(inputs && w==="selected-unavailable") && !(drift && w==="tests-unavailable"))) add(Rank.Refresh,{
    source:"evidence",priority:"investigate",reason:"refresh",
    suggestion:!stale && warnings.includes("integration-unavailable")
      ? "Confirm the integration plan covers this commit, check its digest and repeat the job after a fresh scan."
      : !stale && warnings.includes("python-comparisons-unavailable")
      ? "Confirm the comparison digests, test files and exact inbox commit before using the reports."
      : !stale && warnings.includes("rust-check-unavailable")
      ? "Ask the operator to attach the original Cargo check result and digest for this commit."
      : !stale && warnings.includes("operator-tests-unavailable")
      ? "Check the --test-evidence or --test-bundle digests and confirm all test files belong to the reviewed commit."
      : !stale && warnings.includes("command-approval-required")
      ? "Review a new command plan for the scanned revision before scheduling examples."
      : !stale && warnings.includes("rust-approval-required")
      ? "The Rust approval covers another commit. Review a new plan for the scanned revision before scheduling tests."
      : !stale && warnings.includes("rust-unavailable")
      ? "Confirm the Rust report and digest match this scan. Refresh the scheduled result and check the local commit."
      : !stale && warnings.includes("workspace-review-unavailable")
      ? "Confirm the operator workspace plan, digest and matching reviewed commit."
      : r.workspaceDrift?.nextStep ?? "Check the clock, refresh the affected reports and confirm the reviewed revision.",
    verify:"Read alchemi_inbox again and resolve the evidence warnings before relying on its results.",
  });
  if (!stale) {
    for (const source of ["working","autopilot"] as const) {
      if (source==="working" && focus==="reviewed") continue;
      const tasks=source==="autopilot" && feedback?.additional
        ? [...r.autopilot.tasks,...feedback.additional] : r[source].tasks;
      for (const t of tasks) {
        const {suggestion,verify,side,rule,priority}=t;
        const reviewState=source==="autopilot" && t.scope==="inventory" && priority==="review" && side==="head"
          ? feedback?.ranks.get(siteKey(t)):undefined;
        add(staticRank(t,reviewState),{
          source,priority,reason:rule,side,suggestion,verify,
          ...(reviewState && {reviewState}),
          ...(t.file && {file:t.file,line:t.line??undefined}),
        });
      }
    }
    const comparison=r.command?.comparison;
    if (comparison?.outcome==="resolved") {
      add(Rank.Recovery,{source:"command",priority:"review",reason:"resolved",cases:comparison.resolved.length,
        candidateCommit:comparison.candidateCommit,
        suggestion:"The candidate passed every example after the original failure reproduced. Review the changed code and coverage.",
        verify:"Check the candidate commit against the intended behavior. Run broader project tests before merging."});
    }
    for (const [index,observation] of (comparison?.cases??r.command?.cases??[]).entries()) {
      // A passing candidate cannot fill a gap in the original evidence.
      const prior=r.command?.cases[index];
      const c=observation.behavior==="passed" && prior?.behavior==="unverified"?prior:observation;
      if (c.behavior==="passed") continue;
      add(c.behavior==="failed"?Rank.Regression:Rank.Evidence,{
        source:"command",priority:"investigate",caseId:c.id,suggestion:commandAdvice(c),
        ...(comparison && c===observation && {candidateCommit:comparison.candidateCommit}),
        reason:comparison?.regressed.includes(c.id)?"regressed":comparison?.stillFailing.includes(c.id)?"stillFailing":c.reason,
        verify:"Keep the private examples fixed. Review the candidate plan and repeat each case in two fresh guests.",
      });
    }
    if (r.rustCheck && r.rustCheck.status!=="checked") {
      const c=r.rustCheck, first=c.diagnostics[0],registry=c.unreadableRegistrySource;
      const dep=c.largeCompilerCandidate??registry;
      add(Rank.Evidence,{source:"rust-check",priority:"investigate",
        reason:first?"compilerDiagnostics":registry?"registryUnavailable":c.oomLimitMiB?"compilerMemory":
          c.lowSpaceLimitMiB?"compilerStorage":"compilerUnverified",
        ...(first && {file:first.file,line:first.line,side:"head",cases:c.diagnostics.length}),
        ...(registry && {file:"Cargo.lock",line:registry.line,side:"head"}),
        suggestion:(dep?dep.name+" "+dep.version+". ":first?.code?first.code+". ":"")+c.nextStep,
        verify:"Review alchemi_rust_check. Repeat the check in isolation and run rust-test separately to verify behavior."});
    }
    if (r.rust && r.rust.behavior!=="passed") {
      const rust=r.rust;
      if ("comparison" in rust) {
        const {original,alternative,comparison:c}=rust;
        if (c.status==="matched") {
          for (const [reason,positions,suggestion] of [
            ["newlySkipped",c.newlySkipped,"Check the prerequisites in the alternative image and investigate why these guards now return early."],
            ["stillSkipped",c.stillSkipped,"Both images skipped these guards. Supply the required prerequisite or fail explicitly."],
            ["newlyReached",c.newlyReached,"Check which prerequisite let the alternative run past these guards. Verify the later assertions."],
          ] as const) {
            if (positions.length) add(Rank.Regression,{source:"rust",priority:"investigate",reason,
              file:original.probe!.file,line:positions[0]!,side:"head",cases:positions.length,suggestion,
              verify:"Repeat both approved suites and confirm that the required tests run past every guard."});
          }
        } else {
          for (const side of [original,alternative]) {
            const image=side===original?"original":"alternative";
            if (side.behavior==="failed") add(Rank.Regression,{
              source:"rust",priority:"investigate",reason:"testFailure",cases:side.observed?.failed,
              suggestion:"Reproduce the failure in the "+image+" image. Check required prerequisites before editing assertions.",
              verify:"Keep both images and the commit pinned. Repeat each suite in isolation."});
            const line=side.probe?.returnedEarly[0];
            if (line && side.probe) add(Rank.Regression,{source:"rust",priority:"investigate",
              reason:side.reason,file:side.probe.file,line,side:"head",cases:side.probe.returnedEarly.length,
              suggestion:(side===original?"Original image. ":"Alternative image. ")+side.nextStep,
              verify:"Confirm the guard observations independently in this image."});
          }
          if (rust.behavior!=="failed") add(Rank.Evidence,{source:"rust",priority:"investigate",reason:c.status,
            suggestion:rust.nextStep,verify:"Obtain complete observations from the same tests in both images."});
        }
      } else {
        const {reason,nextStep,observed,probe}=rust;
        const line=probe?.returnedEarly[0];
        const expanded=rust.ignoredReplay?.attempts[0];
        add(rust.behavior==="failed" || line?Rank.Regression:Rank.Evidence,{
          source:"rust",priority:"investigate",reason,suggestion:nextStep,
          ...(line && probe?{file:probe.file,line,side:"head",cases:probe.returnedEarly.length}:
            reason==="ignoredReplayFailure" && expanded?.stage==="complete"?{cases:expanded.failed}:
            reason==="testFailure"?{cases:observed?.failed}:{}),
          verify:rust.buildOom || rust.buildLowSpace
            ? "Confirm both builds finish and the approved tests run twice in fresh guests. Review any change to the pinned plan."
            : expanded?"Repeat the default and expanded suites twice each. Keep ignored tests visible in the default result."
            : "Repeat the approved Rust snapshot in fresh guests and check the verdict and any early returns.",
        });
      }
    }
    if (scheduled?.behavior==="failed") {
      add(Rank.Regression,{source:"contract",priority:"investigate",reason:"failedChecks",cases:scheduled.failed,
        suggestion:scheduled.nextSteps.join(" "),
        verify:"Repeat the pinned contract twice without changing its expected answers."});
    }
    for (const [i,j] of (rendered?.journeys??[]).entries()) {
      for (const finding of j.findings)
        add(finding.priority==="blocker"?Rank.Regression:Rank.Review,{source:"render",priority:finding.priority,
          reason:finding.rule,journey:i+1,suggestion:finding.action,
          verify:"Regenerate the page and repeat the original journeys at every approved viewport."});
    }
    if (selection) testActions(selection,add);
    if (controls) comparisonActions(controls,add);
    if (operator) evidenceActions(operator,selection,add,"operator");
    if (integration) {
      const comparison=integration.isolation;
      const effects=comparison && isolationAdvice(comparison);
      if (comparison && effects) add(Rank.Evidence,{
        source:"integration",priority:"investigate",reason:"integration-sensitivity",file:comparison.test,side:"head",
        suggestion:"The integration passed. With one setting changed per trial, the same tests ran twice. "+effects,
        verify:comparison.trials.some(t=>t.sourceCommit)
          ? "Review the affected test lines in alchemi_inbox. Confirm the intended behavior with the operator before changing any pins. The comparison covers only these tests."
          : "Check the affected lines in integration.isolation and reproduce each setting separately. Do not add counts or change assertions to clear a setup failure.",
      });
      evidenceActions(integration,selection,add,"integration",integration.collectionChanges);
    }
    for (const t of challenge?.trials??[]) {
      if (t.status!=="gap" || !t.suggestion || !t.witnesses?.length) continue;
      const regression=challenge?.regression?.mutationId===t.id?challenge.regression:undefined;
      const discovered=regression?.pytestDiscovery;
      const directory=regression?.testFile.split("/").slice(0,-1).join("/");
      const suite=regression?.pytestSuite;
      if (suite && suite.verdict!=="passed") {
        const advice=!suite.originalOutcomesPreserved
          ? "Compare the original cases with and without the new file. Check test order and shared fixtures."
          : suite.addedTest!=="passed"
          ? "Reproduce the new case in isolation and in the full suite. Check for shared state."
          : suite.before.failed
          ? "Reproduce the original failures in isolated CI. Check prerequisites before changing assertions."
          : "Review skips, expected failures and unexpected passes in the original suite.";
        add(Rank.Coverage,{source:"challenge",priority:"investigate",reason:"test-gap",side:"head",
          file:t.file,line:t.line,column:t.column,mutationId:t.id,witnesses:t.witnesses,cases:t.witnesses.length,regression,
          suggestion:t.suggestion+` Patch withheld. Pytest failures went from ${suite.before.failed} to ${suite.after.failed}. `+
            `The new case was ${suite.addedTest}. `+
            (suite.originalOutcomesPreserved?"Original outcomes were preserved.":"Original outcomes changed."),
          verify:advice+" Ask the operator to repeat the full proposal comparison."});
        continue;
      }
      add(Rank.Coverage,{source:"challenge",priority:"investigate",reason:"test-gap",side:"head",
        file:t.file,line:t.line,column:t.column,mutationId:t.id,witnesses:t.witnesses,cases:t.witnesses.length,
        ...(regression && {regression}),
        suggestion:t.suggestion+(suite
          ? ` All ${suite.after.passed} pytest cases passed twice with the proposal. Review the private regression test with the operator.`
          : discovered
          ? ` Default pytest discovery retained ${discovered.beforeCollected} cases and found the new one. Only the new case ran. Review the private regression test with the operator.`
          : regression
          ? " Review the private regression test with the operator. Match the diff ID and confirm test discovery before adoption."
          : " Ask the operator to run test-strengthen "+
            (t.kind==="firstOnly"?"--first-append-only --at FILE:LINE ":"")+
            "--mutation-id with this ID and review the private regression test."),
        verify:regression
          ? "For a commit adding only this test, ask the operator to rerun test-strengthen --adopted-head COMMIT --diff-id ID"+
            (directory?" --test-directory "+directory:"")+(t.kind==="firstOnly"?" --first-append-only --at FILE:LINE":"")+
            " with the original pins and mutation. Check CI discovery separately. "+
            (suite?"Repeat --verify-pytest-discovery --verify-pytest-suite on the actual commit.":
              "For pytest, the operator can add --verify-pytest-discovery after reviewing the full tracked tree.")
          : "Repeat the same mutation with a newly approved test report. Require detection and a passing unchanged implementation."});
    }
    if (challenge?.unverified) add(Rank.Coverage,{source:"challenge",priority:"investigate",reason:"challenge-inconclusive",
      suggestion:"Check whether the examples exposed a wrong answer and whether test collection stayed stable.",
      verify:"Repeat the pinned challenge in isolation before drawing conclusions about test coverage."});
  }
  const pair=r.command?.comparison;
  const summary={
    repository,reviewedCommit,previousCommit,pull,generatedAt,warnings,behavior,verifiedPatch,
    focus,snapshotId:working.snapshotId,changedFiles:working.changedFiles,
    reviewedFindings:autopilot.findings,workingFindings:working.findings,
    ...(!stale && feedback && {feedback:feedback.summary}),
    ...(!stale && r.rustCheck && {rustCheck:{status:r.rustCheck.status,reportSha256:r.rustCheck.reportSha256}}),
    ...(!stale && integration && {integration:operatorTotals(integration)}),
    ...(!stale && operator && {operatorTests:operatorTotals(operator)}),
    ...(!stale && pair && {commandComparison:{candidateCommit:pair.candidateCommit,outcome:pair.outcome}}),
    ...(!stale && {challenge:challenge?.status,command:r.command?.behavior,rust:r.rust?.behavior,
      ...(r.rust?.approvedHead && {rustApprovedHead:r.rust.approvedHead}),contract:scheduled?.behavior,render:rendered?.status,selected:selection?.behavior,
      originalCommit:selection?.results.testReplay?.baseCommit}),
  };
  // Only a validated full inventory opts into paged actions. Rebuild
  // the complete ranking on each call, including unsampled locations.
  const binding=!stale && feedback?.additional?["next/v1",summary]:undefined;
  return nextReport.parse({...summary,...page(queue,cursor,binding)});
}
