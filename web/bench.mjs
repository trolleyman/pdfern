#!/usr/bin/env node
// Measures scrolling and zooming in Chromium (Playwright) and WebKitGTK 4.1.
//
//   node web/bench.mjs [--browser chromium|webkit|both] [--shots DIR] [--on-screen] file.pdf
//
// Runs off screen by default: headless Chromium, and WebKitGTK under xvfb.
// --on-screen uses the current X11 or Wayland display instead.

import { spawn } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { basename, extname, join, normalize } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";

const MINI_BROWSER = "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/MiniBrowser";
const SIZE = { width: 1400, height: 900 };

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    browser: { type: "string", default: "both" },
    shots: { type: "string" },
    "on-screen": { type: "boolean", default: false },
  },
});
const pdfPath = positionals[0];
if (!pdfPath) {
  console.error("Usage: node web/bench.mjs [--browser chromium|webkit|both] [--shots DIR] [--on-screen] file.pdf");
  process.exit(1);
}

// Runs in the page, as source text.
async function measure() {
  const { viewer } = window.pdfrond;
  const scroller = document.getElementById("scroller");
  const frame = () => new Promise(requestAnimationFrame);
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const sharp = async (limit = 20000) => {
    const start = performance.now();
    while (viewer.state !== "sharp") {
      if (performance.now() - start > limit) return -1;
      await frame();
    }
    return performance.now() - start;
  };
  const stats = (values) => {
    const sorted = [...values].sort((a, b) => a - b);
    const at = (q) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))];
    return { median: at(0.5), p95: at(0.95), max: sorted.at(-1) };
  };

  let shift = 0;
  let shiftSupported = false;
  if (PerformanceObserver.supportedEntryTypes?.includes("layout-shift")) {
    shiftSupported = true;
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) shift += entry.value;
    }).observe({ type: "layout-shift", buffered: true });
  }

  await sharp();
  await wait(1500); // let the other workers open the document
  const idle = [];
  for (let i = 0, last = await frame(); i < 60; i++) {
    const now = await frame();
    idle.push(now - last);
    last = now;
  }
  const refresh = stats(idle).median;

  const results = []; // a list, as WebDriver does not keep the order of keys
  // Calls step(elapsed ms, frame ms) every frame and records what the user would see.
  const record = async (label, duration, step) => {
    const deltas = [];
    let blank = 0;
    let soft = 0;
    const start = await frame();
    let last = start;
    while (last - start < duration) {
      step(last - start, deltas.at(-1) ?? refresh);
      const now = await frame();
      deltas.push(now - last);
      last = now;
      if (viewer.state === "blank") blank++;
      else if (viewer.state === "soft") soft++;
    }
    const dropped = deltas.reduce((sum, d) => sum + Math.max(0, Math.round(d / refresh) - 1), 0);
    results.push({ label, ...stats(deltas), frames: deltas.length, dropped, blank, soft, sharpAfter: await sharp() });
  };
  const scrollAt = (speed) => (_, ms) => {
    scroller.scrollTop += (speed * ms) / 1000;
  };
  const wheel = (direction) => () =>
    scroller.dispatchEvent(
      new WheelEvent("wheel", { deltaY: direction * 10, ctrlKey: true, clientX: 500, clientY: 400, bubbles: true, cancelable: true }),
    );

  viewer.zoomTo(1);
  viewer.goTo(0);
  await wait(300);
  await sharp();
  await record("scroll 2,000 px/s", 4000, scrollAt(2000));
  await record("scroll 10,000 px/s", 4000, scrollAt(10000));
  await record("scroll 50,000 px/s", 4000, scrollAt(50000));
  const beforeZoom = shift;
  viewer.goTo(500);
  await wait(300);
  await sharp();
  await record("zoom in to 300%", 1100, wheel(-1));
  const zoomedIn = viewer.zoom;
  await record("scroll zoomed in", 3000, scrollAt(4000));
  await record("zoom out to 25%", 2500, wheel(1));
  const zoomedOut = viewer.zoom;
  await record("scroll zoomed out", 3000, scrollAt(4000));

  viewer.zoomTo(1);
  await wait(400);
  const jumps = [];
  for (const page of [7, 900, 333, 612, 48, 777, 250, 981, 128, 505]) {
    viewer.goTo(page);
    await frame();
    await frame();
    const more = await sharp();
    jumps.push(more < 0 ? more : more + 2 * refresh);
  }

  // WebKit masks this; webkit() below asks the browser itself instead.
  const gl = document.createElement("canvas").getContext("webgl");
  const info = gl?.getExtension("WEBGL_debug_renderer_info");
  const renderer = info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : "software (no WebGL)";
  return {
    agent: navigator.userAgent,
    renderer,
    dpr: devicePixelRatio,
    viewport: [innerWidth, innerHeight],
    refresh,
    results,
    zoomedIn,
    zoomedOut,
    jumps: stats(jumps),
    missedJumps: jumps.filter((x) => x < 0).length,
    cacheMB: viewer.cacheBytes / 1048576,
    shift: shiftSupported ? { scrolling: beforeZoom, all: shift } : null,
  };
}

function report(name, r) {
  const ms = (x) => (x < 0 ? "never" : x.toFixed(1)).padStart(9);
  const n = (x) => String(x).padStart(9);
  console.log(`\n${name}\n  ${r.agent}`);
  console.log(`  renderer: ${r.renderer}`);
  console.log(`  viewport ${r.viewport.join("x")} at ${r.dpr}x, idle frame ${r.refresh.toFixed(1)} ms, bitmap cache ${r.cacheMB.toFixed(0)} MB`);
  console.log(`  open to sharp first page: ${r.opened.toFixed(0)} ms (includes page load)`);
  console.log(`  ${"".padEnd(20)}${["median", "p95", "max", "frames", "dropped", "blank", "soft", "sharp in"].map((h) => h.padStart(9)).join("")}`);
  for (const x of r.results) {
    console.log(`  ${x.label.padEnd(20)}${ms(x.median)}${ms(x.p95)}${ms(x.max)}${n(x.frames)}${n(x.dropped)}${n(x.blank)}${n(x.soft)}${ms(x.sharpAfter)}`);
  }
  console.log(`  zoom reached ${Math.round(r.zoomedIn * 100)}% and ${Math.round(r.zoomedOut * 100)}%`);
  console.log(`  jump to page, until sharp: median ${r.jumps.median.toFixed(0)} ms, max ${r.jumps.max.toFixed(0)} ms, ${r.missedJumps} of 10 never`);
  console.log(`  layout shift: ${r.shift ? `${r.shift.scrolling.toFixed(4)} scrolling, ${r.shift.all.toFixed(4)} in all` : "not supported by this browser"}`);
}

async function serve() {
  const types = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".wasm": "application/wasm" };
  const server = createServer(async (request, response) => {
    const path = normalize(decodeURIComponent(new URL(request.url, "http://localhost").pathname));
    const file = path === "/bench.pdf" ? pdfPath : join(import.meta.dirname, path === "/" ? "index.html" : path);
    try {
      const data = await readFile(file);
      response.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" }).end(data);
    } catch {
      response.writeHead(404).end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return server;
}

const opened = `(() => { const v = window.pdfrond?.viewer; return v?.state === "sharp" ? performance.now() : 0; })()`;

async function poll(check, what) {
  for (let i = 0; i < 1500; i++) {
    const value = await check().catch(() => 0);
    if (value) return value;
    await sleep(20);
  }
  throw new Error(`Timed out waiting for ${what}`);
}

async function chromium(url) {
  let launcher;
  try {
    launcher = createRequire(import.meta.url)("playwright").chromium;
  } catch {
    throw new Error("Playwright not found: set NODE_PATH to a node_modules directory that has it");
  }
  const browser = await launcher.launch({ headless: !options["on-screen"] });
  try {
    const page = await browser.newPage({ viewport: SIZE });
    page.on("pageerror", (e) => console.error("page error:", e.message));
    await page.goto(url);
    const openedAt = await poll(() => page.evaluate(opened), "the first page");
    if (options.shots) {
      for (const colorScheme of ["light", "dark"]) {
        await page.emulateMedia({ colorScheme });
        await page.screenshot({ path: join(options.shots, `chromium-${colorScheme}.png`) });
      }
    }
    const result = await page.evaluate(measure);
    report(`Chromium ${browser.version()}`, { ...result, opened: openedAt });
  } finally {
    await browser.close();
  }
}

async function webkit(url) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const driver = ["/usr/bin/WebKitWebDriver", `--port=${port}`];
  const env = { ...process.env };
  if (!options["on-screen"]) {
    driver.unshift("xvfb-run", "-a", "-s", "-screen 0 1600x1000x24");
    delete env.WAYLAND_DISPLAY;
    env.GDK_BACKEND = "x11";
  }
  // Its own process group, so that stopping it also stops Xvfb and the browser.
  const child = spawn(driver[0], driver.slice(1), { env, detached: true, stdio: "ignore" });
  const call = async (method, path, body) => {
    const response = await fetch(`http://127.0.0.1:${port}${path}`, { method, body: body && JSON.stringify(body) });
    const { value } = await response.json();
    if (!response.ok) throw new Error(`${value.error}: ${value.message}`);
    return value;
  };
  try {
    await poll(() => call("GET", "/status").then(() => 1), "WebKitWebDriver");
    const { sessionId, capabilities } = await call("POST", "/session", {
      capabilities: { alwaysMatch: { "webkitgtk:browserOptions": { binary: MINI_BROWSER, args: ["--automation"] } } },
    });
    const session = `/session/${sessionId}`;
    const run = (script) => call("POST", `${session}/execute/sync`, { script, args: [] });
    try {
      await call("POST", `${session}/timeouts`, { script: 120000 });
      await call("POST", `${session}/window/rect`, SIZE).catch(() => {});
      await call("POST", `${session}/url`, { url: "webkit://gpu" });
      const renderer = await poll(() => run("return document.body.innerText.match(/GL_RENDERER\\s+(.*)/)?.[1]"), "webkit://gpu");
      await call("POST", `${session}/url`, { url });
      const openedAt = await poll(() => run(`return ${opened}`), "the first page");
      if (options.shots) {
        const png = await call("GET", `${session}/screenshot`);
        await writeFile(join(options.shots, "webkit.png"), Buffer.from(png, "base64"));
      }
      const result = await call("POST", `${session}/execute/async`, {
        script: `const done = arguments[0]; (${measure})().then(done, (e) => done({ error: String(e) }));`,
        args: [],
      });
      if (result.error) throw new Error(result.error);
      report(`WebKitGTK ${capabilities.browserVersion ?? ""}`, { ...result, renderer, opened: openedAt });
    } finally {
      await call("DELETE", session).catch(() => {});
    }
  } finally {
    process.kill(-child.pid);
  }
}

if (options.shots) await mkdir(options.shots, { recursive: true });
const server = await serve();
const url = `http://127.0.0.1:${server.address().port}/?file=bench.pdf`;
console.log(`${basename(pdfPath)}, ${options["on-screen"] ? "on screen" : "off screen"}`);
try {
  if (options.browser !== "webkit") await chromium(url);
  if (options.browser !== "chromium") await webkit(url);
} finally {
  server.close();
  server.closeAllConnections();
}
