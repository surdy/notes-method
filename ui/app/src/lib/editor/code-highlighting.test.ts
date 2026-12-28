// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';

import { applySyntaxHighlighting, MOST_CODE, highlightCodeToHtml, languageFromClassName, parseFencedCodeBlock } from './code-highlighting.ts';

describe('code highlighting', () => {
	it('highlights supported languages with token spans', async () => {
		const html = await highlightCodeToHtml('const answer: number = 42;', 'ts');

		expect(html).toContain('<span class="tok-keyword">const</span>');
		expect(html).toContain('<span class="tok-typeName">number</span>');
		expect(html).toContain('<span class="tok-number">42</span>');
	});

	it('leaves a very long block as it is, and stops when it is told to', async () => {
		const page = document.createElement('div');
		const code = 'let a = 1;\n'.repeat(4000);
		page.innerHTML = `<pre><code class="language-js">${code}</code></pre><pre><code class="language-js">let b;</code></pre>`;
		await applySyntaxHighlighting(page, { most: MOST_CODE });
		const [long, short] = page.querySelectorAll('code');
		expect(long.innerHTML === code).toBe(true);
		expect(short.innerHTML).toContain('tok-keyword');
		page.innerHTML = '<pre><code class="language-js">let a;</code></pre>'.repeat(5000);
		const ended = applySyntaxHighlighting(page, { signal: AbortSignal.abort() });
		await expect(ended).rejects.toThrow();
		expect(page.lastElementChild!.innerHTML).not.toContain('tok-');
	});

	it('colours a block of any length if there is no limit, as in the old reading view', async () => {
		const page = document.createElement('div');
		const code = 'let abc = 1234;\n'.repeat(2600);
		expect(code).toHaveLength(41_600);
		page.innerHTML = `<pre><code class="language-js">${code}</code></pre>`;
		await applySyntaxHighlighting(page);
		expect(page.querySelectorAll('.tok-keyword')).toHaveLength(2600);
		expect(page.textContent === code).toBe(true);
	});

	it('escapes code text while preserving highlighted tokens', async () => {
		const html = await highlightCodeToHtml('const tag = "<script>";', 'ts');

		expect(html).toContain('&quot;&lt;script&gt;&quot;');
		expect(html).not.toContain('<script>');
	});

	it('falls back to escaped plain text for unsupported languages', async () => {
		const html = await highlightCodeToHtml('<unsafe>', 'not-a-language');

		expect(html).toBe('&lt;unsafe&gt;');
	});

	it('reads the language from comrak code element classes', () => {
		expect(languageFromClassName('language-rust')).toBe('rust');
		expect(languageFromClassName('foo language-ts bar')).toBe('ts');
		expect(languageFromClassName('')).toBeNull();
	});

	it('parses fenced code block info strings and code body', () => {
		expect(parseFencedCodeBlock('```ts title="demo"\nconst answer = 42;\n```')).toEqual({
			language: 'ts',
			code: 'const answer = 42;'
		});
	});
});
