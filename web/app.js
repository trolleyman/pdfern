import { Engine } from "./engine.js";
import { MAX_ZOOM, MIN_ZOOM, Viewer } from "./viewer.js";

const $ = (id) => document.getElementById(id);
const scroller = $("scroller");
const viewer = new Viewer(scroller, $("spacer"));
const pageInput = $("page");
const STEPS = [0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5, 6];
let latest = 0;
let count = 0;

async function open(blob, name) {
  const attempt = ++latest;
  $("name").textContent = `Opening ${name}...`;
  if (!count) $("message").textContent = "";
  let engine;
  try {
    engine = await Engine.open(blob);
    if (!engine.sizes.length) {
      engine.close();
      throw new Error("The document has no pages");
    }
  } catch (e) {
    if (attempt !== latest) return;
    viewer.close();
    count = 0;
    document.title = "PDFrond";
    $("name").textContent = name;
    $("message").textContent = `Could not open ${name}. ${e.message}`;
    $("empty").hidden = false;
    pageInput.value = $("count").textContent = "";
    enable(false);
    return;
  }
  if (attempt !== latest) return engine.close();
  count = engine.sizes.length / 2;
  document.title = `${name} - PDFrond`;
  $("name").textContent = $("name").title = name;
  $("empty").hidden = true;
  $("count").textContent = `of ${count}`;
  pageInput.style.width = `calc(${Math.max(4, String(count).length)}ch + 14px)`;
  enable(true);
  viewer.open(engine);
  scroller.focus({ preventScroll: true });
}

function enable(on) {
  for (const id of ["page", "zoom-out", "zoom", "zoom-in", "fit"]) $(id).disabled = !on;
}

function set(element, key, value) {
  if (element[key] !== value) element[key] = value;
}

function update() {
  if (document.activeElement !== pageInput) set(pageInput, "value", String(viewer.page + 1));
  set($("zoom"), "textContent", `${Math.round(viewer.zoom * 100)}%`);
  set($("zoom-out"), "disabled", viewer.zoom <= MIN_ZOOM);
  set($("zoom-in"), "disabled", viewer.zoom >= MAX_ZOOM);
  set($("fit"), "ariaPressed", String(viewer.fit));
}
viewer.onchange = update;

const zoomIn = () => viewer.zoomTo(STEPS.find((z) => z > viewer.zoom + 0.005) ?? MAX_ZOOM);
const zoomOut = () => viewer.zoomTo(STEPS.findLast((z) => z < viewer.zoom - 0.005) ?? MIN_ZOOM);
$("zoom-in").onclick = zoomIn;
$("zoom-out").onclick = zoomOut;
$("zoom").onclick = () => viewer.zoomTo(1);
$("fit").onclick = () => viewer.fitWidth();

scroller.addEventListener("wheel", (event) => {
  if (!event.ctrlKey && !event.metaKey) return;
  event.preventDefault();
  const lines = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 33 : 1;
  const delta = Math.max(-120, Math.min(120, event.deltaY * lines));
  const box = scroller.getBoundingClientRect();
  viewer.zoomTo(viewer.zoom * Math.exp(-delta / 600), event.clientX - box.left, event.clientY - box.top);
}, { passive: false });

pageInput.addEventListener("focus", () => pageInput.select());
pageInput.addEventListener("blur", update);
pageInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    const page = parseInt(pageInput.value, 10);
    if (page) viewer.goTo(page - 1);
    scroller.focus({ preventScroll: true });
  } else if (event.key === "Escape") {
    scroller.focus({ preventScroll: true });
  }
});

addEventListener("keydown", (event) => {
  const command = event.ctrlKey || event.metaKey;
  const action = command
    ? { "=": zoomIn, "+": zoomIn, "-": zoomOut, 0: () => viewer.zoomTo(1), o: () => $("file").click() }[event.key]
    : event.target !== pageInput && { Home: () => viewer.goTo(0), End: () => viewer.goToEnd() }[event.key];
  if (!action) return;
  event.preventDefault();
  action();
});

$("open").onclick = () => $("file").click();
$("file").onchange = () => {
  const [file] = $("file").files;
  $("file").value = "";
  if (file) open(file, file.name);
};

const hasFiles = (event) => event.dataTransfer?.types.includes("Files");
addEventListener("dragover", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  document.body.classList.add("dropping");
});
addEventListener("dragleave", (event) => {
  if (!event.relatedTarget) document.body.classList.remove("dropping");
});
addEventListener("drop", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  document.body.classList.remove("dropping");
  const [file] = event.dataTransfer.files;
  if (file) open(file, file.name);
});

// ?file=name.pdf opens a file served next to this page.
const file = new URLSearchParams(location.search).get("file");
if (file) {
  const response = await fetch(file);
  if (response.ok) open(await response.blob(), file.split("/").pop());
  else $("message").textContent = `Could not find ${file}.`;
}

window.pdfrond = { viewer, open }; // for bench.mjs
