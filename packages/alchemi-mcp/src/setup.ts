// Offline setup only. Probe the actual stdio launch before publishing a
// configuration. Neither the checkout nor a handoff supplies a command.
import {spawnSync} from "node:child_process";
import {lstatSync,realpathSync,writeFileSync} from "node:fs";
import {basename,dirname,isAbsolute,join,relative,sep} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {z} from "zod";
import {sessionUsage,usageTool} from "./session-usage.js";
import {autopilotConnection} from "./autopilot.js";
import {prReport} from "./pr-review.js";
import {changesReport} from "./test-changes.js";
import {evidencePins,evidenceSummary,optionCount,readBundle} from "./evidence.js";
import {pythonComparisons} from "./python-comparisons.js";
import {feedbackTemplate,feedbackSummary,fullFeedback} from "./feedback.js";
import {committedInventory,defaultBinary,inventoryInvocation,inventoryReport} from "./inventory.js";
import {commitId} from "./bisect.js";
import {isolationSummary} from "./isolation.js";
import {regressionSummary} from "./regression.js";
import {openHandoff} from "./handoff.js";
import {imageIssue,inboxReport,projectName,readExternal} from "./inbox.js";
import {rustCheckSummary} from "./rust-check.js";
import {rustSummary,scheduledRustPair} from "./rust.js";

const usage=`Usage: alchemi-agent [--root DIR] [--format json|codex] [--output FILE] [--session-usage]
                     [--test-evidence SHA256=/absolute/report.json]...
                     [--test-bundle SHA256=/absolute/reports.jsonl]
                     [--test-baseline SHA256=/absolute/previous.jsonl]
                     [--rust-check-evidence SHA256=/absolute/check.json]
                     [--python-comparison SHA256=/absolute/comparison.json]...
                     [--autopilot [--directory DIR] [--inventory | --working-inventory] [--pr NUMBER [--target SHA] [--pr-review] | --feedback FILE]]
                     [--handoff DIR [--test-report FILE --test-report-sha256 SHA256]
                                    [--rust-report FILE --rust-report-sha256 SHA256]]

Run in the Git root or specify --root. Use absolute paths for external
files and the handoff. Choose either the hourly Autopilot worker or a
test handoff. --directory overrides the hourly worker's latest directory.
Use --inventory for read-only access to all static findings at the reviewed commit.
Use --pr-review with --pr to replay the PR diff, growth and affected tests from local commits.
Use --working-inventory to also allow rechecks of current files, including untracked inputs.
Use one Cargo check, up to 64 test reports (16 MiB total) and 16 Python comparisons at one commit.
To compare two bundles at one commit, add --test-baseline to --test-bundle.
Instead of individual test reports, use one pinned bundle of up to 256 reports and files (16 MiB total).
Reports never grant test execution.
For a branch use --autopilot --feedback-template FILE to create private
review labels instead of settings. Edit decisions and use --feedback FILE.
Add --inventory to both commands to review sites beyond the sampled brief.
Output defaults to mcpServers JSON on stdout.
--output creates a new private file. Existing settings are never edited.`;

const reader=fileURLToPath(new URL("../../../tools/alchemi-inbox",import.meta.url));
const server=fileURLToPath(new URL("./server.js",import.meta.url));
const external=(root:string,path:string)=>{
  const rel=relative(root,path);
  return isAbsolute(rel) || rel===".." || rel.startsWith(".."+sep);
};
function requireValid(value:unknown):asserts value {
  if (!value) throw Error();
}

// The standalone reader checks the local origin and exact HEAD, including
// after reading the files. A failed test is a valid review to deliver.
const count=z.number().int().nonnegative();
const replayCounts=z.union([
  z.strictObject({status:z.enum(["notRun","inconclusive"])}),
  z.strictObject({status:z.enum(["passed","failed"]),passed:count,failed:count}),
]);
const rustSide=rustSummary.pick({behavior:true,reason:true,buildProfile:true,buildOom:true,buildLowSpace:true,runnerDeadline:true})
  .extend({passed:count.optional(),failed:count.optional(),ignored:count.optional(),
    returnedEarly:z.array(count).optional(),ignoredReplay:replayCounts.optional()});
const origin={approvedHead:rustSummary.shape.approvedHead};
const rustQueue=z.union([rustSide.extend(origin),z.strictObject({
  ...origin,
  behavior:z.string(),original:rustSide,alternative:rustSide,comparison:scheduledRustPair.shape.comparison,
})]);

function queueRust(rust:z.infer<typeof inboxReport>["rust"]) {
  const side=(r:z.infer<typeof rustSummary>)=>{
    const {ignoredReplay:replay,buildOom,buildLowSpace,buildProfile,runnerDeadline}=r;
    const expanded=replay?.attempts[0];
    // The standalone reader only publishes counts for a conclusive replay.
    const counts=(replay?.status==="passed" || replay?.status==="failed") && expanded?.stage==="complete"
      ? {passed:expanded.passed,failed:expanded.failed}:{};
    return {
      behavior:r.behavior,reason:r.reason,
      ...(r.observed && {passed:r.observed.passed,failed:r.observed.failed,ignored:r.observed.ignored}),
      ...(r.probe && {returnedEarly:r.probe.returnedEarly}),
      ...(replay && {ignoredReplay:{status:replay.status,...counts}}),
      ...(buildOom && {buildOom}),...(buildLowSpace && {buildLowSpace}),
      ...(runnerDeadline && {runnerDeadline}),
      ...(buildProfile && (buildOom || buildLowSpace || runnerDeadline) && {buildProfile}),
    };
  };
  if (!rust) return;
  const result="comparison" in rust?{behavior:rust.behavior,original:side(rust.original),
    alternative:side(rust.alternative),comparison:rust.comparison}:side(rust);
  return {...result,...(rust.approvedHead && {approvedHead:rust.approvedHead})};
}

const single=z.object({
  source:z.literal("handoff"),checkoutCommit:commitId,exitCode:z.number().int(),
  repositories:z.tuple([z.object({
    id:z.number().int().positive(),repository:projectName,head:commitId,
    review:z.object({generatedAt:z.iso.datetime()}),
    tests:z.object({behavior:z.enum(["passed","failed"]),failed:count}).optional(),
    imageIssue:imageIssue.optional(),
    selected:z.object({behavior:z.string(),inputChanges:z.unknown().optional()}).optional(),
    rust:rustQueue.optional(),
    integration:z.object({behavior:z.string(),isolation:isolationSummary.optional()}).optional(),
    challenge:z.object({regression:regressionSummary.optional()}).optional(),
    warnings:z.array(z.enum(["selection-unverified","rust-unverified","rust-approval-required","integration-unverified","isolation-unverified","challenge-unverified","regression-unverified",
      "image-unlisted","image-unavailable","tests-unavailable","selection-unavailable","integration-unavailable",
      "isolation-unavailable","rust-unavailable","challenge-unavailable"])),
  })]),
});

// Missing evidence alone is never permission to connect. Check the monitor's
// interruption record separately from the two readers' fallback warnings.
function interrupted(root:string,path:string,p:z.infer<typeof single>["repositories"][0]) {
  const missing=new Set<string>();
  const issue=p.imageIssue;
  const drift=p.selected?.inputChanges;
  if (!issue && !drift) return {missing};
  const h=openHandoff(root,path,p.repository,p.id);
  const {entry,tests}=h;
  requireValid(entry.head===p.head && h.brief.generatedAt===p.review.generatedAt &&
    (issue ? isDeepStrictEqual(entry.imageIssue,issue) || isDeepStrictEqual(h.runnerImages,issue)
      : !entry.imageIssue && !h.runnerImages));
  const absent=(file:string)=>!lstatSync(file,{throwIfNoEntry:false});
  // Supplemental roles have receipts. Keep all normal approval and probe
  // checks for those, and allow missing files only for the original roles.
  const roles=new Set(entry.imageIssue?.roles);
  if (roles.has("contract")) {
    const digest=tests.binding.sha256;
    requireValid(digest && !p.tests && entry.total===undefined && entry.failed===undefined);
    const receipt=z.strictObject({
      version:z.literal(1),kind:z.literal("contract"),repository:z.literal(p.repository),
      generatedAt:z.iso.datetime(),head:z.null(),behavior:z.literal("unverified"),stage:z.literal("review"),
    }).parse(readExternal(root,tests.file,digest,65536,true));
    const time=Date.parse(receipt.generatedAt);
    requireValid(time>=Date.parse(p.review.generatedAt) && time<=h.end);
    missing.add("tests-unavailable");
  }
  if (roles.has("selection")) {
    requireValid(!p.selected && absent(h.selected));
    missing.add("selected-unavailable");
  }
  // Input drift precludes a selected run and its challenge even after the
  // contract image returns. The server independently replays the pinned inputs.
  if (drift) requireValid(absent(h.selected) && isDeepStrictEqual(entry.selection,{behavior:"unverified",inputChanges:drift}));
  if (entry.challenge && (drift || roles.has("selection") || roles.has("contract"))) {
    requireValid(isDeepStrictEqual(entry.challenge,{status:"unverified"}) && absent(h.challenge) && absent(h.regression));
    missing.add("challenge-unavailable");
  }
  if (roles.has("integration")) {
    requireValid(!p.integration && absent(h.integration) && absent(h.isolation) &&
      (!entry.isolation || isDeepStrictEqual(entry.isolation,{status:"unverified"})));
    missing.add("integration-unavailable");
  }
  if (roles.has("isolation")) {
    requireValid(absent(h.isolation));
    missing.add("isolation-unavailable");
  }
  if (roles.has("rust") || roles.has("comparison")) {
    requireValid(!p.rust && absent(h.rust));
    missing.add("rust-unavailable");
  }
  // Compare the original pins and generation again after the stdio probe.
  return {missing,generation:tests.binding};
}

function inspect(root:string,path:string) {
  const result=spawnSync("python3",["-I",reader,"--handoff",path,"--json"],{
    cwd:root,env:{PATH:process.env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1",
      GIT_NO_LAZY_FETCH:"1",GIT_TERMINAL_PROMPT:"0"},
    timeout:60000,maxBuffer:2*1024*1024,stdio:["ignore","pipe","ignore"],encoding:"utf8",
  });
  const review=single.parse(JSON.parse(result.stdout));
  const [project]=review.repositories;
  requireValid(review.checkoutCommit===project.head && review.exitCode===result.status);
  const {missing,generation}=interrupted(root,path,project);
  const warnings=new Set([...missing].map(w=>w==="selected-unavailable"?"selection-unavailable":w));
  // The standalone reader returns early for drift, before checking challenges.
  if (!project.selected || project.selected.inputChanges) warnings.delete("challenge-unavailable");
  if (project.imageIssue) {
    requireValid(review.exitCode===2);
    warnings.add("image-"+project.imageIssue.status);
  }
  requireValid(!!project.tests===!missing.has("tests-unavailable") &&
    isDeepStrictEqual(warnings,new Set(project.warnings.filter(w=>w.startsWith("image-") || w.endsWith("-unavailable")))));
  return {...project,missing,generation};
}
type Project=ReturnType<typeof inspect>;
type Options={command:string,args:string[]};

type StaticReview=ReturnType<typeof autopilotConnection>;
type Pins=ReturnType<typeof evidencePins>;
type Reports={baseline?:Pins[number],bundle?:Pins[number],tests:Pick<Pins[number],"digest">[],comparisons:Pins,compiler:Pins[number]|undefined};
const attached=z.object({rustCheck:z.unknown().optional(),operatorTests:z.unknown().optional(),pythonComparisons:z.unknown().optional()});
type Read=(name:string)=>Promise<unknown>;

// Verify the exact ordered pins through the running server. A scheduled
// selection may annotate operator tests with additional setting differences.
async function probeReports(read:Read,{tests,comparisons,compiler,baseline,bundle}:Reports,head?:string,inbox?:unknown) {
  if (!tests.length && !comparisons.length && !compiler) return;
  const linked=inbox===undefined?undefined:attached.parse(inbox);
  let snapshot:string|undefined;
  function check(pins:Reports["tests"],data:{headCommit:string,snapshotId:string,reports:{reportSha256:string}[]}) {
    head??=data.headCommit;
    snapshot??=data.snapshotId;
    requireValid(head===data.headCommit && snapshot===data.snapshotId &&
      isDeepStrictEqual(pins.map(p=>p.digest),data.reports.map(r=>r.reportSha256)));
  }
  if (tests.length) {
    check(tests,evidenceSummary.parse(await read("alchemi_test_evidence")));
    if (linked) check(tests,evidenceSummary.parse(linked.operatorTests));
  }
  if (baseline) {
    const page=changesReport.parse(await read("alchemi_test_changes"));
    requireValid(page.headCommit===head && page.snapshotId===snapshot &&
      page.baseline.bundleSha256===baseline.digest && page.current.bundleSha256===bundle?.digest);
  }
  if (comparisons.length) {
    check(comparisons,pythonComparisons.parse(await read("alchemi_python_comparisons")));
    if (linked) check(comparisons,pythonComparisons.parse(linked.pythonComparisons));
  }
  if (compiler) {
    // Compiler snapshots use their own domain and inputs. Only the commit is shared.
    const r=rustCheckSummary.parse(await read("alchemi_rust_check"));
    requireValid(r.reportSha256===compiler.digest && (!head || head===r.headCommit) &&
      (!linked || isDeepStrictEqual(linked.rustCheck,r)));
  }
}

type Sources={
  reports:Reports,project?:Project,review?:StaticReview,feedback?:string,inventory?:"inventory"|"working-inventory",
  templateRoot?:string,prReview?:boolean,usageEnabled?:boolean,
};
async function probe(options:Options,{reports,project,review,feedback,inventory,templateRoot,prReview,usageEnabled}:Sources) {
  const client=new Client({name:"alchemi-setup",version:"1"});
  const transport=new StdioClientTransport({...options,stderr:"ignore"});
  try {
    await client.connect(transport);
    const {tools}=await client.listTools();
    requireValid(tools.every(tool=>tool.annotations?.readOnlyHint===true));
    const read=async(name:string,args={})=>{
      const r=await client.callTool({name,arguments:args},undefined,{timeout:180000});
      requireValid(!r.isError && r.structuredContent);
      return r.structuredContent;
    };
    requireValid(tools.some(t=>t.name===usageTool)===!!usageEnabled);
    if (usageEnabled) {
      const report=sessionUsage.parse(await read(usageTool));
      const names=tools.map(t=>t.name).filter(name=>name!==usageTool).sort();
      requireValid(report.unavailable===0 && report.tools.every(t=>t.requests===0) &&
        isDeepStrictEqual(report.tools.map(t=>t.name),names));
    }
    if (review) {
      const b=review.brief;
      const identity=z.object({repository:z.literal(b.repository),reviewedCommit:z.literal(b.head),
        previousCommit:z.literal(b.base),generatedAt:z.literal(b.generatedAt),verifiedPatch:z.literal(false),
        behavior:z.literal("unverified"),pull:inboxReport.shape.pull,warnings:z.array(z.literal("working-changes"))});
      const raw=await read("alchemi_inbox");
      const inbox=identity.extend({autopilot:inboxReport.shape.autopilot,working:inboxReport.shape.working}).parse(raw);
      const next=identity.extend({reviewedFindings:count,feedback:feedbackSummary.optional()})
        .parse(await read("alchemi_next",{focus:"reviewed"}));
      let labels;
      if (prReview) {
        message="Cannot reproduce the PR. Check the target and head commits, local history and current hourly report.";
        const page=prReport.parse(await read("alchemi_pr_review"));
        requireValid(b.pull && isDeepStrictEqual(page.pull,b.pull) && page.repository===b.repository &&
          page.generatedAt===b.generatedAt && page.reviewedCommit===b.head && page.baseCommit===b.base &&
          page.totals.findings===b.newFindings && page.newBlockers===b.pull.newBlockers &&
          page.verdict===b.comparison && page.section==="findings" && page.offset===0 &&
          page.findings.length===Math.min(page.totals.findings,20));
      }
      if (inventory) {
        const page=inventoryReport.parse(await read("alchemi_inventory"));
        requireValid(!page.comparison && page.repository===b.repository && page.reviewedCommit===b.head && page.generatedAt===b.generatedAt &&
          isDeepStrictEqual(page.pull,b.pull) && page.total===b.findings && page.blockers===b.blockers &&
          page.verdict===b.verdict && page.matched===page.total && page.findings.length===Math.min(page.total,20));
        if (templateRoot) {
          // Read all locations in one bounded CLI call instead of rescanning
          // the project for each twenty-row page. Never use working files.
          message="Cannot reproduce the full review. Check the commit and comparison, or omit --inventory for sampled labels.";
          const {args,timeout}=inventoryInvocation(templateRoot,b.head);
          const r=spawnSync(defaultBinary,args,{timeout,encoding:"utf8",maxBuffer:2*1024*1024,
            env:{PATH:process.env.PATH,SystemRoot:process.env.SystemRoot,GIT_TERMINAL_PROMPT:"0"}});
          requireValid(!r.error && (r.status===0 || r.status===1));
          const current=committedInventory(b,JSON.parse(r.stdout),r.status);
          requireValid(current.snapshotId===page.snapshotId);
          labels=fullFeedback(b,current).template;
        }
        if (inventory==="working-inventory") {
          const live=inventoryReport.parse(await read("alchemi_inventory",{working:true}));
          requireValid(live.repository===b.repository && live.reviewedCommit===b.head && live.generatedAt===b.generatedAt &&
            isDeepStrictEqual(live.pull,b.pull) && live.comparison?.reviewedSnapshotId===page.snapshotId &&
            live.snapshotId===inbox.working.snapshotId && live.comparison.reviewedTotal===page.total);
        }
      }
      if (feedback && next.feedback?.status!=="applied") {
        message="Check feedback formatting, repository, commit and current sites. Generate a fresh template if needed.";
        throw Error();
      }
      requireValid(isDeepStrictEqual(inbox.pull,b.pull) && isDeepStrictEqual(next.pull,b.pull) &&
        inbox.autopilot.verdict===b.verdict && inbox.autopilot.blockers===b.blockers &&
        inbox.autopilot.findings===b.findings && next.reviewedFindings===b.findings &&
        inbox.autopilot.comparison===b.comparison && inbox.autopilot.newFindings===b.newFindings);
      await probeReports(read,reports,b.head,raw);
      return labels;
    }
    if (!project) {
      await read("alchemi_check_diff");
      await probeReports(read,reports);
      return;
    }
    const inbox=await read("alchemi_inbox");
    const next=await read("alchemi_next",{focus:"reviewed"});
    const identity=z.object({repository:z.literal(project.repository),reviewedCommit:z.literal(project.head),
      generatedAt:z.literal(project.review.generatedAt),verifiedPatch:z.literal(false)});
    identity.parse(inbox);
    identity.parse(next);
    const statuses=z.object({
      scheduled:z.object({behavior:z.string(),failed:count}).optional(),
      imageIssue:imageIssue.optional(),
      rust:inboxReport.shape.rust,
      selected:z.object({behavior:z.string()}).optional(),selectionDrift:z.unknown().optional(),
      integration:z.object({status:z.string(),isolation:isolationSummary.optional()}).optional(),
      challenge:z.object({regression:regressionSummary.optional()}).optional(),
      warnings:z.array(z.string()),
    }).parse(inbox);
    const drift=project.selected?.inputChanges;
    const action=z.object({contract:z.string().optional(),rust:z.string().optional(),rustApprovedHead:rustSummary.shape.approvedHead,
      warnings:z.array(z.string())}).parse(next);
    const pending=project.warnings.includes("rust-approval-required");
    requireValid(statuses.warnings.includes("rust-approval-required")===pending &&
      action.warnings.includes("rust-approval-required")===pending &&
      (!pending || (!project.rust && !tools.some(t=>t.name==="alchemi_rust_results"))) &&
      (!statuses.rust || statuses.rust.source==="scheduled") &&
      isDeepStrictEqual(queueRust(statuses.rust),project.rust) && action.rust===project.rust?.behavior &&
      action.rustApprovedHead===project.rust?.approvedHead);
    requireValid(isDeepStrictEqual(statuses.scheduled,project.tests) && action.contract===project.tests?.behavior &&
      isDeepStrictEqual(statuses.imageIssue,project.imageIssue) &&
      isDeepStrictEqual(statuses.warnings,action.warnings) &&
      [...project.missing].every(w=>statuses.warnings.includes(w)) &&
      statuses.integration?.status===project.integration?.behavior &&
      isDeepStrictEqual(statuses.integration?.isolation,project.integration?.isolation) &&
      statuses.warnings.includes("isolation-unverified")===project.warnings.includes("isolation-unverified") &&
      statuses.selected?.behavior===(drift?undefined:project.selected?.behavior) &&
      isDeepStrictEqual(statuses.selectionDrift,drift) && !!statuses.challenge===!!project.challenge &&
      isDeepStrictEqual(statuses.challenge?.regression,project.challenge?.regression) &&
      statuses.warnings.includes("regression-unverified")===project.warnings.includes("regression-unverified") &&
      statuses.warnings.every(w=>w==="working-changes" || w==="regression-unverified" || w==="isolation-unverified" ||
        project.missing.has(w) || (w==="rust-approval-required" && pending) ||
        (w==="selected-unavailable" && !!drift)));
    if (project.selected) await read("alchemi_test_results");
    if (project.rust) await read("alchemi_rust_results");
    await probeReports(read,reports,project.head,inbox);
  } finally { await client.close(); }
}

let message=usage;
async function setup() {
  const s={type:"string"} as const;
  const {tokens,values:v}=parseArgs({tokens:true,options:{
    "test-evidence":{...s,multiple:true},"test-bundle":s,"test-baseline":s,"python-comparison":{...s,multiple:true},
    "session-usage":{type:"boolean"},autopilot:{type:"boolean"},inventory:{type:"boolean"},"working-inventory":{type:"boolean"},directory:s,pr:s,target:s,feedback:s,"feedback-template":s,
    root:s,format:s,output:s,handoff:s,"test-report":s,"test-report-sha256":s,help:{type:"boolean"},"pr-review":{type:"boolean"},
    "rust-check-evidence":s,"rust-report":s,"rust-report-sha256":s,
  }});
  requireValid(tokens.length===optionCount(v));
  if (v.help && tokens.length===1) return console.log(usage);
  const format=v.format??"json",report=v["test-report"],digest=v["test-report-sha256"];
  const rust=v["rust-report"],rustDigest=v["rust-report-sha256"];
  const template=v["feedback-template"];
  const tests=v["test-evidence"]??[],comparisons=v["python-comparison"]??[];
  const cargo=v["rust-check-evidence"];
  const compiler=cargo===undefined?undefined:evidencePins([cargo])[0];
  const bundle=v["test-bundle"]===undefined?undefined:evidencePins([v["test-bundle"]])[0];
  const baseline=v["test-baseline"]===undefined?undefined:evidencePins([v["test-baseline"]])[0];
  requireValid(!baseline || bundle);
  const individual=evidencePins(tests),pairs=evidencePins(comparisons,"python-comparison");
  const pins=[...individual,...pairs];
  requireValid(!(bundle && tests.length) && (template===undefined || (!pins.length && !compiler && !bundle)));
  const inventory=v["working-inventory"]?"working-inventory":v.inventory?"inventory":undefined;
  if (v["pr-review"]) requireValid(v.autopilot && v.pr!==undefined);
  if (inventory) requireValid(v.autopilot && !(v["working-inventory"] && (v.inventory || template!==undefined)));
  if (v.feedback!==undefined || template!==undefined) {
    requireValid(v.autopilot && v.pr===undefined && (template===undefined ||
      (v.feedback===undefined && v.output===undefined && v.format===undefined)));
  }
  requireValid(!v.help && (format==="json" || format==="codex") &&
    !(v.autopilot && v.handoff) && (v.autopilot || [v.directory,v.pr,v.target].every(p=>p===undefined)) &&
    (v.target===undefined || v.pr!==undefined) &&
    [v.handoff,v.output,v.directory,report,rust,v.feedback,template].every(p=>p===undefined || isAbsolute(p)) &&
    ((rust===undefined && rustDigest===undefined) || (v.handoff && rust && rustDigest && /^[a-f0-9]{64}$/.test(rustDigest))) &&
    ((report===undefined && digest===undefined) || (v.handoff && report && digest && /^[a-f0-9]{64}$/.test(digest))));
  message="Choose a Git project root with a local commit.";
  const root=realpathSync(v.root??process.cwd());
  const git=lstatSync(join(root,".git"));
  requireValid(git.isDirectory() || git.isFile());
  message="Keep handoffs, approvals and client settings outside the project.";
  for (const path of [v.handoff,report,rust,v.output,v.feedback,template,compiler?.file,bundle?.file,baseline?.file,...pins.map(p=>p.file)]) {
    if (path) requireValid(external(root,path) && external(root,realpathSync(dirname(path))));
  }
  message="Check the external JSON Lines test bundle and its digest.";
  const reports={baseline,bundle,tests:bundle?readBundle(root,bundle).map(({digest})=>({digest})):individual,comparisons:pairs,compiler};
  const args=[server,"--root",root];
  if (v["session-usage"]) args.push("--session-usage");
  if (v["test-bundle"]) args.push("--test-bundle",v["test-bundle"]);
  if (v["test-baseline"]) args.push("--test-baseline",v["test-baseline"]);
  if (cargo) args.push("--rust-check-evidence",cargo);
  for (const pin of tests) args.push("--test-evidence",pin);
  for (const pin of comparisons) args.push("--python-comparison",pin);
  const options={command:process.execPath,args};
  let project:Project|undefined,review:StaticReview|undefined;
  const inspectStatic=()=>autopilotConnection(root,v.directory,v.pr,v.target);
  if (v.autopilot) {
    message="Check the GitHub origin, local history, current hourly report and any requested PR or target.";
    review=inspectStatic();
    requireValid(external(root,review.file));
    args.push("--inbox-repo",review.repository,"--inbox",review.file,"--inbox-scope",review.scope);
    if (v.feedback) args.push("--feedback",v.feedback);
    if (inventory) args.push("--"+inventory);
    if (v["pr-review"]) args.push("--pr-review");
  }
  if (v.handoff) {
    message="Check Python 3, the private handoff, its age, the local origin and HEAD. Refresh unavailable receipts.";
    project=inspect(root,v.handoff);
    args.push("--inbox-repo",project.repository,"--inbox-handoff",v.handoff,"--handoff-id",String(project.id));
    message="For a selected suite supply its separate --test-report and --test-report-sha256. Omit both otherwise.";
    requireValid(!!project.selected===!!report);
    if (report && digest) args.push("--test-report",report,"--test-report-sha256",digest);
    message="For a Rust suite supply its separate --rust-report and --rust-report-sha256. Omit both otherwise.";
    requireValid(!!project.rust===!!rust);
    if (rust && rustDigest) args.push("--rust-report",rust,"--rust-report-sha256",rustDigest);
  }
  requireValid([options.command,...args].every(a=>!/[\p{Cc}]/u.test(a)));
  message="The read-only MCP check failed. Verify the trusted build, local commits, report pins and any separate approval digest.";
  const labels=await probe(options,{reports,project,review,feedback:v.feedback,inventory,prReview:v["pr-review"],
    usageEnabled:v["session-usage"],templateRoot:template && inventory ? root : undefined});
  if (review) {
    message="The project or hourly report changed during setup. Retry with a consistent review.";
    requireValid(isDeepStrictEqual(review,inspectStatic()));
  }
  if (v.handoff) {
    message="The handoff or checkout changed during setup. Retry with a consistent review.";
    requireValid(isDeepStrictEqual(project,inspect(root,v.handoff)));
  }
  message="A pinned report changed during setup. Review the report and its digest.";
  if (baseline) readBundle(root,baseline);
  if (bundle) readBundle(root,bundle);
  if (compiler) readExternal(root,compiler.file,compiler.digest,1024*1024,"pretty");
  for (const pin of pins) readExternal(root,pin.file,pin.digest,1024*1024,true);
  const config=format==="json"?JSON.stringify({mcpServers:{alchemi:options}},null,2)+"\n":
    "[mcp_servers.alchemi]\ncommand = "+JSON.stringify(options.command)+"\nargs = "+JSON.stringify(args)+"\n";
  const output=template??v.output;
  if (output) {
    message="Choose a new file in an existing directory outside the project. Existing files are preserved.";
    const parent=realpathSync(dirname(output));
    requireValid(external(root,parent));
    if (template && inventory) requireValid(labels);
    const contents=template && review?JSON.stringify(labels??feedbackTemplate(review.brief),null,2)+"\n":config;
    writeFileSync(join(parent,basename(output)),contents,{flag:"wx",mode:0o600});
    if (template) return console.error("Private template created. Edit only decision values, then connect with "+
      (inventory?"--inventory ":"")+"--feedback FILE.");
  } else process.stdout.write(config);
  if (project?.imageIssue)
    console.error("Image interruption. Affected checks remain unverified. Read alchemi_inbox and repeat setup with any required approvals after recovery.");
  if (project?.warnings.includes("rust-approval-required"))
    console.error("New Rust approval required. Rust results are disabled. Repeat setup with the approved report after the worker reruns.");
  if (compiler) console.error("Read alchemi_rust_check for compiler evidence. Test behavior remains unverified.");
  if (baseline) console.error("Compare both bundles with alchemi_test_changes. Check unmatched files, skips and settings.");
  if (reports.tests.length) console.error("Start with alchemi_test_actions. Use alchemi_test_prerequisites for shared missing inputs. Check headCommit and inspect the reports in alchemi_test_evidence. Use alchemi_test_inventory to find missing files.");
  if (comparisons.length) console.error("Start with alchemi_python_actions and check headCommit. Read alchemi_python_comparisons for the evidence.");
  if (v["pr-review"]) console.error("Use alchemi_pr_review for new findings, growth and affected tests at the reviewed commits.");
  console.error(project || review?"MCP connected. Start with alchemi_next and read alchemi_inbox for the reviewed commit.":
    "MCP connected. Start with alchemi_check_diff to inspect local changes.");
}

setup().catch(()=>{console.error(message);process.exitCode=2;});
