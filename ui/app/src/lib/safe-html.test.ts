// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest';

vi.mock('./api/core', () => ({ API_BASE: 'https://notes.example/base' }));

import { renderMarkdown } from './agent/markdown';
import { highlightCodeToHtml } from './editor/code-highlighting';
import { chatHtml, codeHtml, localLink, noteDocument, noteHtml } from './safe-html';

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

describe('noteHtml', () => {
	it.each(HOSTILE)('takes the script and the controls out of %s', (html) => {
		expectHarmless(noteHtml(html));
		expectHarmless(noteHtml(`<div><p>${html}</p></div>`));
		expectHarmless(noteHtml(noteHtml(html)));
	});

	it('keeps what notesmith-html renders', () => {
		for (const html of [
			'<a class="wikilink" data-target="a: b#c">alias</a>',
			'<div class="embed" data-target="Note"><a class="embed-link" href="Note">Note</a></div>',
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
			'<audio controls="" src="a.mp3"></audio>',
			'<img src="data:image/png;base64,AAAA" width="20">',
			'<svg viewBox="0 0 1 1"><path d="M0 0"></path></svg>',
			'<svg><defs><linearGradient id="a"></linearGradient><linearGradient id="b" href="#a"></linearGradient></defs><text><textPath xlink:href="#p">x</textPath></text><image href="https://site.example/a.png"></image></svg>',
			'<math><mi>x</mi><mo>=</mo><mn>1</mn></math>',
			'<a href="mailto:me@site.example">m</a>',
			'<a href="obsidian://open?vault=x">o</a>',
			'<a href="other%20note.md">n</a>'
		]) {
			expect(noteHtml(html)).toBe(html);
		}
	});

	it('opens other sites outside the window of the app', () => {
		for (const [href, expected] of [
			['https://site.example/a', 'https://site.example/a'],
			['//site.example/a', 'https://site.example/a'],
			['/\\site.example/a', 'https://site.example/a'],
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

	it('leaves out frames and style sheets that load something', () => {
		const html = noteDocument(
			wrap('<iframe src="https://video.example/"></iframe>', '@import "https://site.example/x"')
		);
		expect(html).not.toMatch(/iframe|import/);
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
		for (const href of ['https://a.example', '//a.example', '\\\\a.example', 'mailto:a@b', 'x:y']) {
			expect(localLink(href)).toBeNull();
		}
	});
});
