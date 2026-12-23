// Runs inside the throwaway vault. driver.py names one document in /out/turn.json
// and reloads the window; this renders it with MarkdownRenderer.render, writes the
// untouched innerHTML to /out/html and reports back in /out/result.json. Without a
// turn it only reports that it is running.
const obsidian = require("obsidian");
const fs = require("fs");
const path = require("path");

const POLL_MS = 25;
const QUIET_MS = 300;
// PDFs are laid out again about 0.2 s after they look finished.
const QUIET_PDF_MS = 1000;
const SETTLE_TIMEOUT_MS = 20000;

// Elements that Obsidian has yet to finish. Finished diagrams and embedded searches
// can keep `node-insert-event`, so it means nothing on other elements.
const PENDING = ".callout.node-insert-event, code.node-insert-event, .bases-table-container.is-loading";

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

module.exports = class CapturePlugin extends obsidian.Plugin {
  onload() {
    this.app.workspace.onLayoutReady(async () => {
      let result;
      try {
        result = fs.existsSync("/out/turn.json")
          ? await this.capture(JSON.parse(fs.readFileSync("/out/turn.json", "utf8")))
          : { ok: true };
      } catch (error) {
        result = { ok: false, error: String((error && error.stack) || error) };
      }
      fs.writeFileSync("/out/result.json.tmp", JSON.stringify(result));
      fs.renameSync("/out/result.json.tmp", "/out/result.json");
    });
  }

  async capture({ document, width }) {
    // Load the async renderers up front, so that a slow load cannot look like a finished render.
    await Promise.all([obsidian.loadPrism(), obsidian.loadMathJax(), obsidian.loadMermaid()]);
    await this.untilIndexed();
    const html = await this.render(document, width);
    const target = path.join("/out/html", document.replace(/\.md$/, ".html"));
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, html);
    return {
      ok: true,
      empty: !html.trim(),
      app: obsidian.apiVersion,
      userAgent: navigator.userAgent,
      electron: process.versions.electron,
      chrome: process.versions.chrome,
      environment: {
        render_width: width,
        viewport: [window.innerWidth, window.innerHeight],
        device_pixel_ratio: window.devicePixelRatio,
        theme: window.document.body.classList.contains("theme-dark") ? "dark" : "light",
        locale: navigator.language,
        app_language: obsidian.getLanguage(),
        timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      },
    };
  }

  // Links and embeds resolve through the metadata cache.
  async untilIndexed() {
    const { vault, metadataCache } = this.app;
    while (vault.getMarkdownFiles().some((file) => !metadataCache.getFileCache(file))) {
      await sleep(POLL_MS);
    }
  }

  async render(document, width) {
    const file = this.app.vault.getFileByPath(document);
    if (!file) throw new Error(`${document}: not in the vault`);
    const source = await this.app.vault.read(file);

    // The element has to be in the document. Obsidian finishes callout icons and
    // diagrams only once they are inserted (see PENDING), and wraps diagram text to
    // the width of the element.
    const container = window.document.body.createDiv();
    container.style.cssText = `flex: none; width: ${width}px`;
    if (container.clientWidth !== width) {
      throw new Error(`${document}: the render element is ${container.clientWidth} px wide, not ${width}`);
    }
    const component = new obsidian.Component();
    component.load();
    const errors = [];
    const onError = (event) => errors.push(String(event.reason || event.message));
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onError);
    seedRandom();
    await obsidian.MarkdownRenderer.render(this.app, source, container, document, component);
    await obsidian.finishRenderMath();
    const html = await settled(container, document);
    if (errors.length) throw new Error(`${document}: ${errors.join("; ")}`);
    return html;
  }
};

// Resolves with the HTML once it has stopped changing with nothing pending.
async function settled(container, document) {
  const deadline = performance.now() + SETTLE_TIMEOUT_MS;
  let html = null;
  let since = 0;
  let pending = null;
  while (performance.now() < deadline) {
    const now = container.innerHTML;
    const quiet = container.querySelector(".pdf-embed") ? QUIET_PDF_MS : QUIET_MS;
    pending =
      container.querySelector(PENDING) ||
      Array.from(container.querySelectorAll("img")).find((image) => !image.complete);
    if (pending || now !== html) {
      html = now;
      since = performance.now();
    } else if (performance.now() - since >= quiet) {
      return html;
    }
    await sleep(POLL_MS);
  }
  const reason = pending ? `waiting for ${pending.outerHTML.slice(0, 200)}` : "still changing";
  throw new Error(`${document}: not settled after ${SETTLE_TIMEOUT_MS} ms, ${reason}`);
}

// Obsidian puts random ids in its output (each render gets a random footnote
// suffix). Rather than edit the HTML afterwards, give every document the same
// random sequence. The next reload brings the real generators back.
function seedRandom() {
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
}
