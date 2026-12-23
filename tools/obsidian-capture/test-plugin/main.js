// Installed only by test_e2e.py. A ```misbehave block behaves as its first line says,
// so the tests can tell whether the capture waits for, or refuses, what it should.
const obsidian = require("obsidian");
const fs = require("fs");

// The time each case takes is just inside what the capture promises to wait for.
const CASES = {
  // Nothing says that more is to come. Needs all of the quiet window.
  quiet: (el) => finishAfter(250, el),
  // Quiet for longer than the window, but visibly unfinished.
  marked: (el) => {
    const callout = el.createDiv({ cls: "callout node-insert-event" });
    finishAfter(900, el, () => callout.removeClass("node-insert-event"));
  },
  image: (el) => {
    let complete = false;
    Object.defineProperty(el.createEl("img"), "complete", { get: () => complete });
    finishAfter(900, el, () => (complete = true));
  },
  video: (el) => {
    let loaded = false;
    Object.defineProperties(el.createEl("video"), {
      networkState: { get: () => (loaded ? HTMLMediaElement.NETWORK_IDLE : HTMLMediaElement.NETWORK_LOADING) },
      readyState: { get: () => (loaded ? HTMLMediaElement.HAVE_METADATA : HTMLMediaElement.HAVE_NOTHING) },
    });
    finishAfter(900, el, () => (loaded = true));
  },
  search: (el) => loading(el, "search-result-container"),
  cards: (el) => loading(el, "bases-cards-container"),
  pdf: (el) => finishAfter(900, el.createDiv({ cls: "pdf-embed" })),
  page: (el) => {
    const page = el.createDiv({ cls: "pdf-embed" }).createDiv({ cls: "page loadingIcon" });
    finishAfter(1900, el, () => page.removeClass("loadingIcon"));
  },
  embed: (el) => {
    const embed = el.createDiv({ cls: "internal-embed" });
    finishAfter(900, el, () => embed.addClass("is-loaded"));
  },
  // Never quiet, and takes longer than any single window.
  steps: (el) => {
    let step = 0;
    const timer = setInterval(() => {
      el.createSpan({ text: `step ${++step} ` });
      if (step === 8) clearInterval(timer);
    }, 200);
  },
  endless: (el) => setInterval(() => el.createSpan({ text: "." }), 100),
  random: (el) => el.createSpan({ text: String(Math.random()) }),
  clock: (el) => el.createSpan({ text: String(Date.now()) }),
  error: () => setTimeout(() => { throw new Error("misbehaved"); }),
  surrogate: (el) => el.createSpan({ text: "\ud83d" }),
  // See pretendToIndexLate.
  unindexed: () => {},
  changing: () => {},
  crash: () => process.crash(),
  // Looks like a diagram, but Obsidian has not drawn it and it is not in the note.
  stray: (el) => el.createDiv({ cls: "mermaid", text: "stray" }),
};

// A ```mermaid block that says only this becomes a diagram in another way than usual.
function replaceUnseen(element) {
  for (const code of element.querySelectorAll("pre > code.language-mermaid")) {
    if (code.textContent.trim() !== "unseen") continue;
    code.parentElement.after(createDiv({ cls: "mermaid" }));
    code.parentElement.remove();
  }
}

function loading(el, name) {
  const results = el.createDiv({ cls: `${name} is-loading node-insert-event` });
  finishAfter(900, el, () => results.removeClass("is-loading"));
}

// Obsidian reads a PDF with a request of this kind.
function delayPdfFiles(ms) {
  const { open, send } = XMLHttpRequest.prototype;
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    this.isPdf = /\.pdf(\?|$)/.test(url);
    return open.call(this, method, url, ...rest);
  };
  XMLHttpRequest.prototype.send = function (body) {
    setTimeout(() => send.call(this, body), this.isPdf ? ms : 0);
  };
}

// pdf.js draws with a worker, which it asks for one thing after the other.
function delayPdfWorker(action, ms) {
  const { postMessage } = Worker.prototype;
  Worker.prototype.postMessage = function (message, ...rest) {
    setTimeout(() => postMessage.call(this, message, ...rest), message?.action === action ? ms : 0);
  };
}

function finishAfter(ms, el, also) {
  const status = el.createSpan({ text: "unfinished" });
  setTimeout(() => {
    if (also) also();
    status.setText("finished");
  }, ms);
}

module.exports = class Misbehave extends obsidian.Plugin {
  onload() {
    this.pretendToIndexLate();
    this.delayPdfs();
    this.registerMarkdownPostProcessor(replaceUnseen, -1000);
    this.registerMarkdownCodeBlockProcessor("misbehave", (source, el) => CASES[source.trim()](el));
  }

  // In a vault with slow-file.md, delay one step of showing a PDF, which one depends on the
  // note. Longer than the capture waits for what shows no sign of being unfinished.
  delayPdfs() {
    if (!this.app.vault.getFileByPath("slow-file.md")) return;
    const { document } = JSON.parse(fs.readFileSync("/out/turn.json", "utf8"));
    if (document === "slow-pages.md") delayPdfWorker("GetPage", 2500);
    else if (document === "slow-text.md") delayPdfWorker("GetTextContent", 2500);
    else delayPdfFiles(2500);
  }

  // In a vault with unindexed.md, the links of that note go missing for 5 s and nothing
  // announces their return. In a vault with changing.md, Obsidian keeps announcing changes
  // for 4 s, and has only an unfinished entry until then.
  pretendToIndexLate() {
    const { metadataCache, vault } = this.app;
    if (vault.getFileByPath("unindexed.md")) {
      const { resolvedLinks } = metadataCache;
      const links = resolvedLinks["unindexed.md"] || {};
      delete resolvedLinks["unindexed.md"];
      setTimeout(() => (resolvedLinks["unindexed.md"] = links), 5000);
    }
    const changing = vault.getFileByPath("changing.md");
    if (changing) {
      const getCache = metadataCache.getCache.bind(metadataCache);
      let left = 8;
      metadataCache.getCache = (path) => (path === "changing.md" && left ? { unfinished: true } : getCache(path));
      const timer = setInterval(() => {
        metadataCache.trigger("resolve", changing);
        if (--left === 0) clearInterval(timer);
      }, 500);
    }
  }
};
