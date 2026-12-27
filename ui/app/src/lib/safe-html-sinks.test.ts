import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const SOURCE = join(import.meta.dirname, '..');

function sources(): { file: string; text: string }[] {
	return readdirSync(SOURCE, { recursive: true, encoding: 'utf8' })
		.filter((file) => /\.(svelte|ts|js)$/.test(file) && !/\.test\.ts$/.test(file))
		.map((file) => ({
			file: file.replaceAll('\\', '/'),
			text: readFileSync(join(SOURCE, file), 'utf8')
		}));
}

describe('HTML in the page', () => {
	it('is set only where the filter ran just before', () => {
		const sinks =
			/\{@html\s[^}]*\}|\.(?:innerHTML|outerHTML|srcdoc)\s*\+?=(?!=).*|\b(?:insertAdjacentHTML|setHTMLUnsafe|createContextualFragment|document\.write(?:ln)?|dangerouslySetInnerHTML)\b.*/g;
		const found = sources().flatMap(({ file, text }) =>
			[...text.matchAll(sinks)].map(([sink]) => `${file}: ${sink}`)
		);

		// Each of these takes a string of `safe-html.ts`, or a constant.
		expect(found.sort()).toEqual([
			// Icons written in the component.
			'lib/components/RightDock.svelte: {@html TAB_ICONS[tab.id]}',
			// `html` is `chatHtml(…)`.
			'lib/components/agent/ChatMessage.svelte: {@html html}',
			'lib/editor/code-highlighting.ts: .innerHTML = codeHtml(await highlightCodeToHtml(code, language));'
		]);
	});

	it('is filtered as the last step', () => {
		const read = (file: string) => readFileSync(join(SOURCE, file), 'utf8').replace(/\s+/g, ' ');

		// The only one that gets the marks of tasks, and `showNote` puts the note into the page itself.
		expect(
			sources().flatMap(({ file, text }) => (/\bgetNoteHtml\(/.test(text) ? [file] : [])).sort()
		).toEqual(['lib/api/notes.ts', 'lib/components/NoteViewer.svelte']);
		expect(read('lib/components/NoteViewer.svelte')).toContain(
			'showNote(element, { html: shownHtml, source, taskKey })'
		);
		expect(read('lib/components/agent/ChatMessage.svelte')).toContain(
			"let html = $derived(isAgent && item.text ? chatHtml(renderMarkdown(item.text)) : '');"
		);
		expect(read('lib/commands.ts')).toContain('noteDocument( await getNoteHtmlInline(');
	});
});
