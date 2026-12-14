import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { consistentJourney, journey } from "./audit.js";

const count = z.number().int().nonnegative();
const digest = z.string().regex(/^[a-f0-9]{64}$/);
const image = z.string().regex(/^sha256:[a-f0-9]{64}$/);
const status = z.enum(["passed", "failed"]);
const priority = z.enum(["blocker","review"]);
const identity = {
  commit:z.string().regex(/^[a-f0-9]{40}$/), planSha256:digest, pageSha256:digest,
  pythonImage:image, browserImage:image, inputs:count.min(1).max(2000),
  pageBytes:count.min(1).max(8*1024*1024), status,
};
const visit = z.strictObject({
  result:journey.strict().extend({
    page:z.literal("index.html"), status, blockedRequests:z.literal(0),
    overflowPx:count, pageErrors:count, loadedAssets:z.tuple([z.literal("index.html")]),
    accessibility:journey.shape.accessibility.unwrap(), changedAssets:z.never().optional(),
  }),
  issues:z.array(z.object({rule:z.string(), priority, file:z.literal("index.html"), line:z.literal(1)})),
});
const attempt = z.array(visit).min(1).max(8);
const receipt = z.strictObject({version:z.literal(1), ...identity, attempts:z.tuple([attempt,attempt])});
type Visit = z.infer<typeof visit>;

const guidance = {
  "browser.overflow":"Check the viewport meta tag and fixed widths. Let groups wrap and retest the narrowest screen.",
  "browser.page-error":"Reproduce in the offline browser and check uncaught errors and dialogs.",
  "browser.interaction":"Check the first unfinished step for an absent, obstructed or ambiguous control.",
  "browser.result":"Trace the event handler and displayed value against the original assertion.",
  "browser.before":"Check the starting state before the target action.",
  "browser.control":"Replay without the triggering action and check timers and automatic updates.",
  "browser.reload-start":"Use a distinct initial value and one visible editable field.",
  "browser.reload-before":"Check for premature field resets before reloading.",
  "browser.reload-after":"Verify the save handler and restore the saved edit on reload.",
  "browser.restart":"Check durable storage and restore edits in a fresh browser session.",
  "budget.page-load":"Reduce synchronous startup work and remove blocking resources.",
  "budget.lcp":"Prioritize the main visible content and defer nonessential work.",
  "budget.layout-shift":"Reserve space for asynchronously loaded content.",
  "budget.script-ms":"Profile startup scripts and split long tasks.",
  "budget.layout-ms":"Reduce the scope of layout recalculation.",
  "budget.layout-count":"Batch geometry reads before DOM writes.",
  "budget.blocking-resources":"Defer noncritical scripts and styles.",
  "budget.asset-bytes":"Resize images and split unused JavaScript.",
  "budget.interaction-ms":"Profile input handlers and defer work until after paint.",
  "axe.aria-prohibited-attr":"Use a semantic element that supports the attribute. Give informative swatches an image role before naming them.",
  "axe.color-contrast":"Increase foreground contrast against the actual background, including muted text and active controls.",
  "axe.region":"Place content inside appropriate landmarks and label repeated regions.",
  "axe.label":"Associate each field with a visible label.",
  "axe.button-name":"Give each button a descriptive accessible name.",
  "axe.link-name":"Give each link a descriptive accessible name.",
  "axe.image-alt":"Describe informative images and mark decorative images with empty alternative text.",
  "axe.other":"Inspect the accessibility violation locally in the final page state and verify with assistive technology.",
};
type Rule = keyof typeof guidance;
const finding = z.strictObject({
  rule:z.enum(Object.keys(guidance) as Rule[]), priority, nodes:count.positive().optional(),
  action:z.string(),
});
export const renderSummary = z.strictObject({
  ...identity, reportSha256:digest,
  journeys:z.array(z.strictObject({
    viewport:journey.shape.viewport, status, completedSteps:count, assertions:count,
    mismatches:count, overflowPx:z.tuple([count,count]), pageErrors:count,
    findings:z.array(finding).max(12), unlisted:count,
  })).min(1).max(8),
});

// Reconstruct issue identities from the measurements. Ignore all supplied
// prose, including the report's suggested actions and assertion targets.
function findings({result:r,issues}:Visit) {
  const expected:{rule:string,priority:"blocker"|"review",nodes?:number}[] = [];
  function block(rule:Rule) { expected.push({rule,priority:"blocker"}); }
  const stopped = r.selectors ? r.completedSteps < r.selectors.steps.length
    : issues.some(i=>i.rule==="browser.interaction");
  // ID-only journeys omit selector metadata and the planned step count.
  if (!consistentJourney(r,true,stopped ? r.completedSteps+1 : undefined) ||
      (stopped && r.completedSteps===16)) throw Error("Inconsistent visit");
  if (stopped) block("browser.interaction");
  for (const _ of r.mismatches) block("browser.result");
  for (const c of r.reloadChecks ?? []) {
    if (c.afterRestart==="failed") block("browser.restart");
    if (c.distinctStart==="failed") block("browser.reload-start");
    if (c.beforeReload==="failed") block("browser.reload-before");
    else if (c.afterReload==="failed") block("browser.reload-after");
  }
  for (const c of r.transition?.checks ?? []) {
    if (c.before==="failed") block("browser.before");
    if (c.withoutAction==="failed") block("browser.control");
  }
  if (r.overflowPx) block("browser.overflow");
  if (r.pageErrors) block("browser.page-error");
  function budget(rule:Rule, value?:number|null, limit?:number|null) {
    if (value!=null && limit!=null && value>limit) block(rule);
  }
  budget("budget.page-load",r.loadMs,r.maxLoadMs);
  budget("budget.lcp",r.lcpMs,r.maxLcpMs);
  budget("budget.layout-shift",r.layoutShift,r.maxLayoutShift);
  if (r.performance?.sample) {
    const {sample:s,limits:l}=r.performance;
    budget("budget.script-ms",s.scriptMs,l.maxScriptMs);
    budget("budget.layout-ms",s.layoutMs,l.maxLayoutMs);
    budget("budget.layout-count",s.layoutCount,l.maxLayoutCount);
    budget("budget.blocking-resources",s.blockingResources,l.maxBlockingResources);
    budget("budget.asset-bytes",s.assetBytes,l.maxAssetBytes);
    budget("budget.interaction-ms",r.worstInteractionMs,l.maxInteractionMs);
  }
  for (const v of r.accessibility) {
    if (!v.nodes || !/^[a-z0-9-]{1,128}$/.test(v.rule)) throw Error("Invalid violation");
    expected.push({rule:"axe."+v.rule,nodes:v.nodes,
      priority:["serious","critical"].includes(v.impact) ? "blocker" : "review"});
  }
  if (issues.length!==expected.length || expected.some((e,i)=>
      e.rule!==issues[i]?.rule || e.priority!==issues[i]?.priority)) throw Error("Inconsistent findings");
  return expected.map(e=>{
    const rule = Object.hasOwn(guidance,e.rule) ? e.rule as Rule : "axe.other";
    return {...e,rule,action:guidance[rule]};
  });
}

// Match the renderer's stable signature while allowing timings and the
// number of overflowing pixels to vary within a repeated outcome.
function signature({result:r,issues}:Visit) {
  return [r.viewport,r.status,r.completedSteps,r.assertions,r.mismatches,r.selectors,
    r.reloadChecks,r.transition?.checks,r.pageErrors,r.accessibility,issues];
}

export function summarizeRender(raw:unknown, head:string, reportSha256:string) {
  const {version,attempts:[first,second],...meta}=receipt.parse(raw);
  if (meta.commit!==head || first.length!==second.length ||
      (meta.status==="failed")!==first.some(v=>v.result.status==="failed"))
    throw Error("Inconsistent render report");
  const journeys=first.map((a,i)=>{
    const b=second[i]!;
    if (!isDeepStrictEqual(signature(a),signature(b))) throw Error("Inconsistent attempts");
    const items=findings(a);
    findings(b);
    const r=a.result;
    items.sort((x,y)=>Number(y.priority==="blocker")-Number(x.priority==="blocker"));
    return {viewport:r.viewport,status:r.status,completedSteps:r.completedSteps,assertions:r.assertions,
      mismatches:r.mismatches.length,overflowPx:[r.overflowPx,b.result.overflowPx],pageErrors:r.pageErrors,
      findings:items.slice(0,12),unlisted:Math.max(0,items.length-12)};
  });
  return renderSummary.parse({...meta,reportSha256,journeys});
}
