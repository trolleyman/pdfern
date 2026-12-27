// Builds transparent, selectable text over a page. Coordinates are in points;
// the caller scales the returned element to the current zoom.

const measure = document.createElement("canvas").getContext("2d");

export function buildTextLayer({ boxes, text }) {
  const layer = document.createElement("div");
  layer.className = "text";
  let run = null;
  let offset = 0;

  const flush = () => {
    if (!run) return;
    const span = document.createElement("span");
    span.textContent = run.text;
    const size = Math.max(run.height, 1);
    measure.font = `${size}px sans-serif`;
    const natural = measure.measureText(run.text).width;
    const stretch = natural > 0 ? (run.right - run.x) / natural : 1;
    span.style.font = `${size}px/${size}px sans-serif`;
    span.style.transform = `translate(${run.x}px, ${run.y}px) scaleX(${stretch})`;
    layer.append(span);
  };

  for (let i = 0; i < boxes.length; i += 5) {
    const [x, y, width, height, length] = boxes.subarray(i, i + 5);
    const char = text.slice(offset, (offset += length));
    if (!char) continue;
    const newLine = run && (Math.abs(y + height / 2 - (run.y + run.height / 2)) > Math.max(height, run.height) / 2 || x < run.x);
    const space = !char.trim();
    // One span for each word and the space after it, so highlights stay close to the glyphs.
    const joins = run && !newLine && Math.abs(height - run.height) < 0.5 && Math.abs(x - run.right) < height / 2 && (space || !run.space);
    if (joins) {
      run.text += char;
      run.right = Math.max(run.right, x + width);
      run.space = space;
      continue;
    }
    flush();
    if (newLine) layer.append(document.createElement("br"));
    run = { text: char, x, y, height, right: x + width, space };
  }
  flush();
  return layer;
}
