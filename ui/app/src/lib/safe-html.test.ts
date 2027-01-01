// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest';

vi.mock('./api/core', () => ({ API_BASE: 'https://notes.example/base' }));

import { renderMarkdown } from './agent/markdown';
import { highlightCodeToHtml } from './editor/code-highlighting';
import { chatHtml, codeHtml, localLink, noteDocument, showNote, staysInNote, tooLarge } from './safe-html';

const HOSTILE = [
	'<script>run()</script>',
	'<img src="x" onerror="run()">',
	'<img src=x onerror=run()//',
	'<svg onload="run()"><script>run()</script></svg>',
	'<svg><a xlink:href="javascript:run()"><text>x</text></a></svg>',
	'<svg><a href="https://site.example/"><text>x</text></a></svg>',
	'<svg><animate attributeName="href" to="javascript:run()"/><set attributeName="href" to="x"/></svg>',
	'<svg><use href="data:image/svg+xml,<svg id=x onload=run()>#x"/></svg>',
	'<svg><foreignObject><iframe srcdoc="<script>run()</script>"></iframe></foreignObject></svg>',
	'<svg><style><img src=x onerror=run()></style></svg>',
	'<math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=x onerror=run()&gt;">',
	...['mrow', 'mtext', 'mi', 'mo', 'mn', 'ms', 'msqrt', 'mstyle', 'merror', 'semantics'].map(
		(tag) => `<math><${tag} href="https://site.example/">x</${tag}></math>`
	),
	'<math href="https://site.example/" xlink:href="https://site.example/"><mi>x</mi></math>',
	'<math><maction actiontype="toggle" href="https://site.example/"><mi>x</mi></maction></math>',
	'<math><mtext><b href="/app/settings" xlink:href="/app/settings">x</b></mtext></math>',
	'<math><a href="https://site.example/"><mi>x</mi></a></math>',
	'<svg><a><text>x</text><animateTransform attributeName="href" to="https://site.example/"/></a></svg>',
	'<svg><linearGradient href="https://site.example/x.svg#a"/><text><textPath xlink:href="/x.svg#a">x</textPath></text></svg>',
	'<map name="m"><area href="https://site.example/" shape="default"></map><img usemap="#m" src="x">',
	'<div href="https://site.example/" target="_top">x</div>',
	'<a href="javascript:run()">x</a>',
	'<a href=" java\nscript:run()">x</a>',
	'<a href="JaVaScRiPt&colon;run()">x</a>',
	'<a href="data:text/html,<script>run()</script>">x</a>',
	'<a href="vbscript:run()">x</a>',
	'<a href="blob:https://notes.example/1">x</a>',
	'<a href="notesmith-app://localhost/app/settings">x</a>',
	'<iframe src="javascript:run()"></iframe>',
	'<iframe srcdoc="<script>run()</script>"></iframe>',
	'<iframe src="data:text/html,<script>run()</script>"></iframe>',
	'<iframe src="http://127.0.0.1:27183/app/"></iframe>',
	'<iframe src="/app/settings"></iframe>',
	'<iframe src="https://notes.example/app/"></iframe>',
	'<object data="x.html"></object><embed src="x.html">',
	'<base href="https://site.example/">',
	'<meta http-equiv="refresh" content="0;url=https://site.example/">',
	'<link rel="stylesheet" href="https://site.example/x.css">',
	'<form action="https://site.example/"><input name="q"><button formaction="javascript:run()">x</button></form>',
	'<input type="image" src="x" onerror="run()">',
	'<input autofocus onfocus="run()">',
	'<details open ontoggle="run()"><summary>x</summary></details>',
	'<video><source onerror="run()"></video>',
	'<body onload="run()">',
	'<div popover id="p">x</div><button popovertarget="p">x</button>',
	'<template><img src=x onerror=run()></template>',
	'<noscript><p title="</noscript><img src=x onerror=run()>"></noscript>',
	'<a data-sveltekit-reload data-sveltekit-preload-data="hover" href="x">x</a>',
	'<a class="agent-notelink" data-note-target="x">x</a>',
	'<div id="__TAURI__"></div><form id="cookie"></form>'
];

function noteHtml(html: string, source?: string): string {
	const element = document.createElement('div');
	showNote(element, { html, source });
	return element.innerHTML;
}

/** What must be nowhere in the parsed result, whatever the text looks like. */
function expectHarmless(html: string) {
	const { body } = new DOMParser().parseFromString(html, 'text/html');
	const banned =
		'script, object, embed, base, link, meta, form, button, template, dialog, use, area, animate, set, foreignObject, [attributeName*=href i], [srcdoc], [popover], [autofocus], input:not([type=checkbox])';
	expect(body.querySelector(banned)?.outerHTML).toBeUndefined();
	for (const element of body.querySelectorAll('*')) {
		const isLink = element instanceof HTMLAnchorElement;
		for (const { name, value } of element.attributes) {
			// Everywhere else it could be a link that nothing checks.
			if (/(?:^|:)href$/i.test(name) && !(isLink && name === 'href')) {
				expect(value).toMatch(/^#/);
				expect(element.namespaceURI).toBe('http://www.w3.org/2000/svg');
			}
			expect(name).not.toMatch(/^on|sveltekit|note-target|formaction/i);
			if (/(?:^|:)(?:href|src|data|action|to)$/.test(name)) {
				expect(value.replace(/\s/g, '')).not.toMatch(
					/^(?:javascript|vbscript|blob|notesmith-app|data:text)/i
				);
			}
		}
		expect(element.id).not.toMatch(/^__/);
		if (element.localName === 'iframe') {
			expect(element.getAttribute('src')).toMatch(/^https:\/\/(?!notes\.example)/);
			expect(element.getAttribute('sandbox')).not.toMatch(/top-navigation|popups|modals/);
		}
	}
}

describe('showNote', () => {
	it.each(HOSTILE)('takes the script and the controls out of %s', (html) => {
		expectHarmless(noteHtml(html));
		expectHarmless(noteHtml(`<div><p>${html}</p></div>`));
		expectHarmless(noteHtml(noteHtml(html)));
	});

	it('keeps what notesmith-html renders', () => {
		for (const html of [
			'<a class="wikilink" data-target="a: b#c">alias</a>',
			'<img src="pic.png" alt="pic.png" class="embed-image">',
			'<li class="task-list-item"><input type="checkbox" checked="" disabled="" data-task="?"> x</li>',
			'<div class="callout callout-x" data-callout="x" data-callout-fold="-" data-fold="closed"><div class="callout-title">T</div><div class="callout-body"><p>B</p></div></div>',
			'<pre><code class="language-ts">a &lt; b</code></pre>',
			'<table><thead><tr><th align="right">a</th></tr></thead><tbody><tr><td>b</td></tr></tbody></table>',
			'<mark>x</mark><del>y</del><sup id="fnref1"><a href="#fn1">1</a></sup>'
		]) {
			expect(noteHtml(html)).toBe(html);
		}
	});

	it('keeps the HTML people write in notes', () => {
		for (const html of [
			'<details open=""><summary>More</summary>a<br>b</details>',
			'<p style="color: red; text-align: center">x</p>',
			'<kbd>Ctrl</kbd><sub>1</sub><u>x</u><font color="red">y</font>',
			'<video controls="" src="https://site.example/a.mp4" width="300"></video>',
			'<input type="checkbox" disabled=""> own',
			'<audio controls="" src="a.mp3"></audio>',
			'<img src="data:image/png;base64,AAAA" width="20">',
			'<svg viewBox="0 0 1 1"><path d="M0 0"></path></svg>',
			'<svg><defs><linearGradient id="a"></linearGradient><linearGradient id="b" href="#a"></linearGradient></defs><text><textPath xlink:href="#p">x</textPath></text><image href="https://site.example/a.png"></image></svg>',
			'<math><mi>x</mi><mo>=</mo><mn>1</mn></math>',
			'<a href="mailto:me@site.example">m</a>',
			'<a href="obsidian://open?vault=x">o</a>',
			'<a href="tel:123">t</a><a href="notesmith://app/open/x/A">a</a>'
		]) {
			expect(noteHtml(html)).toBe(html);
		}
	});

	it('leaves the path of a note to the app, which opens it', () => {
		for (const path of ['Note', 'other%20note.md', '../a.md#b', '/x', '?apiBase=https://x.example']) {
			const link = `<a class="embed-link" href="${path}" data-path="forged">n</a>`;
			expect(noteHtml(link)).toBe(`<a class="embed-link" href="#" data-path="${path}">n</a>`);
			expect(noteDocument(link)).toContain(`<a class="embed-link" href="${path}">n</a>`);
		}
		expect(noteHtml('<a href="">n</a><a href=" ">n</a>')).toBe('<a>n</a><a>n</a>');
		expect(noteHtml('<a href="#b" data-path="x">n</a>')).toBe('<a href="#b">n</a>');
	});

	it('drops links with a scheme that is not on the list', () => {
		for (const href of ['ms-settings:x', 'x1:y', 'file:///etc', 'ftp://a.example/', 'about:blank', 's3://a']) {
			expect(noteHtml(`<a href="${href}">x</a>`), href).toBe('<a>x</a>');
		}
	});

	it('shows a note that is too much for the browser as text', () => {
		const html = `<p ${'a '.repeat(300)}>x</p>`;
		expect(noteHtml(html, '# <b>Source</b>')).toBe(
			'<p><strong>This note is shown as text, because an element has too many attributes.</strong></p><pre># &lt;b&gt;Source&lt;/b&gt;</pre>'
		);
		expect(() => noteDocument(html)).toThrow('too many attributes');
	});

	it('knows the tasks, and no mark gets into the page', () => {
		const box = (mark: string) =>
			`<input data-toggle-task="${mark}" type="checkbox" disabled="">`;
		const html = [
			`${box('key one done')} a`,
			`${box('other two done')} b`,
			`${box('')} c`,
			'<input type="checkbox"> d',
			'<b data-toggle-task="key three done">e</b>',
			'<svg><g DATA-toggle-task="key x done"></g></svg><math><mi data-toggle-task="key x done">x</mi></math>',
			`<table>${box('key four todo')} f</table>`
		].join('');
		const page = (taskKey?: string) => {
			const element = document.createElement('div');
			// Nothing of this may be there even for a moment.
			const replace = vi.spyOn(element, 'replaceChildren');
			const tasks = showNote(element, { html, taskKey });
			expect(replace).toHaveBeenCalledOnce();
			expect(element.innerHTML).not.toMatch(/toggle-task|key/i);
			expect(noteDocument(html)).not.toMatch(/toggle-task|key/i);
			const boxes = [...element.querySelectorAll('input')];
			for (const box of boxes) expect(box.disabled).toBe(!tasks.has(box));
			expect(tasks.has(element.querySelector('b')!)).toBe(false);
			return boxes.map((box) => tasks.get(box));
		};
		expect(page('key')).toEqual([
			{ hash: 'one', newStatus: 'done' },
			undefined,
			undefined,
			undefined,
			{ hash: 'four', newStatus: 'todo' }
		]);
		// An older daemon sends no key.
		expect(page().filter(Boolean)).toEqual([]);
	});

	it('shows a note with an address that is none', () => {
		for (const href of ['https://[', '//[', 'http://a:b']) {
			expect(noteHtml(`<a href="${href}">x</a>`), href).toBe('<a>x</a>');
		}
	});

	it('opens other sites outside the window of the app', () => {
		for (const [href, expected] of [
			['https://site.example/a', 'https://site.example/a'],
			['//site.example/a', 'https://site.example/a'],
			['/\\site.example/a', 'https://site.example/a'],
			['https:site.example/a', 'https://site.example/a'],
			['ht\ntps://site.example/a', 'https://site.example/a'],
			[' http://127.0.0.1:9/', 'http://127.0.0.1:9/']
		]) {
			const { body } = new DOMParser().parseFromString(
				noteHtml(`<a target="_top" href="${href}">x</a>`),
				'text/html'
			);
			const link = body.querySelector('a');
			expect(link?.getAttribute('href')?.trim()).toBe(expected);
			expect(link?.getAttribute('target')).toBe('_blank');
			expect(link?.getAttribute('rel')).toBe('noopener noreferrer');
		}
	});

	it('shows a frame of another site without a way out', () => {
		const html = noteHtml(
			'<iframe src="https://video.example/1" width="300" sandbox="allow-top-navigation" allow="camera" name="x"></iframe>'
		);
		expect(html).toContain('src="https://video.example/1"');
		expect(html).toContain('width="300"');
		expect(html).toContain(
			'sandbox="allow-scripts allow-same-origin allow-forms allow-presentation"'
		);
		expect(html).not.toMatch(/camera|name=|top-navigation/);
	});
});

describe('tooLarge', () => {
	const many = (count: number, make: (i: number) => string) =>
		Array.from({ length: count }, (_, i) => make(i)).join('');

	it('lets large notes through', () => {
		for (const html of [
			many(20_000, (i) => `<p title="${i}" class='a b' hidden>x<br>y<img src="x">`),
			`<table>${many(5000, () => '<tr><td>a<td>b')}</table>`,
			`<ul>${many(20_000, (i) => `<li><b>${i}</b></li>`)}</ul>`,
			`${'<div>'.repeat(400)}x`,
			`<img src="data:image/png;base64,${'A'.repeat(3_000_000)}">`,
			`<p ${many(150, (i) => `a${i}="<b>" `)}>x</p>`
		]) {
			expect(tooLarge(html), html.slice(0, 60)).toBeNull();
		}
	});

	it('refuses the others at once', () => {
		const start = performance.now();
		for (const html of [
			`<p ${many(100_000, (i) => `a${i} `)}>`,
			`<p ${many(100_000, (i) => `a${i}=">" `)}>`,
			`<p/${many(100_000, (i) => `a${i}='>'/`)}>`,
			`<!-- <a b=" --><p ${many(300, (i) => `a${i}=x `)}>`,
			'<div>'.repeat(50_000),
			'<div></x>'.repeat(50_000),
			'<table><tr><td>'.repeat(20_000),
			'<ul><li>'.repeat(20_000),
			`${'<div>'.repeat(600)}x`,
			'<a/b='.repeat(100_000)
		]) {
			expect(tooLarge(html), html.slice(0, 60)).toMatch(/too|not well/);
		}
		expect(performance.now() - start).toBeLessThan(10_000);
	});
});

describe('staysInNote', () => {
	it('allows selectors that look at the note only', () => {
		for (const selector of [
			'p, .a > b + c ~ d::before',
			'li:nth-child(2n + 1):not(.x):not([title="a (b) & c"])',
			':is(h1, h2.a) em:lang(de)',
			':not(:is(.a, :where(.b)))',
			'.a\\:has\\(b\\):hover'
		]) {
			expect(staysInNote(selector), selector).toBe(true);
		}
	});

	it('refuses those that can look at the rest of the page', () => {
		for (const selector of [
			'&',
			':is(&)',
			':not(&) p',
			'p:has(a)',
			':is(body:has(input[value^="a"]) p)',
			':is(body p)',
			':where(.x > p)',
			':not(body.dark *)',
			':not(:not(body *))',
			':is(.a,body p)',
			'p:nth-child(1 of body p)',
			':host-context(.x)',
			'p, :is(body p)',
			'[title=")"]:is(body p)'
		]) {
			expect(staysInNote(selector), selector).toBe(false);
		}
	});
});

describe('noteDocument', () => {
	const wrap = (body: string, css = 'p { margin: 0 }') =>
		`<!DOCTYPE html>\n<html><head><meta charset="utf-8"><style>${css}</style></head><body>${body}</body></html>`;

	it.each(HOSTILE)('takes the script out of %s', (html) => {
		expectHarmless(noteDocument(wrap(html)));
	});

	it('keeps the style sheet and the note', () => {
		const html = noteDocument(wrap('<h1>T</h1><p>a</p>'));
		expect(html).toContain('<style>p { margin: 0 }</style>');
		expect(html).toContain('<body><h1>T</h1><p>a</p></body>');
	});

	it('keeps a copy as the daemon makes it', () => {
		const body = [
			'<article style="color:#1f2937;font-family:-apple-system,\'Segoe UI\',sans-serif">',
			'<h1 dir="auto">A</h1>\n<ul>\n<li dir="auto" style="list-style-type:none">\u2611 b</li>\n</ul>\n',
			'<div style="margin:1em 0">x <div style="border-left:3px solid #d0d7de"><mark style="background:#fff3a3">c</mark></div></div>',
			'<sup id="fnref-1-0a"><a href="#fn-1-0a" style="color:#2563eb">[1]</a></sup>',
			'<img src="https://site.example/a.png" alt="d" style="max-width:100%">',
			'<img src="data:image/gif;base64,R0lGODlh" alt="e" width="9" style="max-width:100%">',
			'<img src="data:image/svg+xml;base64,PHN2Zy8+" alt="f" style="max-width:100%">',
			'<section style="font-size:0.9em"><ol>\n<li id="fn-1-0a" dir="auto">e</li>\n</ol></section></article>'
		].join('');
		expect(noteDocument(wrap(body, ''))).toContain(`<body>${body}</body>`);
	});

	it('leaves out frames and style sheets that load something', () => {
		const html = noteDocument(
			wrap('<iframe src="https://video.example/"></iframe>', '@import "https://site.example/x"')
		);
		expect(html).not.toMatch(/iframe|import/);
		for (const css of [
			'p{background:url(//site.example)}',
			'p{background:u\\72l(//site.example)}',
			'p{background:image-set("//site.example" 1x)}'
		]) {
			expect(noteDocument(wrap('x', css))).not.toContain('site.example');
		}
	});
});

describe('chatHtml', () => {
	it.each(HOSTILE)('shows %s as text', (text) => {
		expect(new DOMParser().parseFromString(renderMarkdown(text), 'text/html').querySelector('img, svg, iframe, form, script')).toBeNull();
		const { body } = new DOMParser().parseFromString(chatHtml(renderMarkdown(text)), 'text/html');
		expect(body.querySelector(':not(p, br, em, strong, code, pre, a, ul, ol, li)')).toBeNull();
	});

	it('changes nothing of what renderMarkdown writes', () => {
		const html = renderMarkdown(
			'# T\n\n- a **b** *c*\n\n1. x\n\n```rust\na < b\n```\n\n[l](https://site.example/?a=1&b=2) and [[a: b.md|label]] `c`'
		);
		const parsed = new DOMParser().parseFromString(html, 'text/html').body.innerHTML;
		expect(chatHtml(html)).toBe(parsed);
	});

	it('drops everything else', () => {
		expectHarmless(chatHtml(HOSTILE.join('').replaceAll('data-note-target', 'title')));
		expect(chatHtml('<a href="notesmith://x">x</a><img src="x"><p style="color:red">y</p>')).toBe(
			'<a>x</a><p>y</p>'
		);
	});
});

describe('codeHtml', () => {
	it.each(HOSTILE)('shows %s as code', async (code) => {
		for (const language of ['html', 'js', 'unknown"><img src=x>']) {
			const highlighted = await highlightCodeToHtml(code, language);
			const { body } = new DOMParser().parseFromString(codeHtml(highlighted), 'text/html');
			expect(body.querySelector(':not(span)')).toBeNull();
			expect(body.textContent).toBe(code);
		}
	});
});

describe('localLink', () => {
	it('tells paths of the vault from other addresses', () => {
		for (const href of ['a.md', './a b.md', '/x/y', '#part', '?q=1', '../a']) {
			expect(localLink(href)).toBe(href);
		}
		for (const href of ['https://a.example', '//a.example', '\\\\a.example', 'mailto:a@b', 'x:y', 'https:a/b', 'x1:y']) {
			expect(localLink(href)).toBeNull();
		}
	});
});
