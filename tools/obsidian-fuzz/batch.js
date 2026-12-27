
// tools/obsidian-fuzz/look.py puts what follows at the end of a copy of the capture tool's
// plugin. With it, one launch renders many notes, a few at a time, each in an element of its
// own. That is fast, but the notes are not kept apart as capture.py does it: formulas, for
// example, remember what earlier ones defined. So nothing seen here goes into the corpus.
const CapturePlugin = module.exports;

module.exports = class extends CapturePlugin {
  async page(turn) {
    if (turn.capture !== "batch") return super.page(turn);
    const { vault } = this.app;
    const notes = {}; // what became of each
    const errors = []; // which nobody can assign to a note
    const drawing = new Set();
    // The host reads this to see that something still happens, and which notes it could be if not.
    const report = () => {
      fs.writeFileSync("/out/drawing.tmp", JSON.stringify([...drawing]));
      fs.renameSync("/out/drawing.tmp", "/out/drawing");
    };
    report();
    fs.writeFileSync("/out/begun", "");
    if (turn.metadata) {
      const { errors: unsaved } = await this.metadata({ ...turn, output: `${turn.output}/metadata` });
      errors.push(...Object.entries(unsaved).map((entry) => entry.join(": ")));
    }
    seedRandom(turn.seed);
    window.addEventListener("error", (event) => errors.push(String(event.message)));
    window.addEventListener("unhandledrejection", (event) => errors.push(String(event.reason)));
    const waiting = [...turn.documents];
    const draw = async () => {
      while (waiting.length) {
        const name = waiting.shift();
        drawing.add(name);
        report();
        notes[name] = await this.one(name, turn).catch((error) => ({ error: String(error).slice(0, 300) }));
        drawing.delete(name);
      }
    };
    await Promise.all(Array.from({ length: turn.at_once }, draw));
    report();
    const [file] = vault.getFiles();
    const vault_id = /^app:\/\/([^/]+)\//.exec(vault.getResourcePath(file))[1];
    save(`${turn.output}/batch.json`, JSON.stringify({ notes, errors: errors.slice(0, 20), errors_in_all: errors.length, vault_id }));
    return {};
  }

  async one(name, turn) {
    const file = this.app.vault.getFileByPath(name);
    if (!file) throw new Error("not in the vault");
    const source = await this.app.vault.read(file);
    const container = window.document.body.createDiv();
    container.style.cssText = `flex: none; width: ${turn.width}px`;
    const component = new obsidian.Component();
    component.load();
    // What `unfinishedPdf` needs to know about the note.
    const own = Object.assign(Object.create(this), { document: file, pdfs: new Map() });
    try {
      await obsidian.MarkdownRenderer.render(this.app, source, container, file.path, component);
      await obsidian.finishRenderMath();
      const { html, mermaid } = await settled(container, turn.settle_ms, () => own.unfinishedPdf(container));
      save(`${turn.output}/${turn.page}/${name.replace(/\.md$/, ".html")}`, html);
      return { mermaid };
    } finally {
      component.unload();
      container.remove();
    }
  }
};
