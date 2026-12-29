import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const SOURCE = join(import.meta.dirname, '..');

function sources(): { file: string; text: string }[] {
	return readdirSync(SOURCE, { recursive: true, encoding: 'utf8' })
		.filter((file) => /\.(svelte|tsx?|jsx?)$/.test(file) && !/\.test\.ts$/.test(file))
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

	it('is filtered in two files, each with its own rules', () => {
		const files = (pattern: RegExp) => sources().flatMap(({ file, text }) => (pattern.test(text) ? [file] : []));
		expect(files(/dompurify|DOMParser/i).sort()).toEqual(['lib/note-page.ts', 'lib/safe-html.ts']);
		// The page in parts is elements from there on, and only one component shows it.
		expect(files(/\b(?:showPage|cleanPart)\(/).sort()).toEqual(['lib/components/NotePageView.svelte', 'lib/note-page.ts']);
		expect(files(/\bgetNotePage\(/).sort()).toEqual(['lib/api/notes.ts', 'lib/components/NotePageView.svelte']);
	});

	it('is not found by the ids that a note can have', () => {
		const found = sources().flatMap(({ file, text }) => (/\bgetElementById\(/.test(text) ? [file] : []));
		expect(found).toEqual([]);
		// In the markup, and what refers to one. `appId` makes one that no note can have.
		const ids =
			/(?<![\w.-])(?:id|for|list|form|popovertarget|aria-(?:activedescendant|controls|describedby|details|errormessage|flowto|labelledby|owns))=(?:"[^"]*"|'[^']*'|\{.*?\}(?=[\s/>])|[^\s"'{>]+)|\{id\}(?=[^<>]*>)|setAttribute\('id'.*/g;
		const without = sources()
			.map(({ file, text }) => ({ file, text: text.replace(/<(script|style)\b.*?<\/\1>/gs, '') }))
			.flatMap(({ file, text }) => [...text.matchAll(ids)].map(([id]) => `${file}: ${id}`));
		expect(without.filter((it) => /appId\(/.test(it)).length).toBeGreaterThan(10);
		expect(without.filter((it) => !/appId\(/.test(it))).toEqual([]);
	});

	it('is filtered as the last step', () => {
		const read = (file: string) => readFileSync(join(SOURCE, file), 'utf8').replace(/\s+/g, ' ');

		// The only one that gets the marks of tasks, and `showNote` puts the note into the page itself.
		expect(
			sources().flatMap(({ file, text }) => (/\bgetNoteHtml\(/.test(text) ? [file] : [])).sort()
		).toEqual(['lib/api/notes.ts', 'lib/components/NoteViewer.svelte']);
		expect(read('lib/components/NoteViewer.svelte')).toContain(
			"showNote(element, { html: shownHtml, source, taskKey: isOutdated ? '' : taskKey })"
		);
		expect(read('lib/components/agent/ChatMessage.svelte')).toContain(
			"let html = $derived(isAgent && item.text ? chatHtml(renderMarkdown(item.text)) : '');"
		);
		expect(read('lib/commands.ts')).toContain('noteDocument( await getNoteHtmlInline(');
	});
});
