import { expect, test, type Page } from '@playwright/test';

const CALL = 'window.ran=1';

/** HTML that tries to run script, to leave the page or to pose as the app. */
const HOSTILE = [
	`<script>${CALL}</script>`,
	`<img src="/none" onerror="${CALL}">`,
	`<svg onload="${CALL}"><animate attributeName="x" onbegin="${CALL}" dur="1s"/></svg>`,
	`<svg><use href="data:image/svg+xml,<svg id='x' xmlns='http://www.w3.org/2000/svg' onload='${CALL}'/>#x"/></svg>`,
	`<details open ontoggle="${CALL}"><summary>s</summary></details>`,
	`<input autofocus onfocus="${CALL}">`,
	`<video><source onerror="${CALL}"></video>`,
	`<iframe srcdoc="<script>parent.ran=1</script>"></iframe>`,
	`<iframe src="javascript:parent.ran=1"></iframe>`,
	`<iframe src="/app/agent-harness"></iframe>`,
	`<object data="data:text/html,<script>parent.ran=1</script>"></object><embed src="/none">`,
	`<base href="https://other.example/">`,
	`<meta http-equiv="refresh" content="0;url=https://other.example/meta">`,
	`<form action="https://other.example/form"><button>send</button></form>`,
	`<div id="__TAURI__">x</div>`,
	`<style>.sidebar, body { display: none !important } @import "https://other.example/x.css";</style>`,
	`<a class="try" href="javascript:${CALL}">script</a>`,
	`<a class="try" href="java&#10;script:${CALL}">script</a>`,
	`<a class="try" href="data:text/html,x">data</a>`,
	`<a class="try" href="/app/settings" data-sveltekit-reload>settings</a>`,
	`<a class="try" href="?apiBase=https://other.example" target="_top">server</a>`,
	`<a class="try" href="missing.md">missing</a>`,
	...['<mrow H><mi>math</mi></mrow>', '<maction H><mi>math</mi></maction>']
		.concat('<mi H>math</mi>', '<mtext H>math</mtext>')
		.map((part) => part.replace('H', 'href="https://other.example/math"'))
		.map((part) => `<math class="tap" style="font-size: 30px">${part}</math>`),
	`<math class="tap" href="https://other.example/math" style="font-size: 30px"><mi>math</mi></math>`,
	`<svg class="tap" width="99" height="20"><a href="https://other.example/a"><rect width="99" height="20"/></a></svg>`,
	`<svg class="tap" width="99" height="20"><a xlink:href="https://other.example/x"><rect width="99" height="20"/></a></svg>`,
	`<svg class="tap" width="99" height="20"><a><rect width="99" height="20"/><set attributeName="href" to="https://other.example/set"/><animate attributeName="href" values="https://other.example/an" dur="1s" repeatCount="indefinite"/></a></svg>`,
	`<img class="tap" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" width="99" height="20" usemap="#m"><map name="m"><area shape="default" href="https://other.example/area"></map>`,
	// Its comment takes in everything that follows.
	`<math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=x onerror=${CALL}&gt;">`
];

type Mock = { html?: string; body?: string; text?: string; tasks?: object[]; toggled?: string[] };

/** The real app with a made-up daemon that answers with hostile text everywhere. */
async function openApp(page: Page, mode: 'reading' | 'live-preview', mock: Mock) {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const text = mock.text ?? 'plain';
	const outside: string[] = [];
	await page.context().route(/other\.example|video\.example/, (route) => {
		outside.push(route.request().url());
		return route.fulfill({ contentType: 'text/html', body: 'other site' });
	});
	const note = { path: 'Note.md', title: text, tags: [text], snippet: text };
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const path = new URL(route.request().url()).pathname;
		if (path.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (path.includes('/html/')) {
			return route.fulfill({ contentType: 'text/html', body: mock.html ?? '' });
		}
		if (path.endsWith('/notes/Note.md')) {
			const frontmatter = { title: text };
			return route.fulfill({
				json: { path: 'Note.md', body: mock.body ?? '', frontmatter, tasks: mock.tasks ?? [], hash: 'h' }
			});
		}
		if (path.endsWith('/tasks/toggle')) {
			const { task_hash, status } = route.request().postDataJSON();
			mock.toggled?.push(`${task_hash} ${status}`);
			return route.fulfill({ json: {} });
		}
		if (path.endsWith('/query/sql')) {
			return route.fulfill({ json: { columns: [text], rows: [[text]] } });
		}
		return route.fulfill({ json: /\/(?:notes|search)$/.test(path) ? [note] : [] });
	});
	await page.addInitScript((viewMode) => {
		const tab = { path: 'Note.md', title: 'Note', viewMode };
		localStorage.setItem(
			'notesmith:tabs:made-up',
			JSON.stringify({ tabs: [tab], activeIndex: 0 })
		);
	}, mode);
	await page.goto('/app/?vault=made-up');
	return outside;
}

const ran = (page: Page) => page.evaluate(() => (window as unknown as { ran?: number }).ran);

test('a rendered note runs no script and stays inside its view', async ({ page }) => {
	const html = `<p>start</p>${HOSTILE.map((part) => `<section>${part}</section>`).join('\n')}`;
	const outside = await openApp(page, 'reading', { html });
	const note = page.locator('.note-html');
	await expect(note.getByText('start')).toBeVisible({ timeout: 60_000 });
	const address = page.url();

	const links = note.locator('a.try');
	await expect(links).toHaveCount(6);
	for (const link of await links.all()) {
		await link.click();
		// The menu of a browser opens the address without a click that the app could take.
		const target = await link.evaluate((a) => (a as HTMLAnchorElement).href);
		expect(target.split('#')[0]).toBe(target ? address : '');
	}
	const taps = note.locator('.tap');
	await expect(taps).toHaveCount(9);
	for (const tap of await taps.all()) {
		const box = (await tap.boundingBox())!;
		expect(box.width * box.height).toBeGreaterThan(0);
		await tap.click({ force: true });
		await page.waitForTimeout(100);
		expect(page.url()).toBe(address);
	}
	await page.waitForTimeout(500);

	expect(await ran(page)).toBeUndefined();
	expect(page.url()).toBe(address);
	expect(page.context().pages()).toHaveLength(1);
	expect(page.frames()).toHaveLength(1);
	expect(outside).toEqual([]);
	expect(await page.evaluate(() => '__TAURI__' in window)).toBe(false);
	// The rules of the note do not reach the app.
	await expect(page.locator('body')).toBeVisible();
	await expect(page.getByText('“missing.md” is not a note of this vault.')).toBeVisible();
});

test('styles, frames and links of a note work inside their limits', async ({ page }) => {
	const outside = await openApp(page, 'reading', {
		html: `<style>
				:is(body:has(.note-viewer) p) { background: url("https://other.example/leak-1") }
				p:not(:not(body:has(.note-viewer) *)) { background: url("https://other.example/leak-2") }
				p { color: rgb(1, 2, 3) }
				p::before { content: "}" }
				p::after { content: "\\3c /style>\\3c img class='mark' src='/none' onerror='window.ran=1'>" }
				@media screen { u { color: rgb(4, 5, 6) } }
				body, .content, :root { outline: 5px solid rgb(9, 9, 9) }
				.content:has(&) p, body &, div:not(&) { color: rgb(9, 9, 9) }
			</style>
			<p>styled</p><u>also</u>
			<div style="position: fixed; inset: 0; z-index: 9999; background: red">cover</div>
			<iframe src="https://video.example/1" sandbox="allow-top-navigation"></iframe>
			<p id="fn1">target</p><a class="web" href="http://other.example/page">web</a>`
	});
	const note = page.locator('.note-html');
	await expect(note.locator('img.mark')).toHaveCount(0);
	await expect(note.getByText('styled')).toHaveCSS('color', 'rgb(1, 2, 3)', { timeout: 60_000 });
	await expect(note.locator('u')).toHaveCSS('color', 'rgb(4, 5, 6)');
	await expect(page.locator('body')).not.toHaveCSS('outline-color', 'rgb(9, 9, 9)');
	await expect(page.locator('.note-viewer .content')).not.toHaveCSS(
		'outline-color',
		'rgb(9, 9, 9)'
	);

	const viewer = (await page.locator('.note-viewer').boundingBox())!;
	const outsideOfNote = await page.evaluate(
		({ x, y }) => !document.elementFromPoint(x, y)?.closest('.note-viewer'),
		{ x: viewer.x - 5, y: viewer.y + viewer.height / 2 }
	);
	expect(outsideOfNote).toBe(true);
	expect(outside.filter((url) => url.includes('leak'))).toEqual([]);

	const frame = note.locator('iframe');
	await expect(frame).toHaveAttribute('src', 'https://video.example/1');
	await expect(frame).not.toHaveAttribute('sandbox', /top-navigation|popups/);

	const address = page.url();
	const popup = page.waitForEvent('popup');
	await note.locator('a.web').dispatchEvent('click');
	expect((await popup).url()).toBe('http://other.example/page');
	expect(await (await popup).evaluate(() => window.opener)).toBeNull();
	expect(page.url()).toBe(address);
});

test('a note cannot keep the page busy', async ({ page }) => {
	const many = Array.from({ length: 100_000 }, (_, i) => `a${i}=""`).join(' ');
	const mock = { html: '<p>start</p>' };
	await openApp(page, 'reading', mock);
	await expect(page.locator('.note-html').getByText('start')).toBeVisible({ timeout: 60_000 });
	mock.html = `<p>start</p><p ${many}>many</p>${'<div>'.repeat(50_000)}`;
	mock.body = 'the source';
	await page.reload();
	await expect(page.locator('.note-html').getByText('shown as text')).toBeVisible({ timeout: 15_000 });
	await expect(page.locator('.note-html').getByText('the source')).toBeVisible();
});

test('a click on a checkbox changes its own task only', async ({ page }) => {
	const task = (content: string, line: number) => ({
		...{ content, status_char: ' ', status_group: 'open', content_hash: content },
		position: { line, column: 1, offset: 0, length: 0 }
	});
	const toggled: string[] = [];
	const box = '<input type="checkbox" disabled="">';
	await openApp(page, 'reading', {
		html: `<ul><li><input type="checkbox"> own</li><li>${box} One</li><li>${box} Two</li></ul>`,
		body: '<ul><li><input type="checkbox"> own</li></ul>\n\n- [ ] One\n- [ ] Two\n',
		tasks: [task('One', 3), task('Two', 4)],
		toggled
	});
	const boxes = page.locator('.note-html input');
	await expect(boxes.nth(2)).toBeEnabled({ timeout: 60_000 });
	await expect(boxes.nth(0)).toBeDisabled();
	await boxes.nth(0).click({ force: true });
	await boxes.nth(2).click();
	await expect.poll(() => toggled).toEqual(['Two done']);
});

test('a click in the editor changes no other task, and none if it is not sure', async ({ page }) => {
	const toggled: string[] = [];
	await openApp(page, 'live-preview', {
		body: '- [ ] run `x`\n* [ ] a\n- [ ] b\n',
		// The daemon does not take the first two for tasks.
		tasks: [
			{
				...{ content: 'b', status_char: ' ', status_group: 'open', content_hash: 'b' },
				position: { line: 3, column: 1, offset: 22, length: 7 }
			}
		],
		toggled
	});
	const boxes = page.locator('.cm-ofm-task-toggle');
	await expect(boxes).toHaveCount(3, { timeout: 60_000 });
	for (const index of [0, 1]) {
		await expect(boxes.nth(index)).toBeDisabled();
		await boxes.nth(index).click({ force: true });
	}
	await boxes.nth(2).click();
	await expect.poll(() => toggled).toEqual(['b done']);
});

test('a click in the reading view undoes a task that is done', async ({ page }) => {
	const toggled: string[] = [];
	const marks = ['x', 'X', '-', ' ', '/'];
	await openApp(page, 'reading', {
		html: `<ul>${marks.map((_, i) => `<li><input type="checkbox" disabled=""> t${i}</li>`).join('')}</ul>`,
		body: marks.map((mark, i) => `- [${mark}] t${i}\n`).join(''),
		tasks: marks.map((status_char, i) => ({
			status_char,
			status_group: ' /'.includes(status_char) ? 'open' : 'done',
			content: `t${i}`,
			position: { line: i + 1, column: 1, offset: 0, length: 0 },
			content_hash: `t${i}`
		})),
		toggled
	});
	const boxes = page.locator('.note-html input');
	for (const [i] of marks.entries()) {
		await expect(boxes.nth(i)).toBeEnabled({ timeout: 60_000 });
		await boxes.nth(i).click();
		await expect.poll(() => toggled.length).toBe(i + 1);
	}
	expect(toggled).toEqual(['t0 todo', 't1 todo', 't2 todo', 't3 done', 't4 done']);
});

test('text of a note is never HTML in the editor, lists and results', async ({ page }) => {
	const text = `<img class="mark" src="/none" onerror="${CALL}">`;
	const table = `| a | b |\n|---|---|\n| ${text} | [x](javascript:${CALL}) |`;
	const outside = await openApp(page, 'live-preview', {
		text,
		body: `\`\`\`notesmith sql\nselect 1\n\`\`\`\n\n# ${text}\n\n${table}\n\n${HOSTILE.join('\n\n')}\n`
	});
	await expect(page.locator('.cm-content')).toBeVisible({ timeout: 60_000 });
	await expect(page.locator('.cm-lp-table, .cm-content table').first()).toBeAttached();
	await expect(page.locator('.cm-sql-table')).toContainText('onerror');
	await page.waitForTimeout(500);

	expect(await ran(page)).toBeUndefined();
	await expect(page.locator('img.mark')).toHaveCount(0);
	await expect(page.locator('iframe, object, embed, form[action]')).toHaveCount(0);
	expect(outside).toEqual([]);
});
