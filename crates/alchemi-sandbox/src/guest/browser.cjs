// Fixed entry point inside a disposable image. No package resolution from the checkout.
"use strict";
const fs = require("node:fs");
const { chromium } = require("/opt/alchemi/node_modules/playwright-core");
const axe = require("/opt/alchemi/node_modules/axe-core");
const origin = "https://alchemi.invalid";
const types = new Map(Object.entries({
  html: "text/html", css: "text/css", js: "text/javascript", mjs: "text/javascript",
  svg: "image/svg+xml", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg",
  webp: "image/webp", gif: "image/gif", ico: "image/x-icon", avif: "image/avif",
  woff: "font/woff", woff2: "font/woff2",
}));

// Read the final document's buffered performance entries before axe changes the DOM.
function metrics() {
  function entries(type) {
    if (!PerformanceObserver.supportedEntryTypes.includes(type)) return null;
    const observer = new PerformanceObserver(() => {});
    observer.observe({type, buffered:true, ...(type === "event" ? {durationThreshold:16} : {})});
    const result = observer.takeRecords();
    observer.disconnect();
    return result;
  }
  const paint = entries("largest-contentful-paint")?.at(-1);
  const shifts = entries("layout-shift");
  let peak = 0, sum = 0, start = 0, last = 0;
  for (const shift of shifts ?? []) {
    if (shift.hadRecentInput) continue;
    const time = shift.startTime;
    if (!sum || time - last >= 1000 || time - start >= 5000) {
      start = time;
      sum = 0;
    }
    last = time;
    sum += shift.value;
    peak = Math.max(peak, sum);
  }
  const events = entries("event")?.filter(e => e.interactionId) ?? [];
  return {
    lcpMs: paint ? Math.round(paint.startTime) : null,
    layoutShift: shifts ? peak : null,
    worstInteractionMs: events.length ? Math.max(...events.map(e => e.duration)) : null,
  };
}

// Install before navigation in an isolated world. Count resource entries as they
// arrive, including entries that leave the browser's finite timing buffer.
function observeWork() {
  let blocking = "renderBlockingStatus" in PerformanceResourceTiming.prototype ? 0 : null;
  let worst = null;
  function consume(entries) {
    for (const e of entries) {
      if (e.entryType === "resource" && blocking !== null) {
        if (e.renderBlockingStatus === "blocking") blocking++;
        else if (e.renderBlockingStatus !== "non-blocking") blocking = null;
      }
      if (e.entryType === "event" && e.interactionId && e.duration > 0) {
        worst = Math.max(worst ?? 0, e.duration);
      }
    }
  }
  const observer = new PerformanceObserver(list => consume(list.getEntries()));
  if (PerformanceObserver.supportedEntryTypes.includes("resource")) {
    observer.observe({type:"resource", buffered:true});
  } else blocking = null;
  if (PerformanceObserver.supportedEntryTypes.includes("event")) {
    observer.observe({type:"event", buffered:true, durationThreshold:16});
  }
  globalThis.finishWork = () => {
    consume(observer.takeRecords());
    observer.disconnect();
    return {blocking, worst};
  };
}

async function startProfile(page) {
  const session = await page.context().newCDPSession(page);
  const worldName = "alchemi-work";
  const {frameTree} = await session.send("Page.getFrameTree");
  let contextId;
  session.on("Runtime.executionContextCreated", ({context}) => {
    if (context.name === worldName && context.auxData?.frameId === frameTree.frame.id) {
      contextId = context.id;
    }
  });
  await session.send("Runtime.enable");
  await session.send("Page.enable");
  await session.send("Page.addScriptToEvaluateOnNewDocument", {
    worldName, source:"(" + observeWork.toString() + ")()",
  });
  await session.send("Performance.enable", {timeDomain:"timeTicks"});
  async function counters() {
    const {metrics} = await session.send("Performance.getMetrics");
    return new Map(metrics.map(({name,value}) => [name,value]));
  }
  const initial = await counters();
  return async () => {
    const final = await counters();
    function delta(name, scale = 1) {
      const n = (final.get(name) - initial.get(name)) * scale;
      return Number.isFinite(n) && n >= 0 ? Math.ceil(n) : null;
    }
    const work = contextId === undefined ? null : await session.send("Runtime.evaluate", {
      contextId, returnByValue:true, expression:"globalThis.finishWork()",
    });
    const data = work?.exceptionDetails ? null : work?.result.value;
    await session.detach();
    return {
      profile:{
        scriptMs:delta("ScriptDuration",1000),
        layoutMs:delta("LayoutDuration",1000),
        layoutCount:delta("LayoutCount"),
        blockingResources:data?.blocking ?? null,
      },
      worst:data?.worst ?? null,
    };
  };
}

async function measure(page) {
  // Keep the scanner's globals separate from application scripts.
  const session = await page.context().newCDPSession(page);
  const { frameTree } = await session.send("Page.getFrameTree");
  const { executionContextId } = await session.send("Page.createIsolatedWorld", {
    frameId: frameTree.frame.id, worldName: "alchemi",
  });
  const perf = await session.send("Runtime.evaluate", {
    contextId: executionContextId, returnByValue: true, expression: "(" + metrics.toString() + ")()",
  });
  if (perf.exceptionDetails || !perf.result.value) throw Error();
  const result = await session.send("Runtime.evaluate", {
    contextId: executionContextId, awaitPromise: true, returnByValue: true,
    expression: axe.source + '\n;axe.run(document, {iframes:false, resultTypes:["violations"]})' +
      '.then(r => r.violations.map(v => ({rule:v.id,impact:v.impact,nodes:v.nodes.length})))',
  });
  if (result.exceptionDetails || !Array.isArray(result.result.value)) throw Error();
  return { violations:result.result.value, ...perf.result.value };
}

// Do not return field contents from the runner. A missing, ambiguous or
// obscured control cannot establish either a distinct start or a match.
async function visibleValue(locator, field = false) {
  if (await locator.count() !== 1 || !(await locator.isVisible())) return null;
  await locator.scrollIntoViewIfNeeded();
  return locator.evaluate((element, isField) => {
    if (!element.checkVisibility({opacityProperty:true,visibilityProperty:true})) return null;
    const rect = element.getBoundingClientRect();
    const x = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
    const y = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
    const hit = document.elementFromPoint(x, y);
    if (!hit || !element.contains(hit)) return null;
    if (isField) {
      return element instanceof HTMLTextAreaElement ||
        (element instanceof HTMLInputElement && ["text","search","email","url","tel"].includes(element.type));
    }
    const text = element.innerText;
    return typeof text === "string" && text.length <= 4096 ? text : null;
  }, field);
}

const visibleText = locator => visibleValue(locator);
// Keep the comparison in the driver. Never give the reloaded page the answer.
async function fieldCheck(locator, value, equal) {
  if (!await visibleValue(locator, true)) return false;
  return ((await locator.inputValue()) === value) === equal;
}

const settle = page => page.evaluate(() =>
  new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));

// Runs in a separate JS world. Text, URLs and input values stay inside Chromium.
async function inspectSite(limit,width) {
  function visible(element) {
    return element.checkVisibility({opacityProperty:true,visibilityProperty:true}) &&
      element.getClientRects().length > 0 && !element.closest("[inert]");
  }
  const controls = [];
  let total = 0, excludedLinks = 0;
  const selector = 'a[href],button,[role="button"],input:is([type="submit"],[type="button"],[type="reset"],[type="checkbox"]),summary';
  const candidates = document.querySelectorAll(selector);
  if (candidates.length > 2000) throw Error();
  for (const element of candidates) {
    if (!visible(element) || element.matches(":disabled") || element.closest('[aria-disabled="true"]')) continue;
    const link = element.matches("a[href]");
    if (link) {
      let url;
      try { url = new URL(element.getAttribute("href"), document.baseURI); } catch {}
      if (url?.origin !== location.origin || url?.protocol !== "https:" || element.hasAttribute("download")) {
        excludedLinks++;
        continue;
      }
    }
    total++;
    if (controls.length >= limit) continue;
    const path = [];
    for (let e = element; e && e !== document.documentElement; e = e.parentElement) {
      if (path.length === 64) throw Error();
      const position = Array.prototype.indexOf.call(e.parentElement.children, e) + 1;
      if (position < 1 || position > 65535) throw Error();
      path.unshift(position);
    }
    const kind = link ? "link" : element.matches('summary,input[type="checkbox"]') ? "toggle" : "button";
    controls.push({path,kind,tabStop:null});
  }
  const text = document.body && (visible(document.body) || getComputedStyle(document.body).display === "contents")
    ? document.body.innerText.trim() : "";
  const media = document.querySelectorAll("img,canvas,svg,video,audio,iframe,input,textarea,select,button");
  const blank = !text && ![...media].some(visible);
  let fragmentMissing = false;
  if (location.hash.length > 1) {
    let name;
    try { name = decodeURIComponent(location.hash.slice(1)); } catch {}
    fragmentMissing = !name || (name.toLowerCase() !== "top" &&
      !document.getElementById(name) && !document.getElementsByName(name).length);
  }
  const fields = document.querySelectorAll("details,dialog,input,textarea,select,[aria-pressed],[aria-expanded],[aria-selected],[aria-checked]");
  if (fields.length > 2000 || text.length > 1000000) throw Error();
  const states = [...fields].filter(visible).map(e => [
    e.value,e.checked,e.open,e.disabled,
    ...["aria-pressed","aria-expanded","aria-selected","aria-checked"].map(a=>e.getAttribute(a)),
  ]);
  const bytes = new TextEncoder().encode(JSON.stringify([text, states]));
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))).join(".");
  return {overflowPx:Math.max(0,document.documentElement.scrollWidth-width),controls,total,excludedLinks,blank,fragmentMissing,digest};
}

async function inspect(page, limit, width) {
  const session = await page.context().newCDPSession(page);
  try {
    const { frameTree } = await session.send("Page.getFrameTree");
    const { executionContextId } = await session.send("Page.createIsolatedWorld", {
      frameId:frameTree.frame.id, worldName:"alchemi-explore",
    });
    const result = await session.send("Runtime.evaluate", {
      contextId:executionContextId, returnByValue:true, awaitPromise:true,
      expression:"(" + inspectSite.toString() + ")(..." + JSON.stringify([limit,width]) + ")",
    });
    if (result.exceptionDetails || !result.result.value) throw Error();
    return result.result.value;
  } finally { await session.detach(); }
}

function controlSelector(path) {
  return ":root"+path.map(i=>" > :nth-child("+i+")").join("");
}

// Use real Tab events, including any roving focus or traps implemented by the page.
async function tabStops(page, controls) {
  const selectors=controls.map(c=>controlSelector(c.path));
  const reached=()=>page.locator("css=:focus").evaluateAll((nodes,selectors)=>
    selectors.findIndex(s=>nodes.some(node=>node.matches(s))),selectors);
  const start=page.url();
  for(let n=0;n<=32 && controls.some(c=>c.tabStop===null);n++) {
    if(n)await page.keyboard.press("Tab");
    if(page.url()!==start)break;
    const i=await reached();
    if(i>=0 && controls[i].tabStop===null)controls[i].tabStop=n;
  }
}

async function explorePage(page, options, stats, size) {
  await page.waitForTimeout(125);
  const {limit, pick} = options;
  const initial = await inspect(page,limit,size.width);
  const baseline = stats();
  if (pick === undefined) {
    const {violations,lcpMs,layoutShift} = await measure(page);
    if (size.width === 1440) await tabStops(page, initial.controls);
    const final = stats();
    return {controls:initial.controls, total:initial.total, excludedLinks:initial.excludedLinks,
      blank:initial.blank, violations, lcpMs, layoutShift, loadMs:baseline.loadMs,
      overflowPx:initial.overflowPx, pageErrors:final.pageErrors, blockedRequests:final.blockedRequests};
  }
  const found = initial.controls[pick];
  if (!found || found.kind !== options.kind || JSON.stringify(found.path) !== JSON.stringify(options.path)) {
    return {effect:"unstable"};
  }
  const target = page.locator("css="+controlSelector(found.path));
  const start = page.url();
  // A quiet observation separates spontaneous updates from effects of the interaction.
  await page.waitForTimeout(150);
  const before = await inspect(page,limit,size.width);
  if (start !== page.url() || initial.digest !== before.digest ||
      JSON.stringify(found) !== JSON.stringify(before.controls[pick])) return {effect:"unstable"};
  let clicked = false;
  try {
    if (size.width === 390) await target.tap();
    else await target.click();
    clicked = true;
  } catch {}
  await page.waitForTimeout(300);
  const end = stats();
  if (end.missingPage) return {effect:"missingPage"};
  if (end.pageErrors > baseline.pageErrors) return {effect:"pageError"};
  if (end.blockedRequests > baseline.blockedRequests) return {effect:"blocked"};
  if (!clicked) return {effect:"unreachable"};
  if (baseline.pageErrors || baseline.blockedRequests) return {effect:"unstable"};
  const url = new URL(page.url());
  if (url.origin !== origin || url.protocol !== "https:") return {effect:"blocked"};
  const after = await inspect(page,limit,size.width);
  if (after.blank) return {effect:"blank"};
  if (after.overflowPx > initial.overflowPx) return {effect:"overflow"};
  // An empty fragment is common in placeholder links and cannot show a destination.
  if (url.href !== start && (url.hash || url.href.split("#")[0] !== start.split("#")[0])) {
    if (after.fragmentMissing && (before.digest === after.digest || url.pathname !== new URL(start).pathname)) return {effect:"missingFragment"};
    return {effect:"navigated"};
  }
  return {effect:before.digest === after.digest ? "unchanged" : "responded"};
}

async function run(openContext, { files, page: entry, viewport, steps, targets, explore, probe, holdMs, profile }) {
  const mobile = viewport === "mobile";
  const size = mobile ? { width:390, height:844 } : { width:1440, height:900 };
  const options = {
    viewport:size, isMobile:mobile, hasTouch:mobile, serviceWorkers:"block", acceptDownloads:false,
  };
  const loaded = new Set();
  let missingPage = false;
  let blockedRequests = 0, pageErrors = 0, completedSteps = 0;
  async function routeAsset(route) {
    const req = route.request();
    const url = new URL(req.url());
    let file;
    try { file = decodeURIComponent(url.pathname.slice(1)); } catch {}
    if (file?.endsWith("/") || file === "") file += "index.html";
    const type = types.get(file?.split(".").pop());
    if (url.origin !== origin || req.method() !== "GET" || !type || !Object.hasOwn(files, file)) {
      if (explore && url.origin === origin && req.method() === "GET" && req.isNavigationRequest() &&
          req.frame() === page.mainFrame() && !Object.hasOwn(files, file)) missingPage = true;
      blockedRequests++;
      return route.abort("blockedbyclient");
    }
    loaded.add(file);
    const body = type.startsWith("text/") || type === "image/svg+xml"
      ? Buffer.from(files[file]) : Buffer.from(files[file], "hex");
    return route.fulfill({ contentType:type, body });
  }

  // Register the same restrictions before visiting any project page in either process.
  async function openPage() {
    const context = await openContext(options);
    await context.route("**/*", routeAsset);
    await context.routeWebSocket("**/*", socket => {
      blockedRequests++;
      return socket.close();
    });
    const pages = context.pages();
    if (pages.length > 1 || (pages.length && pages[0].url() !== "about:blank")) throw Error();
    const tab = pages[0] ?? await context.newPage();
    tab.setDefaultTimeout(1100);
    if (explore) tab.on("download", () => blockedRequests++);
    tab.on("pageerror", () => pageErrors++);
    tab.on("dialog", dialog => { pageErrors++; return dialog.dismiss(); });
    context.on("page", popup => { blockedRequests++; return popup.close(); });
    return tab;
  }
  let page = await openPage();
  function target(selector) {
    if (selector.id !== undefined) return page.locator('css=[id="' + selector.id + '"]');
    if (selector.label !== undefined) return page.getByLabel(selector.label, {exact:true});
    return page.getByRole(selector.role, {name:selector.name, exact:true});
  }
  async function problem(locator) {
    const matches = await locator.count();
    return matches === 0 ? "missing" : matches > 1 ? "ambiguous" : "unavailable";
  }
  const finishProfile = profile ? await startProfile(page) : null;
  const start = performance.now();
  const entryUrl = origin + "/" + entry.split("/").map(encodeURIComponent).join("/");
  await page.goto(entryUrl, {
    waitUntil:"load", timeout:2200,
  });
  const loadMs = Math.ceil(performance.now() - start);
  if (explore) {
    return explorePage(page, explore, () => ({pageErrors,blockedRequests,missingPage,loadMs}), size);
  }
  const overflow = () => page.evaluate(width =>
    Math.max(0, document.documentElement.scrollWidth - width), size.width);
  let overflowPx = await overflow();
  let stepProblem = null, before, triggered;
  const checks = [];
  for (const step of steps) {
    if (probe && completedSteps === probe.index) {
      before = [];
      for (const i of probe.targets) before.push(await visibleText(target(targets[i])));
      triggered = performance.now();
    }
    try {
      switch (step.action) {
        case "fill": {
          const field = target(step);
          if (step.verifyOnReload || step.verifyOnRestart) {
            await field.waitFor({state:"visible"});
            checks.push({step:completedSteps+1, distinctStart:await fieldCheck(field,step.value,false)});
          }
          await field.fill(step.value);
          break;
        }
        case "click": await target(step).click(); break;
        case "press": await page.keyboard.press(step.key); break;
        case "waitFor": await target(step).waitFor({state:"visible"}); break;
        default: throw Error();
      }
      completedSteps++;
    } catch {
      stepProblem = step.action === "press" ? "unavailable" : await problem(target(step));
      break;
    }
  }
  if (holdMs && !stepProblem) await new Promise(resolve => setTimeout(resolve,holdMs));
  await settle(page);
  if (new URL(page.url()).origin !== origin) throw Error();
  overflowPx = Math.max(overflowPx, await overflow());
  const texts = [], assertionProblems = [];
  for (const selector of targets) {
    const locator = target(selector);
    const text = stepProblem ? null : await visibleText(locator);
    texts.push(text);
    assertionProblems.push(stepProblem || text !== null ? null : await problem(locator));
  }
  const elapsedMs = before && !stepProblem ? Math.ceil(performance.now()-triggered) : undefined;
  // Exclude the accessibility scan and persistence probes from the work counters.
  const work = await finishProfile?.();
  const measurements = await measure(page);
  if (work) {
    measurements.profile = work.profile;
    if (work.worst !== null) {
      measurements.worstInteractionMs = Math.max(work.worst,measurements.worstInteractionMs ?? 0);
    }
  }
  let reloadChecks;
  if (checks.length && !stepProblem) {
    reloadChecks = checks;
    async function sample(key) {
      for (const check of checks) {
        const step = steps[check.step-1];
        if (key === "afterRestart" && !step.verifyOnRestart) continue;
        check[key] = page.url() === entryUrl && await fieldCheck(target(step),step.value,true);
      }
    }
    async function revisit(key) {
      try {
        const restart = key === "afterRestart";
        if (restart) page = await openPage();
        const navigation = {waitUntil:"load",timeout:2200};
        const response = restart ? await page.goto(entryUrl,navigation) : await page.reload(navigation);
        if (!response?.ok() || response.url() !== entryUrl) return false;
        await settle(page);
        await sample(key);
        overflowPx = Math.max(overflowPx, await overflow());
        return true;
      } catch {
        // Keep earlier observations but never credit a partial sample.
        for (const check of checks) delete check[key];
        return false;
      }
    }
    await sample("beforeReload");
    if (page.url() === entryUrl && await revisit("afterReload") && steps.some(s => s.verifyOnRestart)) {
      await revisit("afterRestart");
    }
  }
  return { reloadChecks, before, elapsedMs, loadMs, overflowPx, completedSteps, stepProblem, assertionProblems, texts, pageErrors, blockedRequests, loaded:[...loaded], ...measurements };
}

async function main() {
  const request = JSON.parse(fs.readFileSync(0, "utf8"));
  const launch = {executablePath:"/usr/bin/chromium", timeout:3500};
  let active;
  async function openContext(options) {
    if (request.persistentProfile) {
      // Closing a persistent context shuts down Chromium. Only the container's
      // private tmpfs profile survives. Never export or inject storage state.
      if (active) await active.close();
      active = await chromium.launchPersistentContext("/work/profile", {...launch, ...options});
      return active;
    }
    active = await chromium.launch(launch);
    return active.newContext(options);
  }
  try {
    const reply = await run(openContext, request);
    fs.writeFileSync(1, JSON.stringify(reply));
  } finally { await active?.close(); }
}

setTimeout(() => process.exit(124), process.argv[1] === "render" ? 50000 : 8500).unref();
main().catch(() => process.exit(125));
