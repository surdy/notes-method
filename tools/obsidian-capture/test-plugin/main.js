// Installed only by test_e2e.py. A ```misbehave block behaves as its first line says,
// so the tests can tell whether the capture waits for, or refuses, what it should.
const obsidian = require("obsidian");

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
  pdf: (el) => finishAfter(900, el.createDiv({ cls: "pdf-embed" })),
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
    this.registerMarkdownPostProcessor(replaceUnseen, -1000);
    this.registerMarkdownCodeBlockProcessor("misbehave", (source, el) => CASES[source.trim()](el));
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
