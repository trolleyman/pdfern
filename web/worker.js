// One WASM instance holding one document. Handles one request at a time; the
// main thread never queues more, so stale work is never waiting here.

let blob;
let wasm;

const bytes = (ptr, len) => new Uint8Array(wasm.memory.buffer, ptr, len);
const utf8 = (ptr, len) => new TextDecoder().decode(bytes(ptr, len));
const error = () => new Error(utf8(wasm.pdf_error_ptr(), wasm.pdf_error_len()) || "Unknown error");

async function load() {
  const response = await fetch("pdfrond.wasm");
  if (!response.ok) throw new Error("pdfrond.wasm is missing - run web/build.sh");
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
  wasm = instance.exports;
  const data = new Uint8Array(await blob.arrayBuffer());
  const ptr = wasm.pdf_alloc(data.length);
  bytes(ptr, data.length).set(data);
  if (!wasm.pdf_open(ptr, data.length)) throw error();
}

const handlers = {
  async open(message) {
    blob = message.blob;
    await load();
    const sizes = new Float32Array(wasm.memory.buffer, wasm.pdf_page_sizes(), wasm.pdf_page_count() * 2).slice();
    return [{ sizes }, [sizes.buffer]];
  },

  async render({ index, scale }) {
    if (!wasm.pdf_render(index, scale)) throw error();
    const width = wasm.pdf_render_width();
    const height = wasm.pdf_render_height();
    const pixels = new Uint8ClampedArray(wasm.memory.buffer, wasm.pdf_render_ptr(), width * height * 4);
    const bitmap = await createImageBitmap(new ImageData(pixels, width, height));
    return [{ bitmap, width, height }, [bitmap]];
  },

  async text({ index }) {
    if (!wasm.pdf_text(index)) throw error();
    const boxes = new Float32Array(wasm.memory.buffer, wasm.pdf_text_boxes_ptr(), wasm.pdf_text_boxes_len()).slice();
    return [{ boxes, text: utf8(wasm.pdf_text_ptr(), wasm.pdf_text_len()) }, [boxes.buffer]];
  },
};

onmessage = async ({ data }) => {
  try {
    const [result, transfer] = await handlers[data.type](data);
    postMessage({ result }, transfer);
  } catch (e) {
    let message = e.message;
    if (e instanceof WebAssembly.RuntimeError) {
      // A trap leaves the instance in an unknown state: read the panic message, start afresh.
      message = error().message;
      wasm = null;
      if (data.type !== "open") await load().catch(() => {});
    }
    postMessage({ error: message });
  }
};
