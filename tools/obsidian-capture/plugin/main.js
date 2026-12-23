// Runs inside the throwaway vault. driver.py describes one capture in /out/turn.json
// and starts Obsidian; this makes it, writes the untouched innerHTML below /out and
// reports back in /out/result.json. /out/begun marks the point from which a problem is
// blamed on the document.
const obsidian = require("obsidian");
const fs = require("fs");
const path = require("path");

const POLL_MS = 25;
const QUIET_MS = 300;
// PDFs are laid out again about 0.2 s after they are drawn, which nothing announces.
const QUIET_PDF_MS = 1000;
const SETTLE_TIMEOUT_MS = 20000;
// Long notes take their time. The driver ends a launch after 60 s.
const SETTLE_READING_VIEW_TIMEOUT_MS = 40000;
const PDF_TIMEOUT_MS = 20000;
const INDEX_TIMEOUT_MS = 45000;
const INDEX_QUIET_MS = 1000;

// Elements that Obsidian has yet to finish. Finished diagrams and embedded searches
// can keep `node-insert-event`, so it means nothing on other elements.
const PENDING = [
  ".callout.node-insert-event",
  "code.node-insert-event",
  '[class^="bases-"].is-loading', // tables, cards and lists
  ".search-result-container.is-loading",
  ".internal-embed:not(.is-loaded)", // also marked as loaded when the target does not exist
].join();

const PDF = ".internal-embed.pdf-embed";
// The viewer draws only the pages near the visible part. Those it has begun with.
const PDF_PAGE = ".page[data-loaded]";
// Comes last in the text of a page, which is drawn after the picture.
const PDF_PAGE_END = ".textLayer > .endOfContent";
const PDF_LOADING = ".loading, .loadingIcon, .mod-page-loading";

// Sort order of a post-processor that still sees the source of a diagram.
const BEFORE_DIAGRAMS = -10000;
const READING_VIEW_HEIGHT = 10000000;
// Comes after the last section of the note.
const READING_VIEW_END =
  ":scope > .markdown-preview-view > .markdown-preview-sizer > .mod-footer";

// The source that Obsidian drew each `.mermaid` element from.
const diagramSources = new WeakMap();
// `.mermaid` elements that the note itself contains as HTML. They have no source.
const writtenAsHtml = new WeakSet();
// Code blocks that have not been seen to become a diagram, each with the parent it had.
const undrawn = new Map();

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function save(name, text) {
  const target = path.join("/out", name);
  // Written as UTF-8, it would silently become U+FFFD.
  if (!text.isWellFormed()) throw new Error("the output contains half of a surrogate pair");
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, text);
}

module.exports = class CapturePlugin extends obsidian.Plugin {
  onload() {
    this.registerMarkdownPostProcessor(watchDiagrams, BEFORE_DIAGRAMS);
    this.indexedAt = performance.now();
    for (const event of ["changed", "deleted", "resolve", "resolved"]) {
      this.registerEvent(this.app.metadataCache.on(event, () => (this.indexedAt = performance.now())));
    }
    this.app.workspace.onLayoutReady(async () => {
      let result;
      try {
        result = await this.capture(JSON.parse(fs.readFileSync("/out/turn.json", "utf8")));
      } catch (error) {
        result = { failure: String((error && error.stack) || error) };
      }
      fs.writeFileSync("/out/result.json.tmp", JSON.stringify(result));
      fs.renameSync("/out/result.json.tmp", "/out/result.json");
    });
  }

  async capture(turn) {
    // Load the async renderers up front, so that a slow load cannot look like a finished render.
    // Mermaid picks a random id prefix as it loads.
    seedRandom(turn.seed);
    await obsidian.loadMermaid();
    await Promise.all([obsidian.loadPrism(), obsidian.loadMathJax()]);
    await this.untilIndexed();
    // MarkdownRenderer ignores strictLineBreaks until the first Markdown view has been
    // made, which in normal use is long before any plugin renders something. Make one
    // that shows no note.
    await this.app.workspace.getLeaf(false).setViewState({ type: "markdown", state: { mode: "preview" } });
    const before = await this.strictLineBreaks();
    const outcome = turn.capture === "metadata" ? await this.metadata(turn) : await this.page(turn);
    if (!outcome.error) outcome.strict_line_breaks = [before, await this.strictLineBreaks()];
    return {
      outcome,
      common: {
        app: obsidian.apiVersion,
        userAgent: navigator.userAgent,
        electron: process.versions.electron,
        chrome: process.versions.chrome,
        environment: {
          render_width: turn.width,
          viewport: [window.innerWidth, window.innerHeight],
          device_pixel_ratio: window.devicePixelRatio,
          theme: window.document.body.classList.contains("theme-dark") ? "dark" : "light",
          locale: navigator.language,
          app_language: obsidian.getLanguage(),
          timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
        },
      },
    };
  }

  async page(turn) {
    const file = this.app.vault.getFileByPath(turn.document);
    if (!file) throw new Error("not in the vault");
    fs.writeFileSync("/out/begun", "");
    try {
      this.document = file;
      this.pdfs = await this.examinePdfs(file);
      const draw = turn.capture === "reading-view" ? this.readingView : this.render;
      const { html, mermaid } = await this.watched(() => draw.call(this, file, turn));
      save(turn.output, html);
      return {
        empty: !html.trim(),
        mermaid,
        // Obsidian gives the vault a new id at every start and puts it in image URLs.
        vault_id: /^app:\/\/([^/]+)\//.exec(this.app.vault.getResourcePath(file))[1],
      };
    } catch (error) {
      return { error: String(error) };
    }
  }

  // What Obsidian has indexed about each note, exactly as its public API gives it.
  // Offsets count UTF-16 code units.
  async metadata(turn) {
    const { metadataCache, vault } = this.app;
    // Notes are indexed and their links resolved one by one, and `resolved` fires after
    // each of them. So done means: every note has an entry, and no event for a while.
    while (performance.now() - this.indexedAt < INDEX_QUIET_MS) await sleep(POLL_MS);
    const errors = {};
    for (const { path: note } of vault.getMarkdownFiles()) {
      try {
        const text = serialize({
          cache: metadataCache.getCache(note),
          resolvedLinks: metadataCache.resolvedLinks[note],
          unresolvedLinks: metadataCache.unresolvedLinks[note],
        });
        save(path.join(turn.output, note.replace(/\.md$/, ".json")), text + "\n");
      } catch (error) {
        errors[note] = String(error);
      }
    }
    return { errors };
  }

  // Whether this Obsidian really has the setting.
  async strictLineBreaks() {
    const control = createDiv();
    const component = new obsidian.Component();
    await obsidian.MarkdownRenderer.render(this.app, "one\ntwo", control, "", component);
    return !control.querySelector("br");
  }

  // Links and embeds resolve through the metadata cache.
  async untilIndexed() {
    const { vault, metadataCache } = this.app;
    const { resolvedLinks, unresolvedLinks } = metadataCache;
    const unindexed = ({ path }) =>
      !metadataCache.getCache(path) || !(path in resolvedLinks) || !(path in unresolvedLinks);
    const deadline = performance.now() + INDEX_TIMEOUT_MS;
    let missing;
    while ((missing = vault.getMarkdownFiles().find(unindexed))) {
      if (performance.now() > deadline) throw new Error(`Obsidian did not index ${missing.path}`);
      await sleep(POLL_MS);
    }
  }

  async render(file, { seed, width }) {
    const source = await this.app.vault.read(file);

    // The element has to be in the document. Obsidian finishes callout icons and
    // diagrams only once they are inserted (see PENDING), and wraps diagram text to
    // the width of the element.
    const container = window.document.body.createDiv();
    container.style.cssText = `flex: none; width: ${width}px`;
    if (container.clientWidth !== width) {
      throw new Error(`the render element is ${container.clientWidth} px wide, not ${width}`);
    }
    const component = new obsidian.Component();
    component.load();
    seedRandom(seed);
    await obsidian.MarkdownRenderer.render(this.app, source, container, file.path, component);
    await obsidian.finishRenderMath();
    return settled(container, SETTLE_TIMEOUT_MS, () => this.unfinishedPdf(container));
  }

  // What to expect of each PDF that the note embeds, also through other notes: a selector
  // for what its viewer shows once it has read the file. Opening a file here first is the
  // only way to tell one that is still loading from one that cannot be opened: Obsidian
  // shows the same empty viewer for both, and no error.
  async examinePdfs(note) {
    const { metadataCache, vault } = this.app;
    const pdfs = new Map();
    const files = new Set([note]);
    for (const file of files) {
      if (file.extension === "md") {
        for (const { link } of metadataCache.getFileCache(file)?.embeds ?? []) {
          const target = embedded(metadataCache, link, file);
          if (target) files.add(target);
        }
      } else if (file.extension.toLowerCase() === "pdf") {
        const pdfjs = await obsidian.loadPdfJs();
        const loading = pdfjs.getDocument({ data: new Uint8Array(await vault.readBinary(file)) });
        const late = sleep(PDF_TIMEOUT_MS).then(() => {
          throw new Error(`could not tell within ${PDF_TIMEOUT_MS} ms whether ${file.path} can be opened`);
        });
        pdfs.set(file, await Promise.race([loading.promise, late]).then(
          ({ numPages }) => {
            if (!numPages) throw new Error(`${file.path} has no pages`);
            return `.pdf-page-input[max="${numPages}"]`;
          },
          (error) => {
            if (error.name === "PasswordException") return "input[type=password]";
            if (error.name === "InvalidPDFException") return `.pdf-page-input[max="0"]`;
            throw error;
          },
        ));
        await loading.destroy();
      }
    }
    return pdfs;
  }

  // The first embedded PDF that is not finished.
  unfinishedPdf(container) {
    const { metadataCache } = this.app;
    const fileOf = (embed) => {
      const outer = embed.parentElement.closest(".markdown-embed[src]");
      const source = outer && container.contains(outer) ? fileOf(outer) : this.document;
      return source && embedded(metadataCache, embed.getAttribute("src"), source);
    };
    return Array.from(container.querySelectorAll(PDF)).find((embed) => {
      const expected = this.pdfs.get(fileOf(embed));
      if (!expected || !embed.querySelector(expected)) return true;
      // There is nothing to draw in one that could not be opened.
      if (!embed.querySelector(`.pdf-page-input:not([max="0"])`)) return false;
      const pages = Array.from(embed.querySelectorAll(PDF_PAGE));
      return (
        !pages.length ||
        !pages.every((page) => page.querySelector(PDF_PAGE_END)) ||
        embed.querySelector(PDF_LOADING) ||
        !parseFloat(embed.style.height)
      );
    });
  }

  // The note as a person sees it, in a leaf in Reading view.
  async readingView(file, { seed }) {
    seedRandom(seed);
    const leaf = this.app.workspace.getLeaf(false);
    await leaf.setViewState({ type: "markdown", state: { file: file.path, mode: "preview" } });
    const { view } = leaf;
    if (!(view instanceof obsidian.MarkdownView) || view.file !== file || view.getMode() !== "preview") {
      throw new Error("the note did not open in Reading view");
    }
    // Only sections near the visible part are in the DOM, so make all of it visible. The
    // height is set on the element around the one that is saved.
    const pane = view.previewMode.containerEl;
    pane.style.height = `${READING_VIEW_HEIGHT}px`;
    view.onResize();
    const drawn = await settled(pane, SETTLE_READING_VIEW_TIMEOUT_MS, () =>
      !pane.querySelector(READING_VIEW_END) || this.unfinishedPdf(pane));
    const scroller = pane.querySelector(":scope > .markdown-preview-view");
    if (scroller.scrollHeight > scroller.clientHeight) {
      throw new Error(`the note is too long to show at once: ${scroller.scrollHeight} px`);
    }
    return drawn;
  }

  // Runs `draw`, and fails if anything in Obsidian fails meanwhile.
  async watched(draw) {
    const errors = [];
    const onError = (event) => errors.push(String(event.reason || event.message));
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onError);
    const drawn = await draw();
    if (errors.length) throw new Error(errors.join("; "));
    return drawn;
  }
};

// The file that `![[link]]` in the note `source` shows.
function embedded(metadataCache, link, source) {
  return metadataCache.getFirstLinkpathDest(obsidian.parseLinktext(link).path, source.path);
}

// Obsidian draws a diagram by putting a `.mermaid` element in the place of the code block,
// in one step. So the change itself says which element came from which source.
function watchDiagrams(element) {
  // No diagram has been drawn here yet, so whatever looks like one comes from the note.
  for (const written of element.querySelectorAll(".mermaid")) writtenAsHtml.add(written);
  for (const code of element.querySelectorAll("pre > code.language-mermaid")) {
    const source = code.textContent;
    const block = code.parentElement;
    undrawn.set(block, block.parentElement);
    const observer = new MutationObserver((changes) => {
      for (const { removedNodes, addedNodes } of changes) {
        if (removedNodes.length !== 1 || removedNodes[0] !== block) continue;
        if (addedNodes.length === 1 && addedNodes[0].matches?.(".mermaid")) {
          diagramSources.set(addedNodes[0], source);
          undrawn.delete(block);
        }
        observer.disconnect();
      }
    });
    observer.observe(block.parentElement, { childList: true });
  }
}

// In the order of the page, with null for an element that the note contains as HTML. That
// must never stand for a diagram whose source was missed.
function sourcesOf(container) {
  for (const [block, parent] of undrawn) {
    if (block.parentElement !== parent) throw new Error("a code block became a diagram unseen");
  }
  return Array.from(container.querySelectorAll(".mermaid"), (diagram) => {
    if (diagramSources.has(diagram)) return diagramSources.get(diagram);
    if (writtenAsHtml.has(diagram)) return null;
    throw new Error("a diagram has no known source");
  });
}

// Resolves with the HTML and the sources of its diagrams once it has stopped changing
// with nothing pending.
async function settled(container, timeout = SETTLE_TIMEOUT_MS, unfinished = () => null) {
  const deadline = performance.now() + timeout;
  let html = null;
  let since = 0;
  let pending = null;
  while (performance.now() < deadline) {
    const now = container.innerHTML;
    const quiet = container.querySelector(".pdf-embed") ? QUIET_PDF_MS : QUIET_MS;
    pending =
      unfinished() ||
      container.querySelector(PENDING) ||
      Array.from(container.querySelectorAll("img")).find((image) => !image.complete) ||
      // Obsidian gives a video no height until its size is known or it has failed.
      Array.from(container.querySelectorAll("video")).find(
        (video) => video.networkState === video.NETWORK_LOADING && video.readyState < video.HAVE_METADATA,
      );
    if (pending || now !== html) {
      html = now;
      since = performance.now();
    } else if (performance.now() - since >= quiet) {
      return { html, mermaid: sourcesOf(container) };
    }
    await sleep(POLL_MS);
  }
  const reason = pending ? `waiting for ${pending.outerHTML ? pending.outerHTML.slice(0, 200) : "the end"}` : "still changing";
  throw new Error(`not settled after ${timeout} ms, ${reason}`);
}

// Obsidian puts random ids in its output (see RANDOM_IDS in capture.py). Rather than
// edit the HTML afterwards, give every document the same random sequence. The second
// capture of a document gets a different one, which shows whether anything else depends
// on it.
function seedRandom(seed) {
  let state = seed;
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

// JSON with the keys in Obsidian's order, which for frontmatter is the order of the
// properties. JSON.stringify would turn Infinity and NaN, which YAML can
// express, into null and drop the sign of -0. Nothing may change without a trace.
function serialize(value, indent = "\n") {
  if (value === null || typeof value === "string" || typeof value === "boolean") return JSON.stringify(value);
  if (Object.is(value, -0)) return "-0";
  if (typeof value === "number") {
    return Number.isFinite(value) ? JSON.stringify(value) : JSON.stringify({ $number: String(value) });
  }
  const isArray = Array.isArray(value);
  if (!isArray && Object.prototype.toString.call(value) !== "[object Object]") {
    throw new Error(`cannot save ${Object.prototype.toString.call(value)} as JSON`);
  }
  const deeper = indent + " ";
  const items = isArray
    ? Array.from(value, (item) => serialize(item, deeper))
    : Object.keys(value).map((key) => `${JSON.stringify(key)}: ${serialize(value[key], deeper)}`);
  const [open, close] = isArray ? "[]" : "{}";
  // One line for whatever holds only plain values, such as a position.
  if (!Object.values(value).some((item) => item && typeof item === "object")) return open + items.join(", ") + close;
  return open + deeper + items.join("," + deeper) + indent + close;
}
