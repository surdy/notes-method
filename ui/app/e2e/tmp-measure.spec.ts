import { test } from '@playwright/test';
import { appendFileSync, readFileSync } from 'node:fs';
test('measure', async ({ page, browserName }) => {
	test.setTimeout(600_000);
	await page.route(/:5173\/api\/|example/, (r) => r.fulfill({ status: 404, body: '' }));
	await page.goto('/app/agent-harness');
	await page.evaluate(async () => {
		(window as any).np = await import(/* @vite-ignore */ '/app/src/lib/note-page.ts' as string);
		(window as any).sh = await import(/* @vite-ignore */ '/app/src/lib/safe-html.ts' as string);
		document.body.innerHTML = '<div class="note-html"></div>';
	});
	await page.exposeFunction('say', (line: string) => appendFileSync(`/w/m-${browserName}.log`, line + '\n'));
	const out = await page.evaluate(async () => {
		const { showPage, readPage, nodesIn, LIMITS } = (window as any).np;
		const el = document.querySelector('.note-html')!;
		const limits = { ...LIMITS, bytes: 2 ** 30, parts: 1e6, nodes: 1e8 };
		const FRAME = '<div class="embed-title markdown-embed-title">t</div><div class="markdown-embed-content"><div class="markdown-preview-view"></div></div>';
		const ask = (n: number) => `<p><span class="internal-embed markdown-embed" src="b" data-ns-part="k ${n}"></span></p>`;
		const para = '<p dir="auto">Some <strong>bold</strong> text with a <a data-href="b" href="b" class="internal-link">link</a> and more words so that it is like a line of a note, more or less.</p>\n';
		const run = async (name: string, html: string, parts: string[], old = true, lim = limits) => {
			(window as any).say('start ' + name);
			const answer = { parts: [{ file: 'a', frame: '', html }, ...parts.map((html) => ({ file: 'b', frame: FRAME, html }))], key: 'k', hash: 'h', tasks: [] };
			const json = JSON.stringify(answer);
			let t = performance.now();
			const read = await readPage(new Response(json), lim);
			const tr = performance.now() - t;
			t = performance.now();
			showPage(el, read, { vault: 'v', source: '', limits: lim });
			const ts = performance.now() - t;
			const n = el.querySelectorAll('*').length;
			const text = el.textContent!.slice(0, 80).includes('shown as text') ? el.textContent!.slice(0, 80) : '';
			t = performance.now(); void (el as HTMLElement).offsetHeight; const tl = performance.now() - t;
			let to = 0;
			if (old) { t = performance.now(); (window as any).sh.showNote(el, { html }); to = performance.now() - t; }
			el.replaceChildren();
			return `${name}: ${(json.length / 1048576).toFixed(1)} MiB, ${n} elements, read ${tr | 0}, show ${ts | 0}, layout ${tl | 0}, old ${to | 0} ms ${text}`;
		};
		const seq = (n: number, f: (i: number) => string) => Array.from({ length: n }, (_, i) => f(i + 1));
		const lines = { push: (line: string) => (window as any).say(line) };
		lines.push(await run('warm', para, []));
		for (const n of [100, 1000, 5000, 10000]) lines.push(await run(`${n} small parts`, seq(n, ask).join(''), seq(n, () => '<p>b</p>'), false));
		for (const n of [1000, 10000]) lines.push(await run(`${n} parts of 1 KB`, seq(n, ask).join(''), seq(n, () => para.repeat(6)), false));
		for (const mb of [1, 4, 8, 16, 32]) lines.push(await run(`${mb} MB of text`, para.repeat((mb * 1048576) / para.length), [], mb < 9));
		lines.push(await run('32 MB, few elements', ('<p>' + 'word '.repeat(2000) + '</p>').repeat(3300), [], false));
		const l = LIMITS;
		const fonts = seq(300, (i) => `<font size="${i}">`).join('');
		for (const [name, text] of Object.entries({
			nodes: '<p>a</p>'.repeat(249_000),
			misplaced: `<table>${'<b>x</b>'.repeat(150_000)}</table>`,
			links: `<a href="#x">${'<div><a href="#y">x</a></div>'.repeat(80_000)}</a>`,
			again: `<p>${fonts}${'<div>x</div>'.repeat(530)}${'</font>'.repeat(300)}</p>`,
			attributes: `<p${seq(100, (i) => ` title${i}="aaaa"`).join('')}></p>`.repeat(20_000),
			classes: `<p class="${'math '.repeat(1000)}">a</p>`.repeat(6000),
			styles: `<p style="${'width: 1px;'.repeat(180)}">x</p>`.repeat(15_000),
			srcset: `<img srcset="${'https://a.example/a.png 2x,'.repeat(1000)}">`.repeat(1000),
			deepLists: ('<ul><li>'.repeat(200) + '</li></ul>'.repeat(200)).repeat(1200),
			cells: `<table><tbody><tr>${'<td>a</td>'.repeat(200_000)}</tr></tbody></table>`,
			nestedTables: ('<table><tbody><tr><td>'.repeat(120) + '</td></tr></tbody></table>'.repeat(120)).repeat(500),
			foster: ('<table>'.repeat(400) + 'x' + '</table>'.repeat(400)).repeat(600),
			buttons: ('<button type="button">'.repeat(400) + '</button>'.repeat(400)).repeat(600),
			selects: ('<select>'.repeat(300) + '</select>'.repeat(300)).repeat(800),
			details: ('<details><summary>'.repeat(200) + '</summary></details>'.repeat(200)).repeat(600),
			media: '<video src="/api/v/v/file/a.mp4"></video>'.repeat(20_000)
		})) lines.push(await run('bad: ' + name, text, [], false, l));
		return [];
	});
	console.log(`\n== ${browserName}\n` + out.join('\n'));
	if (browserName === 'webkit' || browserName === 'chromium') {
		const real = JSON.parse(readFileSync('/w/real.json', 'utf8'));
		const res = await page.evaluate((real) => {
			const { showPage, cleanPart, mediaAddress } = (window as any).np;
			const lost = new Map<string, [number, string]>();
			let refused = 0, ms = 0;
			const note = (k: string, ex: string) => { const it = lost.get(k); if (it) it[0]++; else lost.set(k, [1, ex]); };
			for (const [path, html] of real) {
				const plain = new DOMParser().parseFromString('<body>' + html, 'text/html').body;
				const before = new Map<string, number>();
				for (const el of plain.querySelectorAll('.copy-code-button, .frontmatter')) el.remove();
				const count = (root: Element, sign: number) => {
					for (const el of root.querySelectorAll('*')) {
						const keys = ['<' + el.localName + '>', ...[...el.attributes].map((a) => a.name === 'class' ? '' : `${el.localName} ${a.name}` + (a.name === 'style' ? '=' + a.value.replace(/;?\s*$/, '') : '')).filter(Boolean), ...[...el.classList].map((c) => '.' + c)];
						for (const k of keys) before.set(k, (before.get(k) ?? 0) + sign);
					}
				};
				count(plain, 1);
				const t = performance.now();
				const div = document.implementation.createHTMLDocument('').createElement('div');
				document.body.append; const el = document.createElement('div');
				showPage(el, { parts: [{ file: 'a', frame: '', html }], key: 'k', hash: 'h', tasks: [] }, { vault: 'v', source: '' });
				ms += performance.now() - t;
				if (el.textContent!.startsWith('This note is shown as text')) { refused++; note('REFUSED ' + el.textContent!.slice(0, 90), path); continue; }
				count(el, -1);
				if (el.textContent !== plain.textContent) note('TEXT', path);
				for (const [k, n] of before) if (n !== 0) note((n > 0 ? 'lost ' : 'more ') + k, path);
			}
			return [`${real.length} pages, ${refused} refused, ${ms | 0} ms`, ...[...lost].sort((a, b) => b[1][0] - a[1][0]).map(([k, v]) => `${k}: ${v[0]} e.g. ${v[1]}`)];
		}, real);
		appendFileSync(`/w/m-${browserName}.log`, res.join('\n') + '\n');
	}
});
