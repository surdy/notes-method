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
	});

	it('has no id that a note can have, too', () => {
		// `appId` makes one that no note has. Also what refers to one: else it could be an element of the note.
		const names = 'id|for|htmlFor|list|form|popovertarget|commandfor|aria-(?:activedescendant|controls|describedby|details|errormessage|flowto|labelledby|owns)';
		const inMarkup = new RegExp(`(?<![\\w.$-])(?:${names})\\s*=\\s*("[^"]*"|'[^']*'|\\{.*?\\}(?=[\\s/>])|[^\\s"'{>=]+)|\\{\\s*id\\s*\\}(?=[^<>]*>)`, 'gs');
		const inScript = new RegExp(`\\bsetAttribute(?:NS)?\\([^)]*?['"\`](?:${names})['"\`].*|(?<!\\bthis)\\.(?:id|htmlFor|aria\\w+Elements?)\\s*=(?!=).*`, 'g');
		const spreads = /(?<![=(,:[?{]\s*)\{\s*\.\.\.\s*([\w.]*)/g;
		const isOwn = (value = '') => /^\{(?:[\w.!]+ \? )?appId\('[\w-]+'\)(?: : undefined)?\}$/.test(value);
		const idsIn = (text: string, file = 'x.svelte') => {
			const markup = /\.(?:svelte|[jt]sx)$/.test(file) ? text.replace(/<(script|style)\b.*?<\/\1>/gs, '') : '';
			return {
				own: [...markup.matchAll(inMarkup)].filter(([, value]) => isOwn(value)).length,
				others: [
					...[...markup.matchAll(inMarkup)].filter(([, value]) => !isOwn(value)),
					...text.matchAll(inScript),
					// Only these are known to have no id in them, see below.
					...[...markup.matchAll(spreads)].filter(([, name]) => !/^(?:text|toggle|select)Field$/.test(name))
				].map(([found]) => found)
			};
		};
		for (const unsafe of [
			...['<p id="x">', "<p id='x'>", '<p id=x>', '<p id = "x">', '<p\n\tid\n= {"x"}>', '<p id={x}>', '<p {id}>', '<p a="b" { id }>'],
			...["<p aria-labelledby={appId('a') + ' x'}>", '<p aria-labelledby={`${appId(\'a\')} x`}>', "<p id={a ? appId('a') : 'x'}>"],
			...['<label for="x">', "<p {...{ id: 'x' }}>", '<p class="a" {...props}>', "<script>p.setAttribute('id', 'x')</script>"],
			...["<script>p.setAttribute( \"aria-controls\", 'x')</script>", "<script>p.id = 'x'</script>", "p.setAttributeNS(null, 'id', x)"]
		]) {
			expect(idsIn(unsafe).others, unsafe).toHaveLength(1);
		}
		const found = sources().map(({ file, text }) => ({ file, ...idsIn(text, file) }));
		expect(found.reduce((sum, { own }) => sum + own, 0)).toBeGreaterThan(10);
		expect(found.flatMap(({ file, others }) => others.map((it) => `${file}: ${it}`))).toEqual([]);
		const fields = sources().find(({ file }) => file === 'lib/settings-helpers.ts')!.text;
		expect(fields).toMatch(/\btextField\(/);
		expect(fields).not.toMatch(new RegExp(`(?<![\\w-])['"]?(?:${names})['"]?\\s*[:,]|\\.\\.\\.`));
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
