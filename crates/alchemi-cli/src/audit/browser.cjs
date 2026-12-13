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

async function visibleText(locator) {
  if (await locator.count() !== 1 || !(await locator.isVisible())) return null;
  await locator.scrollIntoViewIfNeeded();
  return locator.evaluate(element => {
    if (!element.checkVisibility({opacityProperty:true,visibilityProperty:true})) return null;
    const rect = element.getBoundingClientRect();
    const x = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
    const y = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
    const hit = document.elementFromPoint(x, y);
    const text = element.innerText;
    return hit && element.contains(hit) && typeof text === "string" && text.length <= 4096 ? text : null;
  });
}

async function run(browser, { files, page: entry, viewport, steps, targets }) {
  const mobile = viewport === "mobile";
  const size = mobile ? { width:390, height:844 } : { width:1440, height:900 };
  const context = await browser.newContext({
    viewport:size, isMobile:mobile, hasTouch:mobile, serviceWorkers:"block", acceptDownloads:false,
  });
  const loaded = new Set();
  let blockedRequests = 0, pageErrors = 0, completedSteps = 0;
  await context.route("**/*", async route => {
    const req = route.request();
    const url = new URL(req.url());
    let file;
    try { file = decodeURIComponent(url.pathname.slice(1)); } catch {}
    if (file?.endsWith("/") || file === "") file += "index.html";
    const type = types.get(file?.split(".").pop());
    if (url.origin !== origin || req.method() !== "GET" || !type || !Object.hasOwn(files, file)) {
      blockedRequests++;
      return route.abort("blockedbyclient");
    }
    loaded.add(file);
    const body = type.startsWith("text/") || type === "image/svg+xml"
      ? Buffer.from(files[file]) : Buffer.from(files[file], "hex");
    return route.fulfill({ contentType:type, body });
  });
  await context.routeWebSocket("**/*", socket => {
    blockedRequests++;
    return socket.close();
  });
  const page = await context.newPage();
  page.setDefaultTimeout(1100);
  page.on("pageerror", () => pageErrors++);
  page.on("dialog", dialog => { pageErrors++; return dialog.dismiss(); });
  context.on("page", popup => { blockedRequests++; return popup.close(); });
  const target = id => page.locator('css=[id="' + id + '"]');
  const start = performance.now();
  await page.goto(origin + "/" + entry.split("/").map(encodeURIComponent).join("/"), {
    waitUntil:"load", timeout:2200,
  });
  const loadMs = Math.ceil(performance.now() - start);
  const overflow = () => page.evaluate(width =>
    Math.max(0, document.documentElement.scrollWidth - width), size.width);
  let overflowPx = await overflow();
  for (const step of steps) {
    try {
      switch (step.action) {
        case "fill": await target(step.id).fill(step.value); break;
        case "click": await target(step.id).click(); break;
        case "press": await page.keyboard.press(step.key); break;
        case "waitFor": await target(step.id).waitFor({state:"visible"}); break;
        default: throw Error();
      }
      completedSteps++;
    } catch { break; }
  }
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  if (new URL(page.url()).origin !== origin) throw Error();
  overflowPx = Math.max(overflowPx, await overflow());
  const texts = [];
  for (const id of targets) texts.push(await visibleText(target(id)));
  const measurements = await measure(page);
  return { loadMs, overflowPx, completedSteps, texts, pageErrors, blockedRequests, loaded:[...loaded], ...measurements };
}

async function main() {
  const request = JSON.parse(fs.readFileSync(0, "utf8"));
  const browser = await chromium.launch({executablePath:"/usr/bin/chromium", timeout:3500});
  try {
    const reply = await run(browser, request);
    fs.writeFileSync(1, JSON.stringify(reply));
  } finally { await browser.close(); }
}

setTimeout(() => process.exit(124), 8500).unref();
main().catch(() => process.exit(125));
