// The scrolling page list. Every page's place is known from the start; only
// pages near the viewport have elements, and bitmaps live in an LRU cache.
//
// All work happens in one requestAnimationFrame callback, `#frame`. Render
// requests are chosen there from what is visible at that moment, one for each
// idle worker, so there is no queue that could go stale.

import { buildTextLayer } from "./text-layer.js";

const PAD = 16; // around the document, CSS px
const GAP = 12; // between pages
const MARGIN = 0.75; // viewports kept ready above and below
const LOOKAHEAD_MS = 100; // of further movement to prepare for, at most MAX_LOOKAHEAD viewports
const MAX_LOOKAHEAD = 3;
const CACHE_BYTES = 256 * 1024 * 1024;
const MAX_PAGE_PIXELS = 16 * 1024 * 1024;
const MAX_SIDE = 8192;
const TEXT_PAGES = 32;
const SETTLE_MS = 140;
const PREVIEW = 0.35; // resolution of the first pass while moving fast
export const CSS_PER_POINT = 96 / 72;
export const MIN_ZOOM = 0.1;
export const MAX_ZOOM = 6;

const clamp = (x, low, high) => Math.min(Math.max(x, low), high);

export class Viewer {
  // Browsers limit element heights (about 17 to 33 million px) and lose
  // sub-pixel precision long before that, so taller documents are mapped.
  maxHeight = 4e6;
  cacheBytes = 0; // held or reserved by requests in flight
  onchange = () => {};

  #scroller;
  #spacer;
  #engine = null;
  #count = 0;
  #sizes;
  #heights;
  #tops;
  #total = 0;
  #real = 0;
  #width = 0;
  #widest = 1;
  #zoom = 1;
  #fit = false;

  #base = 0; // document y = scrollTop + #base
  #y = 0; // document y of the viewport top
  #lastReal = 0;
  #viewWidth = 0;
  #viewHeight = 0;
  #dpr = 1;

  #mounted = new Map(); // index -> { element, canvas, text, textScale }
  #visibleSince = new Map(); // index -> frame number
  #cache = new Map(); // index -> { canvas, scale, bytes }, oldest first
  #busy = new Set(); // pages being rendered
  #arrived = [];
  #texts = new Map(); // index -> null while loading, then worker result, then element
  #failed = new Map(); // index -> message

  #scheduled = false;
  #frameNumber = 0;
  #settleTimer = 0;
  #lastMove = -Infinity;
  #lastZoom = -Infinity;
  #lastFrameTime = 0;
  #velocity = 0; // px/ms, negative when moving up
  #anchor = null;
  #target = null; // page last asked for by number, while still there

  constructor(scroller, spacer) {
    this.#scroller = scroller;
    this.#spacer = spacer;
    scroller.addEventListener("scroll", () => this.#schedule(), { passive: true });
    new ResizeObserver(() => this.#resize()).observe(scroller);
  }

  open(engine) {
    this.close();
    this.#engine = engine;
    this.#count = engine.sizes.length / 2;
    this.#sizes = engine.sizes.map((x) => (x >= 1 && x < 1e6 ? x : 612));
    this.#heights = new Float64Array(this.#count);
    this.#tops = new Float64Array(this.#count + 1);
    this.#widest = 1;
    for (let i = 0; i < this.#count; i++) this.#widest = Math.max(this.#widest, this.#sizes[i * 2]);
    engine.onidle = () => this.#schedule();
    this.#fit = false;
    this.#measure();
    this.#layout(Math.min(1, this.#fitZoom()));
    this.#scroller.scrollLeft = (this.#width - this.#viewWidth) / 2;
    this.#scrollTo(0);
    this.#schedule();
  }

  close() {
    this.#engine?.close();
    this.#engine = null;
    for (const index of [...this.#cache.keys()]) this.#drop(index);
    for (const { bitmap } of this.#arrived) bitmap.close();
    this.#arrived = [];
    this.#busy.clear();
    this.#mounted.clear();
    this.#visibleSince.clear();
    this.#texts.clear();
    this.#failed.clear();
    this.#spacer.replaceChildren();
    this.cacheBytes = 0;
    this.#anchor = this.#target = null;
    this.#count = this.#total = 0;
  }

  get zoom() {
    return this.#zoom;
  }

  get fit() {
    return this.#fit;
  }

  // The page filling most of the viewport, from 0.
  get page() {
    if (this.#target?.y === this.#y) return this.#target.index;
    const [first, last] = this.#range(0);
    let best = first;
    let most = 0;
    for (let i = first; i <= last; i++) {
      const top = Math.max(this.#tops[i], this.#y);
      const shown = Math.min(this.#tops[i] + this.#heights[i], this.#y + this.#viewHeight) - top;
      if (shown > most + 1) [best, most] = [i, shown];
    }
    return best;
  }

  // "blank", "soft" or "sharp": the worst state of any page on screen.
  get state() {
    if (!this.#count) return "blank";
    let state = "sharp";
    const quality = this.#quality();
    const [first, last] = this.#range(0);
    for (let i = first; i <= last; i++) {
      const cached = this.#cache.get(i);
      if (this.#failed.has(i)) continue; // as good as it gets
      if (!cached) return "blank";
      if (cached.scale !== this.#scaleOf(i, quality)) state = "soft";
    }
    return state;
  }

  goTo(index) {
    if (!this.#count) return;
    index = clamp(index, 0, this.#count - 1);
    this.#scrollTo(this.#tops[index] - (index ? GAP : PAD));
    this.#target = { index, y: this.#y };
    this.#schedule();
  }

  goToEnd() {
    this.#scrollTo(Infinity);
    this.#schedule();
  }

  // Zooms keeping the given point of the scroller (default its centre) still.
  zoomTo(zoom, x = this.#viewWidth / 2, y = this.#viewHeight / 2) {
    if (!this.#count) return;
    this.#fit = false;
    this.#zoomAround(clamp(zoom, MIN_ZOOM, MAX_ZOOM), x, y);
  }

  fitWidth() {
    if (!this.#count) return;
    this.#zoomAround(this.#fitZoom(), this.#viewWidth / 2, 0);
    this.#fit = true;
    this.#schedule();
  }

  #zoomAround(zoom, x, y) {
    const now = performance.now();
    // Hold one document point through a whole gesture, so rounding does not add up to drift.
    if (!this.#anchor || this.#anchor.x !== x || this.#anchor.y !== y || now - this.#lastZoom > SETTLE_MS) {
      this.#syncScroll();
      const docY = this.#y + y;
      const index = this.#at(docY);
      const width = this.#pageWidth(index);
      this.#anchor = {
        x,
        y,
        index,
        across: (this.#scroller.scrollLeft + x - (this.#width - width) / 2) / width,
        // Points in a gap keep their distance to the page, since gaps do not scale.
        down: Math.min((docY - this.#tops[index]) / this.#heights[index], 1),
        extra: Math.max(docY - this.#tops[index] - this.#heights[index], 0),
      };
    }
    this.#lastZoom = now;
    this.#anchor.zoom = zoom;
    this.#zoom = zoom;
    this.#schedule();
  }

  #resize() {
    if (!this.#count) return;
    const index = this.#at(this.#y);
    const down = (this.#y - this.#tops[index]) / this.#heights[index];
    this.#measure();
    this.#layout(this.#fit ? this.#fitZoom() : this.#zoom);
    this.#scrollTo(this.#tops[index] + down * this.#heights[index]);
    // Runs before paint, so draw now rather than show one stale frame.
    this.#frame();
  }

  #measure() {
    this.#viewWidth = this.#scroller.clientWidth;
    this.#viewHeight = this.#scroller.clientHeight;
    this.#dpr = window.devicePixelRatio || 1;
  }

  #fitZoom() {
    return clamp((this.#viewWidth - PAD * 2) / (this.#widest * CSS_PER_POINT), MIN_ZOOM, MAX_ZOOM);
  }

  #snap(x) {
    return Math.round(x * this.#dpr) / this.#dpr;
  }

  #pageWidth(index) {
    return this.#snap(this.#sizes[index * 2] * this.#zoom * CSS_PER_POINT);
  }

  #layout(zoom) {
    this.#zoom = zoom;
    let y = PAD;
    for (let i = 0; i < this.#count; i++) {
      this.#tops[i] = y;
      this.#heights[i] = this.#snap(this.#sizes[i * 2 + 1] * zoom * CSS_PER_POINT);
      y += this.#heights[i] + GAP;
    }
    this.#total = this.#tops[this.#count] = y - GAP + PAD;
    this.#real = Math.min(this.#total, this.maxHeight);
    this.#width = Math.max(this.#viewWidth, Math.ceil(this.#widest * zoom * CSS_PER_POINT) + PAD * 2);
    this.#spacer.style.width = `${this.#width}px`;
    this.#spacer.style.height = `${this.#real}px`;
    for (const [index, page] of this.#mounted) this.#place(index, page);
  }

  // Last page whose top is at or above y.
  #at(y) {
    let low = 0;
    let high = this.#count - 1;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      if (this.#tops[middle] <= y) low = middle;
      else high = middle - 1;
    }
    return low;
  }

  #range(above, below = above) {
    return [this.#at(this.#y - above * this.#viewHeight), this.#at(this.#y + (1 + below) * this.#viewHeight)];
  }

  // Mapping between scrollTop and document y. Scrolling is 1:1 from wherever
  // the last mapping put us; this decides where that is. Both ends of the
  // document are 1:1 too, so they can always be reached.
  #map(value, from, to) {
    const end = Math.min(this.maxHeight / 8, from / 2);
    if (value <= end) return value;
    if (value >= from - end) return to - (from - value);
    return end + ((value - end) * (to - 2 * end)) / (from - 2 * end);
  }

  #scrollTo(y) {
    const range = Math.max(0, this.#total - this.#viewHeight);
    const realRange = Math.max(0, this.#real - this.#viewHeight);
    this.#y = clamp(y, 0, range);
    const real = this.#total > this.#real ? Math.round(this.#map(this.#y, range, realRange)) : this.#y;
    this.#scroller.scrollTop = real;
    this.#lastReal = this.#scroller.scrollTop;
    const base = this.#total > this.#real ? this.#y - this.#lastReal : 0;
    if (!base) this.#y = this.#lastReal; // the browser may have rounded
    if (base !== this.#base) {
      this.#base = base;
      for (const [index, page] of this.#mounted) this.#place(index, page);
    }
  }

  // Reads the scroll position after the user or browser moved it.
  #syncScroll() {
    const real = this.#scroller.scrollTop;
    const moved = real - this.#lastReal;
    if (this.#total > this.#real) {
      const range = this.#total - this.#viewHeight;
      const realRange = this.#real - this.#viewHeight;
      if (Math.abs(moved) > this.#viewHeight * 2) {
        this.#scrollTo(this.#map(real, realRange, range)); // scrollbar drag
      } else {
        const y = real + this.#base;
        const settled = performance.now() - this.#lastMove > SETTLE_MS;
        const atEdge = real < this.#viewHeight || real > realRange - this.#viewHeight;
        if (y < 0 || y > range || ((settled || atEdge) && Math.abs(this.#map(y, range, realRange) - real) > 1)) {
          this.#scrollTo(y);
        } else {
          this.#y = y;
          this.#lastReal = real;
        }
      }
    } else {
      this.#y = this.#lastReal = real;
    }
    return moved;
  }

  #schedule() {
    if (this.#scheduled) return;
    this.#scheduled = true;
    requestAnimationFrame(() => {
      this.#scheduled = false;
      this.#frame();
    });
  }

  #frame() {
    if (!this.#count) return;
    const now = performance.now();
    this.#frameNumber++;

    if (this.#anchor?.zoom) {
      const { x, y, index, across, down, extra, zoom } = this.#anchor;
      this.#anchor.zoom = 0;
      this.#layout(zoom);
      this.#scrollTo(this.#tops[index] + down * this.#heights[index] + extra - y);
      const width = this.#pageWidth(index);
      this.#scroller.scrollLeft = (this.#width - width) / 2 + across * width - x;
      this.#velocity = 0;
    } else {
      const moved = this.#syncScroll();
      if (moved) this.#lastMove = now;
      this.#velocity = moved / Math.max(now - this.#lastFrameTime, 8);
    }
    this.#lastFrameTime = now;
    const zooming = now - this.#lastZoom < SETTLE_MS;
    const moving = now - this.#lastMove < SETTLE_MS;

    this.#spacer.classList.toggle("zooming", zooming);
    this.#mountPages();
    this.#showArrived();
    this.#request(zooming, moving);
    if (!moving && !zooming) this.#showText();
    this.onchange();

    clearTimeout(this.#settleTimer);
    if (moving || zooming) this.#settleTimer = setTimeout(() => this.#schedule(), SETTLE_MS + 10);
  }

  #mountPages() {
    const ahead = clamp((this.#velocity * LOOKAHEAD_MS) / this.#viewHeight, -MAX_LOOKAHEAD, MAX_LOOKAHEAD);
    const [first, last] = this.#range(Math.max(MARGIN, -ahead), Math.max(MARGIN, ahead));
    const selection = getSelection();
    for (const [index, page] of this.#mounted) {
      if (index >= first && index <= last) continue;
      // Removing an end of the selection would lose it.
      if (!selection.isCollapsed && (page.element.contains(selection.anchorNode) || page.element.contains(selection.focusNode))) continue;
      page.element.remove();
      this.#mounted.delete(index);
    }
    for (let i = first; i <= last; i++) {
      if (this.#mounted.has(i)) continue;
      const page = { element: document.createElement("div"), canvas: null, text: null };
      page.element.className = "page";
      page.element.dataset.index = i;
      this.#place(i, page);
      // Keep document order, which selection follows.
      let next = null;
      for (const child of this.#spacer.children) {
        if (child.dataset.index > i) {
          next = child;
          break;
        }
      }
      this.#spacer.insertBefore(page.element, next);
      this.#mounted.set(i, page);
      this.#attach(i);
    }
    const [firstVisible, lastVisible] = this.#range(0);
    for (const index of this.#visibleSince.keys()) {
      if (index < firstVisible || index > lastVisible) this.#visibleSince.delete(index);
    }
    for (let i = firstVisible; i <= lastVisible; i++) {
      if (!this.#visibleSince.has(i)) this.#visibleSince.set(i, this.#frameNumber);
    }
  }

  // Transforms rather than top/left: moving pages costs no layout.
  #place(index, page) {
    const width = this.#pageWidth(index);
    const x = this.#snap((this.#width - width) / 2);
    const { style } = page.element;
    style.transform = `translate(${x}px, ${this.#tops[index] - this.#base}px)`;
    style.width = `${width}px`;
    style.height = `${this.#heights[index]}px`;
    if (page.canvas) this.#sizeCanvas(index, page.canvas);
    if (page.text) this.#scaleText(page.text);
  }

  #sizeCanvas(index, canvas) {
    const cached = this.#cache.get(index);
    const exact = cached.scale === this.#zoom * CSS_PER_POINT * this.#dpr;
    canvas.style.width = exact ? `${cached.width / this.#dpr}px` : "100%";
    canvas.style.height = exact ? `${cached.height / this.#dpr}px` : "100%";
  }

  #scaleText(text) {
    text.style.transform = `scale(${this.#zoom * CSS_PER_POINT})`;
  }

  // Puts what we have for a page (bitmap, text, error) into its element.
  #attach(index) {
    const page = this.#mounted.get(index);
    if (!page) return;
    const cached = this.#cache.get(index);
    if (cached) {
      this.#sizeCanvas(index, cached.canvas);
      if (page.canvas !== cached.canvas) page.element.prepend(cached.canvas);
      page.canvas = cached.canvas;
    }
    const text = this.#texts.get(index);
    if (text instanceof Element && page.text !== text) {
      this.#scaleText(text);
      page.element.append(text);
      page.text = text;
    }
    if (this.#failed.has(index) && !cached && !page.element.querySelector(".failed")) {
      const note = document.createElement("div");
      note.className = "failed";
      note.textContent = "This page could not be drawn";
      note.title = this.#failed.get(index);
      page.element.append(note);
    }
  }

  // Output pixels per point for a page, within canvas and memory limits.
  #scaleOf(index, quality) {
    const width = this.#sizes[index * 2];
    const height = this.#sizes[index * 2 + 1];
    return Math.min(
      this.#zoom * CSS_PER_POINT * this.#dpr * quality,
      MAX_SIDE / Math.max(width, height),
      Math.sqrt(MAX_PAGE_PIXELS / (width * height)),
    );
  }

  #bytesOf(index, scale) {
    return Math.ceil(this.#sizes[index * 2] * scale) * Math.ceil(this.#sizes[index * 2 + 1] * scale) * 4;
  }

  // Below 1 when the visible pages alone would take over half the cache. In
  // coarse steps, so that scrolling does not keep changing it.
  #quality() {
    let bytes = 0;
    const [first, last] = this.#range(0);
    for (let i = first; i <= last; i++) bytes += this.#bytesOf(i, this.#scaleOf(i, 1));
    const quality = Math.min(1, Math.sqrt(CACHE_BYTES / 2 / bytes));
    return 2 ** (Math.floor(Math.log2(quality) * 2) / 2);
  }

  #request(zooming, moving) {
    const engine = this.#engine;
    if (!engine.hasIdle) return;
    const quality = this.#quality();
    const fast = moving && Math.abs(this.#velocity) * 1000 > this.#viewHeight * 4;
    const centre = this.#y + this.#viewHeight / 2;
    const distance = (i) => Math.abs(this.#tops[i] + this.#heights[i] / 2 - centre);

    const visible = [...this.#visibleSince.keys()].sort(
      (a, b) => this.#visibleSince.get(b) - this.#visibleSince.get(a) || distance(a) - distance(b),
    );
    const near = [...this.#mounted.keys()].filter((i) => !this.#visibleSince.has(i)).sort((a, b) => distance(a) - distance(b));
    const sharp = (i) => [i, this.#scaleOf(i, quality)];
    const quick = (i) => [i, this.#scaleOf(i, quality) * PREVIEW];
    const missing = (i) => !this.#cache.has(i);
    let jobs;
    if (zooming) jobs = visible.filter(missing).map(quick);
    else if (fast) jobs = [...visible, ...near].filter(missing).map(quick);
    else jobs = [...visible.filter(missing), ...visible, ...near].map(sharp);
    for (const [index, scale] of jobs) {
      if (!engine.hasIdle) return;
      if (this.#busy.has(index) || this.#failed.has(index) || this.#cache.get(index)?.scale === scale) continue;
      if (this.#reserve(this.#bytesOf(index, scale))) this.#render(index, scale);
    }
    if (zooming || moving) return;
    for (const index of visible) {
      if (!engine.hasIdle) return;
      if (!this.#texts.has(index)) this.#loadText(index);
    }
  }

  // Makes room in the cache, oldest first, never taking a page on screen.
  #reserve(bytes) {
    for (const index of [...this.#cache.keys()]) {
      if (this.cacheBytes + bytes <= CACHE_BYTES) break;
      if (!this.#visibleSince.has(index)) this.#drop(index);
    }
    if (this.cacheBytes + bytes > CACHE_BYTES) return false;
    this.cacheBytes += bytes;
    return true;
  }

  #drop(index) {
    const cached = this.#cache.get(index);
    if (!cached) return;
    cached.canvas.getContext("bitmaprenderer").transferFromImageBitmap(null);
    cached.canvas.remove();
    this.#cache.delete(index);
    this.cacheBytes -= cached.bytes;
    const page = this.#mounted.get(index);
    if (page) page.canvas = null;
  }

  async #render(index, scale) {
    const engine = this.#engine;
    const reserved = this.#bytesOf(index, scale);
    this.#busy.add(index);
    let result;
    try {
      result = await engine.run({ type: "render", index, scale });
    } catch (e) {
      if (engine !== this.#engine) return;
      this.cacheBytes -= reserved;
      this.#busy.delete(index);
      this.#failed.set(index, e.message);
      this.#attach(index);
      return;
    }
    if (engine !== this.#engine) return result.bitmap.close();
    this.cacheBytes += result.width * result.height * 4 - reserved;
    this.#arrived.push({ index, scale, ...result });
    this.#schedule();
  }

  // At most two bitmaps a frame, so a burst of results does not cost a frame.
  #showArrived() {
    const order = (a) => (this.#visibleSince.has(a.index) ? 0 : 1);
    this.#arrived.sort((a, b) => order(a) - order(b));
    for (const { index, scale, bitmap, width, height } of this.#arrived.splice(0, 2)) {
      this.#busy.delete(index);
      const old = this.#cache.get(index);
      const canvas = old?.canvas ?? document.createElement("canvas");
      if (old) this.cacheBytes -= old.bytes;
      canvas.width = width;
      canvas.height = height;
      canvas.getContext("bitmaprenderer").transferFromImageBitmap(bitmap);
      this.#cache.delete(index);
      this.#cache.set(index, { canvas, scale, width, height, bytes: width * height * 4 });
      this.#attach(index);
    }
    for (const index of this.#visibleSince.keys()) {
      const cached = this.#cache.get(index);
      if (!cached) continue;
      this.#cache.delete(index);
      this.#cache.set(index, cached);
    }
    if (this.#arrived.length) this.#schedule();
  }

  async #loadText(index) {
    const engine = this.#engine;
    this.#texts.set(index, null);
    const result = await engine.run({ type: "text", index }).catch(() => null);
    if (engine !== this.#engine || !result) return;
    for (const key of this.#texts.keys()) {
      if (this.#texts.size <= TEXT_PAGES) break;
      if (!this.#mounted.has(key)) this.#texts.delete(key);
    }
    this.#texts.set(index, result);
    this.#schedule();
  }

  // Building spans is the most expensive main thread work, so only when still.
  #showText() {
    for (const index of this.#visibleSince.keys()) {
      const text = this.#texts.get(index);
      if (!text || this.#mounted.get(index).text) continue;
      if (!(text instanceof Element)) this.#texts.set(index, buildTextLayer(text));
      this.#attach(index);
    }
  }
}
