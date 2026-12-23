// Runs inside the throwaway vault. Reads /job/job.json, renders every document
// with MarkdownRenderer.render, writes the untouched innerHTML to /out/html and
// finishes by writing /out/result.json, which driver.py waits for.
const obsidian = require("obsidian");
const fs = require("fs");
const path = require("path");

const POLL_MS = 25;
const QUIET_MS = 300;
const SETTLE_TIMEOUT_MS = 20000;

// Callouts and diagram sources that Obsidian has yet to finish. Finished diagrams
// and embedded searches can keep the class, so it means nothing on other elements.
const PENDING = ".callout.node-insert-event, code.node-insert-event";

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

module.exports = class CapturePlugin extends obsidian.Plugin {
  onload() {
    this.app.workspace.onLayoutReady(async () => {
      let result;
      try {
        await this.capture(JSON.parse(fs.readFileSync("/job/job.json", "utf8")));
        result = {
          ok: true,
          app: obsidian.apiVersion,
          userAgent: navigator.userAgent,
          electron: process.versions.electron,
          chrome: process.versions.chrome,
        };
      } catch (error) {
        result = { ok: false, error: String((error && error.stack) || error) };
      }
      fs.writeFileSync("/out/result.json.tmp", JSON.stringify(result));
      fs.renameSync("/out/result.json.tmp", "/out/result.json");
    });
  }

  async capture({ documents }) {
    // Load the async renderers up front, so that no document is the unlucky first one.
    await Promise.all([obsidian.loadPrism(), obsidian.loadMathJax(), obsidian.loadMermaid()]);
    await this.untilIndexed();

    for (const document of documents) {
      const html = await this.render(document);
      if (!html.trim()) throw new Error(`${document}: rendered to nothing`);
      const target = path.join("/out/html", document.replace(/\.md$/, ".html"));
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.writeFileSync(target, html);
    }
  }

  // Links and embeds resolve through the metadata cache.
  async untilIndexed() {
    const { vault, metadataCache } = this.app;
    while (vault.getMarkdownFiles().some((file) => !metadataCache.getFileCache(file))) {
      await sleep(POLL_MS);
    }
  }

  async render(document) {
    const file = this.app.vault.getFileByPath(document);
    if (!file) throw new Error(`${document}: not in the vault`);
    const source = await this.app.vault.read(file);

    // The element has to be in the document. Obsidian finishes callout icons and
    // diagrams only once they are inserted (see PENDING).
    const container = window.document.body.createDiv();
    const component = new obsidian.Component();
    component.load();
    const errors = [];
    const onError = (event) => errors.push(String(event.reason || event.message));
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onError);
    const restoreRandom = seedRandom();
    try {
      await obsidian.MarkdownRenderer.render(this.app, source, container, document, component);
      await obsidian.finishRenderMath();
      const html = await settled(container, document);
      if (errors.length) throw new Error(`${document}: ${errors.join("; ")}`);
      return html;
    } finally {
      restoreRandom();
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onError);
      component.unload();
      container.remove();
    }
  }
};

// Resolves with the HTML once it has stayed the same for QUIET_MS with nothing pending.
async function settled(container, document) {
  const deadline = performance.now() + SETTLE_TIMEOUT_MS;
  let html = null;
  let since = 0;
  let pending = null;
  while (performance.now() < deadline) {
    const now = container.innerHTML;
    pending =
      container.querySelector(PENDING) ||
      Array.from(container.querySelectorAll("img")).find((image) => !image.complete);
    if (pending || now !== html) {
      html = now;
      since = performance.now();
    } else if (performance.now() - since >= QUIET_MS) {
      return html;
    }
    await sleep(POLL_MS);
  }
  const reason = pending ? `waiting for ${pending.outerHTML.slice(0, 200)}` : "still changing";
  throw new Error(`${document}: not settled after ${SETTLE_TIMEOUT_MS} ms, ${reason}`);
}

// Obsidian puts random ids in its output (each render gets a random footnote
// suffix). Rather than edit the HTML afterwards, give every render the same
// random sequence. Returns a function that puts the real generators back.
function seedRandom() {
  const { random } = Math;
  const { getRandomValues } = crypto;
  let state = 0x6e6f7465;
  const next = () => {
    // mulberry32
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (t ^ (t >>> 14)) >>> 0;
  };
  Math.random = () => next() / 4294967296;
  crypto.getRandomValues = (array) => {
    const bytes = new Uint8Array(array.buffer, array.byteOffset, array.byteLength);
    for (let i = 0; i < bytes.length; i++) bytes[i] = next() & 0xff;
    return array;
  };
  return () => {
    Math.random = random;
    crypto.getRandomValues = getRandomValues;
  };
}
