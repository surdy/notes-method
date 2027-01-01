import { expect, test, type Page, type Route } from '@playwright/test';
import { TASK_BOX_CASES } from '../src/lib/task-box-cases';
import { fakeEvents } from './events';
import { Busy, LONGEST_GAP } from './busy';

const KEY = '0123456789abcdef';
const FRAME =
	'<div class="embed-title markdown-embed-title">Other</div><div class="markdown-embed-content"><div class="markdown-preview-view markdown-rendered"></div></div>';
const box = (mark: number, checked = '') =>
	`<li class="task-list-item" data-task="${checked && 'x'}"><input type="checkbox" class="task-list-item-checkbox"${checked} data-ns-mark="${KEY} ${mark}"> Task ${mark}</li>`;
const EMBED = `<p dir="auto">see <span class="internal-embed markdown-embed" src="Other" alt="Other" data-ns-part="${KEY} 1"></span></p>`;
const task = (mark: number, group: 'open' | 'done' = 'open') => ({
	...{ mark, hash: `line ${mark}`, alike: 1, status_char: group === 'open' ? ' ' : 'x', group }
});
const PAGE = {
	parts: [
		{ file: 'Note.md', frame: '', html: `<ul>${box(6)}${box(20, ' checked=""')}</ul>${EMBED}` },
		{
			file: 'Other.md',
			frame: FRAME,
			html: `<p dir="auto">the <a data-href="Third" href="Third" class="internal-link">other</a></p>`
		}
	],
	key: KEY,
	hash: 'file 1',
	tasks: [task(6), task(20, 'done')]
};

type Answers = { html?: string; notes?: () => object[] | number | Promise<object[] | number>; copy?: object; body?: (path: string) => string; page?: (route: Route, count: number) => Promise<void>; toggle?: (route: Route) => Promise<void> };

/** The app with an answer for each question, as the daemon gives it (`plans/viewer-switch.md`). */
async function open(page: Page, { notePage = 1, isNew = true, isShown = true, ...answers }: Answers & { notePage?: number; isNew?: boolean; isShown?: boolean } = {}) {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const asked: string[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, async (route) => {
		const path = new URL(route.request().url()).pathname;
		asked.push(path);
		if (path.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (path.endsWith('/api/capabilities')) {
			return route.fulfill({ json: notePage ? { note_page: notePage } : {} });
		}
		if (path.includes('/page/')) {
			const count = asked.filter((it) => it === path).length;
			return answers.page?.(route, count) ?? route.fulfill({ json: PAGE });
		}
		if (path.includes('/copy/')) return route.fulfill({ json: answers.copy ?? {} });
		if (path.includes('/html/')) {
			const body = answers.html ?? `<ul><li><input data-toggle-task="key one done" type="checkbox" disabled=""> Old</li></ul>`;
			return route.fulfill({ contentType: 'text/html', headers: { 'X-Notesmith-Task-Key': 'key' }, body });
		}
		if (path.endsWith('/tasks/toggle')) {
			return answers.toggle?.(route) ?? route.fulfill({ json: { path: 'Note.md', hash: 'file 2' } });
		}
		if (/\/notes\/.+/.test(path)) {
			const json = { path: 'Note.md', body: answers.body?.(path) ?? 'the source', frontmatter: null, tasks: [], hash: 'h' };
			return route.fulfill({ json });
		}
		if (path.endsWith('/sidebar-config')) return route.fulfill({ json: { views: [] } });
		if (path.endsWith('/notes') && answers.notes) {
			const notes = await answers.notes();
			return route.fulfill(typeof notes === 'number' ? { status: notes, json: { error: 'made up' } } : { json: notes });
		}
		const notes = ['Note', 'Other', 'Third'].map((title) => ({ path: `${title}.md`, title, tags: [] }));
		return route.fulfill({ json: path.endsWith('/notes') ? notes : [] });
	});
	await page.addInitScript((isNew) => {
		const tabs = ['Note', 'Other'].map((title) => ({ path: `${title}.md`, title, viewMode: 'reading' }));
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs, activeIndex: 0 }));
		if (!isNew) localStorage.setItem('notesmith.newPage', '0');
	}, isNew);
	await page.goto('/app/?vault=made-up');
	if (isShown) await expect(page.locator('.note-html')).not.toBeEmpty({ timeout: 60_000 });
	return asked;
}

test('a note is shown with what is embedded in it', async ({ page }) => {
	const asked = await open(page);
	const place = page.locator('.note-html > p > span > .markdown-embed-content > .markdown-preview-view');
	await expect(place).toHaveText('the other');
	await expect(page.locator('.note-html input:enabled')).toHaveCount(2);
	await place.getByText('other').click();
	await expect.poll(() => asked.some((path) => path.endsWith('/notes/Third.md'))).toBe(true);
});

test('a copy has the page that the daemon makes for other programs, and the Markdown', async ({ page }) => {
	const picture = `<img src="data:image/gif;base64,R0lGODlh${'A'.repeat(200_000)}" alt="a.gif" style="max-width:100%">`;
	const body = `<article style="color:#1f2937"><p dir="auto">\u2611 <mark style="background:#fff3a3">done</mark> ${picture}</p></article>`;
	await page.addInitScript(() => {
		const copied: Record<string, string>[] = [];
		const write = async ([item]: ClipboardItem[]) => {
			const text = async (type: string) => (await item.getType(type)).text();
			copied.push({ html: await text('text/html'), plain: await text('text/plain') });
		};
		Object.assign(window, { copied });
		Object.defineProperty(navigator, 'clipboard', { value: { write } });
	});
	const html = `<!DOCTYPE html>\n<html>\n<head>\n<meta charset="utf-8">\n</head>\n<body>${body}</body>\n</html>`;
	const asked = await open(page, { copy: { html, markdown: '- [x] ==done==' }, body: () => 'another text' });
	const palette = page.getByPlaceholder('Type a command...');
	await page.keyboard.press('Meta+p');
	await palette.fill('> Copy as HTML');
	await palette.press('Enter');
	await expect(page.getByText('Copied note as HTML.')).toBeVisible();
	const copied = await page.evaluate(() => (window as unknown as { copied: Record<string, string>[] }).copied);
	expect(copied).toEqual([{ html: expect.stringContaining(`<body>${body}`), plain: '- [x] ==done==' }]);
	expect(asked.filter((path) => path.includes('/copy/'))).toEqual(['/api/v/made-up/copy/Note.md']);
	expect(asked.filter((path) => path.includes('/html/'))).toEqual([]);
});

/** Whether a click on the text of this one, or on it if it has none, is a click on it. */
const isOnTop = (element: Element) => {
	const range = document.createRange();
	range.selectNodeContents(element);
	const { left, top, width, height } = (element.textContent ? range : element).getBoundingClientRect();
	const places = [0.1, 0.5, 0.9].map((part) => document.elementFromPoint(left + width * part, top + height * part));
	return places.every((it) => element.contains(it));
};

const COVER = '<span style="padding: 300px; background: red">over</span>';
const COVERS = {
	'large text': `<p>${COVER}</p><p style="line-height: 1"><span style="font-size: 400px; background: red">over</span></p>
		<p><span style="font-size: 60px; text-shadow: 0 0 20px red; background: red">over</span></p>`,
	// Each of these is a name that the page has a style for. The note has it in its own HTML.
	'names of the page': [
		...['markdown-embed-title', 'embed-title markdown-embed-title', 'embed-name', 'embed-open', 'title-header--viewer', 'markdown-embed'],
		...['internal-embed markdown-embed', 'markdown-embed-content', 'code-box', 'copy-code-button', 'callout-fold is-collapsed', 'svg-icon', 'note-page']
	]
		.map((name) => `<p class="${name}" role="link">${COVER}</p>`)
		.join(''),
	'a title in an embed of its own': `<span class="internal-embed markdown-embed" src="Other"><div class="embed-title markdown-embed-title">${COVER}</div></span>`,
	opacity: `<p style="opacity: 0.99">${COVER}</p><p class="markdown-embed-title" style="opacity: 0.99">${COVER}</p>`,
	code: `<pre><code>${COVER}</code></pre>`
};
for (const [name, over] of Object.entries(COVERS)) {
	test(`no text covers the head of the note or the title of an embedded one: ${name}`, async ({ page }) => {
		const embed = (part: number) => EMBED.replace(`${KEY} 1`, `${KEY} ${part}`);
		const parts = [
			{ file: 'Note.md', frame: '', html: `${over}${embed(1)}${embed(2)}${embed(4)}${over}` },
			{ file: 'Other.md', frame: FRAME, html: '<p>first</p>' },
			// One in another, and one of a section, which has a button in place of a title.
			{ file: 'Third.md', frame: FRAME, html: `${over}${embed(3)}${over}` },
			{ file: 'Inner.md', frame: FRAME, html: over },
			{ file: 'Part.md', frame: FRAME.replace('>Other<', '><'), html: over }
		];
		await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts, tasks: [] } }) });
		const titles = page.locator('.title-header--viewer, .internal-embed[data-probe] > .embed-title[role=link], .internal-embed[data-probe] .embed-open');
		await expect(page.locator('.embed-open')).toHaveCount(1);
		// The real ones, by where they are and not by the class that is tested.
		await page.locator('p[dir=auto] > .internal-embed.markdown-embed').evaluateAll((embeds) => embeds.forEach((it) => it.setAttribute('data-probe', '')));
		await expect(titles).toHaveCount(5);
		for (const title of await titles.all()) {
			await title.scrollIntoViewIfNeeded();
			expect(await title.evaluate(isOnTop), await title.innerText()).toBe(true);
		}
	});
}

test('letters that are higher than their line are not cut off', async ({ page }) => {
	const heading = '<h1 style="line-height: 1">\u1ea4\u0e35\u0e49g\u0621</h1>';
	const parts = [
		{ file: 'Note.md', frame: '', html: `${heading}${EMBED}${heading}` },
		{ file: 'Other.md', frame: FRAME, html: heading }
	];
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts, tasks: [] } }) });
	await expect(page.locator('.note-page h1')).toHaveCount(3);
	const cut = await page.locator('.note-page h1').evaluateAll((headings) =>
		headings.flatMap((heading) => {
			const around = [];
			for (let it: Element | null = heading; it && !it.matches('.note-viewer'); it = it.parentElement) around.push(getComputedStyle(it).overflowY);
			return around.filter((it) => it !== 'visible');
		})
	);
	expect(cut).toEqual([]);
});

test('what is on the page can be folded, copied and opened, also with the keyboard', async ({ page }) => {
	const html = `<h1 data-heading="Note">Note</h1>
<div class="callout is-collapsible is-collapsed" data-callout="tip" data-callout-fold="-"><div class="callout-title"><div class="callout-title-inner">Closed</div><div class="callout-fold is-collapsed"></div></div><div class="callout-content" style="display: none;"><p>hidden text</p></div></div>
<pre><code class="language-js">let a = 1;</code></pre>
<p><span class="internal-embed is-loaded file-embed mod-empty" src="Not there">“Not there” is not created yet. Click to create.</span></p>${EMBED}`;
	await page.addInitScript(() => {
		const copied: string[] = [];
		Object.assign(window, { copied });
		const clipboard = { writeText: async (text: string) => void copied.push(text) };
		Object.defineProperty(navigator, 'clipboard', { value: clipboard });
	});
	const parts = [{ file: 'Note.md', frame: '', html }, PAGE.parts[1]];
	const asked = await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts, tasks: [] } }) });
	const note = page.locator('.note-html');
	await expect(note.locator('h1')).toHaveCount(0);

	const inside = note.getByText('hidden text');
	await expect(inside).toBeHidden();
	await note.getByText('Closed').click();
	await expect(inside).toBeVisible();
	const fold = note.getByRole('button', { name: 'Closed' });
	await expect(fold).toHaveAttribute('aria-expanded', 'true');
	await fold.press('Enter');
	await expect(inside).toBeHidden();
	await fold.press('Space');
	await expect(inside).toBeVisible();

	await note.locator('pre').hover();
	await note.getByRole('button', { name: 'Copy code' }).click();
	expect(await page.evaluate(() => (window as unknown as { copied: string[] }).copied)).toEqual(['let a = 1;']);

	await note.getByRole('button', { name: 'Not there' }).press('Enter');
	await expect(page.getByRole('button', { name: /create/i }).last()).toBeVisible();
	expect(asked.filter((path) => path.endsWith('/capture'))).toEqual([]);
	await page.keyboard.press('Escape');
	await note.getByRole('link', { name: 'Other', exact: true }).press('Enter');
	await expect.poll(() => asked.some((path) => path.endsWith('/notes/Other.md'))).toBe(true);
});

test('a link goes to any id of the note, and an id of the app is not one of the note', async ({ page }) => {
	const ids = ['left-sidebar', 'right-dock'].map((id) => `<p id="${id}">x</p>`).join('');
	const html = `${ids}<p><a href="#title">to the title</a></p>${'<p>line</p>'.repeat(200)}<h2 id="title">the title</h2>`;
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } }) });
	const title = page.locator('.note-html h2');
	await expect(title).not.toBeInViewport();
	await page.getByText('to the title').click();
	await expect(title).toBeInViewport();
	const controlled = await page.evaluate(() =>
		[...document.querySelectorAll('[aria-controls]')].map((it) => document.getElementById(it.getAttribute('aria-controls')!)?.localName)
	);
	expect(controlled.length).toBeGreaterThan(1);
	expect(new Set(controlled)).toEqual(new Set(['aside']));
});

test('a link goes to a place with a name, also from an embedded note and into one', async ({ page }) => {
	const lines = '<p>line</p>'.repeat(200);
	const html = `<p><a href="#part">into the other</a></p>${EMBED}${lines}<p><a name="title"></a>the title</p>${lines}`;
	const other = `<p><a href="#title">to the title</a></p>${lines}<p><a name="part">the part</a></p>`;
	const parts = [{ file: 'Note.md', frame: '', html }, { file: 'Other.md', frame: FRAME, html: other }];
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts, tasks: [] } }) });
	for (const [link, place] of [['to the title', 'the title'], ['into the other', 'the part']]) {
		await expect(page.getByText(place, { exact: true })).not.toBeInViewport();
		await page.getByText(link).click();
		await expect(page.getByText(place, { exact: true })).toBeInViewport();
	}
});

test('the setting brings the old page back, and nobody asks for the new one', async ({ page }) => {
	const asked = await open(page, { isNew: false });
	await expect(page.locator('.note-html')).toHaveText('Old');
	await expect(page.locator('.note-html input')).toBeEnabled();
	expect(asked.filter((path) => path.includes('/page/'))).toEqual([]);
});

test('a switch in the settings brings the old page back, also in a window that is open', async ({ page, context }) => {
	await open(page);
	const note = page.locator('.note-html');
	await expect(note).toContainText('Task 6');
	await page.evaluate(() => Object.assign(window, { isSame: true }));

	// The desktop app has the settings in a window of their own.
	const settings = await context.newPage();
	await open(settings, { isShown: false });
	const editor = { live_preview: true, default_mode: 'source', strict_line_breaks: false, show_line_numbers: true, hide_duplicate_h1: true };
	const config = { name: 'made-up', capture: {}, daily: {}, editor, git: {}, hooks: {}, embed: {}, jobs: [] };
	const saved: string[] = [];
	await settings.route('**/config', (route) => {
		if (route.request().method() !== 'GET') saved.push(route.request().url());
		return route.fulfill({ json: { config, hash: 'one', path: 'vault.toml', warnings: {} } });
	});
	await settings.goto('/app/settings?vault=made-up&section=editor');
	const old = settings.getByLabel('Previous reading view');
	await expect(old).not.toBeChecked({ timeout: 60_000 });
	await old.check();
	await expect(note).toHaveText('Old');
	await settings.reload();
	await expect(old).toBeChecked({ timeout: 60_000 });

	// And in the same window.
	await settings.getByRole('button', { name: 'Back to vault' }).click();
	await expect(settings.locator('.note-html')).toHaveText('Old', { timeout: 60_000 });
	await settings.goto('/app/settings?vault=made-up&section=editor');
	await old.uncheck({ timeout: 60_000 });
	await expect(note).toContainText('Task 6');
	await settings.getByRole('button', { name: 'Back to vault' }).click();
	await expect(settings.locator('.note-html')).toContainText('Task 6', { timeout: 60_000 });
	expect(await page.evaluate(() => 'isSame' in window)).toBe(true);
	// It is no setting of the vault.
	expect(saved).toEqual([]);
});

test('the old page colours a long block of code', async ({ page }) => {
	const code = 'let abc = 1234;\n'.repeat(2600);
	await open(page, { isNew: false, html: `<pre><code class="language-js">${code}</code></pre>` });
	// The new one leaves it as it is from 40,000 letters on.
	await expect.poll(() => page.locator('.note-html').evaluate((it) => it.querySelectorAll('.tok-keyword').length)).toBe(2600);
	expect(code.length).toBe(41_600);
});

test('a daemon without the new page gets the old one, read only', async ({ page }) => {
	const asked = await open(page, { notePage: 0 });
	await expect(page.locator('.note-html')).toHaveText('Old');
	await expect(page.locator('.note-html input')).toBeDisabled();
	await expect(page.getByText('Update the Notesmith daemon')).toBeVisible();
	expect(asked.filter((path) => path.includes('/page/'))).toEqual([]);
});

test('a click changes the task that the page names, and loads the page again', async ({ page }) => {
	const sent: unknown[] = [];
	const long = `<p>line</p>`.repeat(300);
	const html = `${long}<ul>${box(6)}${box(20)}</ul>${long}`;
	let release = () => {};
	const isReleased = new Promise<void>((done) => (release = done));
	await open(page, {
		async page(route, count) {
			if (count > 1) await isReleased;
			const done = count > 1;
			const parts = [{ file: 'Note.md', frame: '', html: done ? html.replace('data-ns', 'checked="" data-ns') : html }];
			const tasks = [task(6, done ? 'done' : 'open'), task(20)];
			await route.fulfill({ json: { parts, key: KEY, hash: `file ${count}`, tasks } });
		},
		async toggle(route) {
			sent.push(route.request().postDataJSON());
			await route.fulfill({ json: { path: 'Note.md', hash: 'file 2' } });
		}
	});
	const first = page.locator('.note-html input').first();
	await first.scrollIntoViewIfNeeded();
	const top = () => page.locator('.note-viewer').evaluate((it) => it.scrollTop);
	const before = await top();
	expect(before).toBeGreaterThan(500);
	await first.click();
	await expect(page.locator('.note-html input:enabled')).toHaveCount(0);
	expect(sent).toEqual([
		{ note_path: 'Note.md', task: { mark: 6, hash: 'line 6', alike: 1, note_hash: 'file 1' }, status: 'done' }
	]);
	release();
	await expect(first).toBeChecked();
	await expect(page.locator('.note-html input:enabled')).toHaveCount(2);
	expect(await top()).toBe(before);
	await first.click();
	await expect.poll(() => sent.length).toBe(2);
	expect(sent[1]).toMatchObject({ task: { note_hash: 'file 2' }, status: 'todo' });
});

test('each status has its box, and a click asks for the right change', async ({ page }) => {
	const sent: { status: string }[] = [];
	const html = TASK_BOX_CASES.map(({ character }, at) => {
		const checked = character === ' ' ? '' : ' checked=""';
		return `<li class="task-list-item" data-task="${character.trim()}"><input type="checkbox" class="task-list-item-checkbox"${checked} data-ns-mark="${KEY} ${at}"> a</li>`;
	});
	const tasks = TASK_BOX_CASES.map(({ character, group }, at) => ({ ...task(at, group), status_char: character }));
	const parts = [{ file: 'Note.md', frame: '', html: `<ul>${html.join('')}</ul>` }];
	await open(page, {
		page: (route) => route.fulfill({ json: { ...PAGE, parts, tasks } }),
		async toggle(route) {
			sent.push(route.request().postDataJSON());
			await route.fulfill({ json: { path: 'Note.md', hash: 'file 2' } });
		}
	});
	const boxes = page.locator('.note-html input');
	for (const [at, { character, box, next }] of TASK_BOX_CASES.entries()) {
		await expect(boxes.nth(at)).toBeEnabled();
		const shown = await boxes.nth(at).evaluate((it: HTMLInputElement) => (it.indeterminate ? 'dash' : it.checked ? 'tick' : 'empty'));
		expect(shown, character).toBe(box);
		await boxes.nth(at).click();
		await expect.poll(() => sent.length).toBe(at + 1);
		expect(sent[at].status, character).toBe(next);
	}
});

for (const [name, code, status, message, shown] of [
	['has changed', 'note_changed', 409, 'x', 'The note has changed, try again.'],
	['is read-only', 'note_read_only', 403, 'nothing was saved: Note.md is read-only', 'nothing was saved: Note.md is read-only']
] as const) {
	test(`a click on a task of a note that ${name} says so`, async ({ page }) => {
		const asked = await open(page, { toggle: (route) => route.fulfill({ status, json: { error: code, message } }) });
		const first = page.locator('.note-html input').first();
		await first.click();
		await expect(page.getByText(shown)).toBeVisible();
		await expect(first).toBeEnabled();
		await expect(first).not.toBeChecked();
		expect(asked.filter((path) => path.includes('/page/'))).toHaveLength(2);
	});
}

test('a busy daemon is asked again, and a refused page is shown as text', async ({ page }) => {
	const asked = await open(page, {
		async page(route, count) {
			const busy = { error: 'too_many_pages', message: 'busy' };
			if (count < 3) await route.fulfill({ status: 503, headers: { 'Retry-After': '1' }, json: busy });
			else await route.fulfill({ json: { refused: 'the page of the note would be too long' } });
		}
	});
	await expect(page.locator('.note-html')).toContainText('because the page of the note would be too long.');
	await expect(page.locator('.note-html pre')).toHaveText('the source');
	expect(asked.filter((path) => path.includes('/page/'))).toHaveLength(3);
});

for (const [name, isLate] of [['answer comes late', true], ['page is long', false]] as const) {
	test(`another note is chosen while the ${name}, and nothing of the first one is left`, async ({ page }) => {
		let release = () => {};
		const isReleased = new Promise<void>((done) => (release = done));
		const sent: unknown[] = [];
		const asked = await open(page, {
			isShown: !isLate,
			async page(route) {
				const isFirst = route.request().url().endsWith('/Note.md');
				if (isFirst && isLate) await isReleased;
				const html = `<ul>${box(6)}</ul>${`<p>${isFirst ? 'first' : 'second'}</p>`.repeat(isFirst && !isLate ? 100_000 : 1)}`;
				const parts = [{ file: isFirst ? 'Note.md' : 'Other.md', frame: '', html }];
				// The app does not wait for this one any more.
				await route.fulfill({ json: { ...PAGE, parts, tasks: [task(6)] } }).catch(() => {});
			},
			async toggle(route) {
				sent.push(route.request().postDataJSON());
				await route.fulfill({ json: { path: 'Other.md', hash: 'file 2' } });
			}
		});
		await expect.poll(() => asked.some((path) => path.endsWith('/page/Note.md')), { timeout: 60_000 }).toBe(true);
		await page.locator('.tab').filter({ hasText: 'Other' }).click();
		const note = page.locator('.note-html');
		await expect(note).toContainText('second');
		release();
		await page.waitForTimeout(500);
		await expect(note).toHaveText('Task 6second');
		await note.locator('input').click();
		await expect.poll(() => sent).toHaveLength(1);
		expect(sent[0]).toMatchObject({ note_path: 'Other.md' });
	});
}

/** The events of the daemon, as the test sends them. */
async function openWithEvents(page: Page, answers: Answers) {
	await fakeEvents(page);
	return open(page, answers);
}

const tell = (page: Page, type: string, path: string, more: Record<string, unknown> = {}) =>
	page.evaluate(
		(event) => {
			const { tell } = window as unknown as { tell: (data: string) => void };
			tell(JSON.stringify(event));
		},
		{ vault: 'made-up', timestamp: '', type, path, ...more }
	);
const loadsOf = (asked: string[]) => asked.filter((path) => path.includes('/page/')).length;
const topOf = (page: Page, text: string) =>
	page.locator('.note-html').getByText(text, { exact: true }).evaluate((it) => it.getBoundingClientRect().top);

test('a change on the disk is shown, and the reader stays where they are', async ({ page }) => {
	let more = '';
	const lines = Array.from({ length: 200 }, (_, at) => `<p>line ${at}</p>`).join('');
	const callout = `<div class="callout is-collapsible" data-callout="tip" data-callout-fold="+"><div class="callout-title"><div class="callout-title-inner">Tip</div><div class="callout-fold"></div></div><div class="callout-content"><p>hidden text</p></div></div>`;
	const asked = await openWithEvents(page, {
		page: (route, count) =>
			route.fulfill({
				json: {
					// Another one each time, as from the daemon.
					...JSON.parse(JSON.stringify(PAGE).replaceAll(KEY, `key${count}`)),
					parts: [
						{ file: 'Note.md', frame: '', html: `${callout}${EMBED.replace(KEY, `key${count}`)}${lines}` },
						{ file: 'in/Other.md', frame: FRAME, html: `<p>other</p>${more}` }
					],
					tasks: []
				}
			})
	});
	const note = page.locator('.note-html');
	await note.getByText('Tip').click();
	await expect(note.getByText('hidden text')).toBeHidden();
	await note.getByText('line 150', { exact: true }).evaluate((it) => it.scrollIntoView());
	await page.evaluate(() => Object.assign(document.querySelector('.note-html > p')!, { isOld: true }));
	const isOld = () => page.evaluate(() => 'isOld' in document.querySelector('.note-html > p')!);
	const before = await topOf(page, 'line 150');
	const loads = loadsOf(asked);

	// Neither of them is on the page, and the note is as the page has it.
	await tell(page, 'note.updated', 'Third.md', { hash: 'x' });
	await tell(page, 'note.created', 'Other.md', { hash: 'x' });
	await tell(page, 'note.updated', 'Note.md', { hash: 'file 1' });
	await page.waitForTimeout(700);
	expect(loadsOf(asked)).toBe(loads);

	// Loaded, but nothing is new.
	await tell(page, 'note.updated', 'in/Other.md', { hash: 'x' });
	await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
	await page.waitForTimeout(300);
	expect(await isOld()).toBe(true);

	more = '<p>something new</p>'.repeat(20);
	for (let i = 0; i < 20; i += 1) await tell(page, 'note.updated', 'in/Other.md', { hash: `${i}` });
	await expect(note.getByText('something new')).toHaveCount(20);
	expect(loadsOf(asked)).toBe(loads + 2);
	expect(await isOld()).toBe(false);
	await expect(note.getByText('hidden text')).toBeHidden();
	expect(Math.abs((await topOf(page, 'line 150')) - before)).toBeLessThan(2);
});

test('a note that changes all the time is shown now and then', async ({ page }) => {
	const asked = await openWithEvents(page, {
		page: (route, count) => route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts: [{ file: 'Note.md', frame: '', html: `<p>${count}</p>` }] } })
	});
	const seen = await page.evaluate(async () => {
		const { tell } = window as unknown as { tell: (data: string) => void };
		const element = document.querySelector('.note-html')!;
		const texts = new Set<string>();
		new MutationObserver(() => texts.add(element.textContent!)).observe(element, { childList: true, subtree: true });
		for (let i = 0; i < 60; i += 1) {
			const event = { vault: 'made-up', type: 'note.updated', path: 'Note.md', hash: `${i}` };
			tell(JSON.stringify(event));
			await new Promise((done) => setTimeout(done, 100));
		}
		return [...texts];
	});
	expect(seen.length).toBeGreaterThanOrEqual(2);
	expect(loadsOf(asked)).toBeLessThanOrEqual(6);
	// The page is never empty.
	expect(seen).not.toContain('');
});

test('sound goes on after a change, and after a new start of the daemon', async ({ page, browserName }) => {
	const [rate, seconds] = [8000, 60];
	const wave = Buffer.alloc(44 + rate * seconds, 128);
	wave.write('RIFF', 0);
	wave.writeUInt32LE(wave.length - 8, 4);
	wave.write('WAVEfmt ', 8);
	wave.writeUInt32LE(16, 16);
	for (const [at, value] of [[20, 1], [22, 1], [32, 1], [34, 8]]) wave.writeUInt16LE(value, at);
	for (const at of [24, 28]) wave.writeUInt32LE(rate, at);
	wave.write('data', 36);
	wave.writeUInt32LE(rate * seconds, 40);
	let [proof, text] = ['one', 'first'];
	const asked = await openWithEvents(page, {
		page: (route, count) => {
			const html = `<p>${text}</p><audio controls="" src="/api/v/made-up/file/a.wav?k=${proof}"></audio>`;
			return route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts: [{ file: 'Note.md', frame: '', html }] } });
		}
	});
	const files: (string | null)[] = [];
	await page.route('**/file/a.wav*', async (route) => {
		const k = new URL(route.request().url()).searchParams.get('k');
		files.push(k);
		if (k !== proof) return route.fulfill({ status: 403 });
		const [, from, to] = /bytes=(\d+)-(\d*)/.exec((await route.request().headerValue('range')) ?? '') ?? [];
		const headers = { 'Content-Type': 'audio/wav', 'Accept-Ranges': 'bytes', 'Access-Control-Allow-Origin': '*' };
		if (from === undefined) return route.fulfill({ headers, body: wave });
		const end = Math.min(to ? Number(to) + 1 : wave.length, wave.length);
		const range = { 'Content-Range': `bytes ${from}-${end - 1}/${wave.length}` };
		return route.fulfill({ status: 206, headers: { ...headers, ...range }, body: wave.subarray(Number(from), end) });
	});
	const note = page.locator('.note-html');
	const player = note.locator('audio');
	await player.evaluate(async (it: HTMLAudioElement) => {
		Object.assign(it, { isOld: true, muted: true, pauses: 0, loads: 0 });
		it.addEventListener('pause', () => ((it as unknown as { pauses: number }).pauses += 1));
		it.load();
		await it.play();
		it.currentTime = 20;
		it.addEventListener('emptied', () => ((it as unknown as { loads: number }).loads += 1));
	});
	const state = () =>
		player.evaluate((it: HTMLAudioElement) => {
			const { isOld, pauses, loads } = it as unknown as { isOld: boolean; pauses: number; loads: number };
			return { isOld, pauses, loads, isPaused: it.paused, isThere: it.currentTime >= 20 };
		});
	const goesOn = { isOld: true, isPaused: false, isThere: true };
	await expect.poll(state).toMatchObject(goesOn);
	text = 'second';
	await tell(page, 'note.updated', 'Note.md', { hash: 'x' });
	await expect(note).toContainText('second');
	expect(await state()).toMatchObject({ ...goesOn, pauses: 0, loads: 0 });

	proof = 'two';
	const loads = loadsOf(asked);
	await page.evaluate(() => (window as unknown as { disconnect: () => void }).disconnect());
	await expect.poll(() => loadsOf(asked), { timeout: 15_000 }).toBe(loads + 1);
	await expect(player).toHaveAttribute('src', /k=two$/);
	await expect.poll(state).toMatchObject(goesOn);
	expect(files.at(-1)).toBe('two');
	// It has the new file, plays and is where it was. In WebKit here the time of a player that plays sometimes stands still after it was
	// moved and loaded again, on a page without the app, too.
	await expect.poll(() => player.evaluate((it: HTMLAudioElement) => it.readyState)).toBeGreaterThan(2);
	expect(await state()).toMatchObject(goesOn);
	if (browserName === 'webkit') return;
	const at = await player.evaluate((it: HTMLAudioElement) => it.currentTime);
	await expect.poll(() => player.evaluate((it: HTMLAudioElement) => it.currentTime)).toBeGreaterThan(at);
});

test('the page stays if the daemon cannot give the new one', async ({ page }) => {
	let isDown = false;
	const asked = await openWithEvents(page, {
		page: (route) => (isDown ? route.fulfill({ status: 500, json: { error: 'broken', message: 'x' } }) : route.fulfill({ json: PAGE }))
	});
	isDown = true;
	const loads = loadsOf(asked);
	await tell(page, 'note.updated', 'Note.md', { hash: 'x' });
	await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
	await page.waitForTimeout(300);
	await expect(page.locator('.note-html')).toContainText('the other');
	await expect(page.locator('.note-html input:enabled')).toHaveCount(2);
});

/** A page of tasks, whose place is their number in the list and whose hash is their text. */
function openTasks(page: Page, now: { tasks: string[] }, sent: unknown[]) {
	const alike = (text: string) => now.tasks.filter((it) => it === text).length;
	const item = (text: string, at: number) =>
		`<li class="task-list-item" data-task=""><input type="checkbox" class="task-list-item-checkbox" data-ns-mark="${KEY} ${at}"> ${text}</li>`;
	return openWithEvents(page, {
		page: (route, count) => {
			const html = `<ul>${now.tasks.map(item).join('')}</ul>`;
			const tasks = now.tasks.map((text, at) => ({ ...task(at), hash: text, alike: alike(text) }));
			return route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts: [{ file: 'Note.md', frame: '', html }], tasks } });
		},
		async toggle(route) {
			sent.push(route.request().postDataJSON());
			await route.fulfill({ json: { path: 'Note.md', hash: 'file 9' } });
		}
	});
}

test('the focus stays on a task only if nothing above it has changed', async ({ page }) => {
	const [now, sent] = [{ tasks: ['One', 'Review', 'Review'] }, [] as unknown[]];
	await openTasks(page, now, sent);
	const boxes = page.locator('.note-html input');
	const change = async (tasks: string[]) => {
		now.tasks = tasks;
		await tell(page, 'note.updated', 'Note.md', { hash: tasks.join() });
		await expect(boxes).toHaveCount(tasks.length);
	};
	await boxes.nth(1).focus();
	await change(['One', 'Review', 'Review', 'New']);
	await expect(boxes.nth(1)).toBeFocused();
	// It can be the other one now. A key that comes then changes none.
	await change(['Two', 'Review', 'Review', 'One', 'New']);
	await expect(page.locator('.note-html')).toBeFocused();
	await page.keyboard.press('Space');
	await page.waitForTimeout(300);
	expect(sent).toEqual([]);
	await boxes.nth(3).focus();
	await page.keyboard.press('Space');
	await expect.poll(() => sent).toHaveLength(1);
	expect(sent[0]).toMatchObject({ task: { mark: 3, hash: 'One', note_hash: 'file 3' } });
	// After a click with the keyboard it is where it was.
	await expect(boxes.nth(3)).toBeEnabled();
	await expect(boxes.nth(3)).toBeFocused();
});

test('the focus is where the reader went while the page was loaded', async ({ page }) => {
	let release = () => {};
	const isReleased = new Promise<void>((done) => (release = done));
	const asked = await openWithEvents(page, {
		async page(route, count) {
			if (count > 1) await isReleased;
			const html = `<ul>${box(6)}${box(20)}</ul><p>version ${count}</p>`;
			const parts = [{ file: 'Note.md', frame: '', html }];
			await route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts, tasks: [task(6), task(20)] } });
		}
	});
	const [note, loads] = [page.locator('.note-html'), loadsOf(asked)];
	await note.locator('input').first().focus();
	await tell(page, 'note.updated', 'Note.md', { hash: 'x' });
	await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
	await note.locator('input').last().focus();
	release();
	await expect(note).toContainText('version 2');
	await expect(note.locator('input').last()).toBeFocused();
});

test('a key or a button that was pressed on the page before does not count for the new one', async ({ page }) => {
	const [now, sent] = [{ tasks: ['One', 'Two'] }, [] as unknown[]];
	await openTasks(page, now, sent);
	const boxes = page.locator('.note-html input');
	const change = async (more: string) => {
		now.tasks = [...now.tasks, more];
		await tell(page, 'note.updated', 'Note.md', { hash: more });
		await expect(boxes).toHaveCount(now.tasks.length);
	};
	await boxes.first().focus();
	await page.keyboard.down('Space');
	await change('Three');
	await expect(boxes.first()).toBeFocused();
	await page.keyboard.up('Space');
	await boxes.first().hover();
	await page.mouse.down();
	await change('Four');
	await page.mouse.up();
	await page.waitForTimeout(500);
	expect(sent).toEqual([]);
	await page.keyboard.press('Space');
	await expect.poll(() => sent).toHaveLength(1);
});

test.describe('a page with a picture is loaded again when the picture goes', () => {
	const html = '<p>a picture <span class="internal-embed image-embed is-loaded" src="in/chart.png"><img src="in/chart.png"></span></p>';
	const list = (title: string, other_files?: string[]) => [
		{ path: 'Note.md', title: 'Note', tags: [] },
		{ path: 'Like.md', title, tags: [], other_files }
	];
	const picture = ['in/chart.png'];
	const cases: [string, object[], object[], string][] = [
		['alone', list('chart.png', picture), list('chart.png'), 'note.updated'],
		['with the note that has its title', list('chart.png', picture), list('').slice(0, 1), 'note.deleted'],
		['and the title as well', list('chart.png', picture), list('other'), 'note.updated'],
		['and a note gets its name as the title', list('other'), list('chart.png'), 'note.updated']
	];
	for (const [name, before, after, type] of cases) {
		for (const order of ['the list comes first', 'the event comes first']) {
			test(`${name}, ${order}`, async ({ page }) => {
				let notes: object[] | Promise<object[]> = before;
				const asked = await openWithEvents(page, {
					notes: () => notes,
					page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } })
				});
				const loads = loadsOf(asked);
				await tell(page, 'note.updated', 'Another.md', { hash: 'x' });
				await page.waitForTimeout(700);
				expect(loadsOf(asked)).toBe(loads);

				if (order === 'the list comes first') {
					notes = after;
					// Any event brings the list.
					await tell(page, 'note.updated', 'Another.md', { hash: 'y' });
					await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
				} else {
					notes = new Promise((done) => setTimeout(() => done(after), 1000));
				}
				await tell(page, type, 'Like.md', { hash: 'x' });
				await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
				await page.waitForTimeout(700);
				expect(loadsOf(asked)).toBe(loads + 1);
			});
		}
	}

	/** What the daemon answers after the picture is gone, one event after the other, and how often the page is asked for in all. */
	const [before, after] = [list('chart.png', picture), list('chart.png')];
	type Step = { notes: object[] | number; hasPage: boolean; late?: 'list' | 'page'; loads: number; isGone: boolean };
	const answered: [string, Step[]][] = [
		['the list fails', [{ notes: 503, hasPage: true, loads: 1, isGone: true }, { notes: after, hasPage: true, loads: 2, isGone: true }, { notes: [...after], hasPage: true, loads: 2, isGone: true }]],
		['the page fails', [{ notes: after, hasPage: false, loads: 1, isGone: false }, { notes: [...after], hasPage: true, loads: 2, isGone: true }, { notes: [...after], hasPage: true, loads: 2, isGone: true }]],
		['both fail', [{ notes: 503, hasPage: false, loads: 1, isGone: false }, { notes: after, hasPage: true, loads: 2, isGone: true }]],
		['both fail, and the list is as before', [{ notes: 503, hasPage: false, loads: 1, isGone: false }, { notes: before, hasPage: true, loads: 2, isGone: true }]],
		['the list is late', [{ notes: after, hasPage: true, late: 'list', loads: 1, isGone: true }]],
		['the page is late', [{ notes: after, hasPage: true, late: 'page', loads: 1, isGone: true }, { notes: [...after], hasPage: true, loads: 1, isGone: true }]]
	];
	test('but not because the first list comes after the page', async ({ page }) => {
		const listed = page.waitForResponse(/\/notes$/, { timeout: 90_000 });
		const asked = await openWithEvents(page, {
			async notes() {
				await new Promise((done) => setTimeout(done, 3000));
				return before;
			},
			page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } })
		});
		await listed;
		await page.waitForTimeout(1500);
		expect(loadsOf(asked)).toBe(1);
	});

	for (const [name, steps] of answered) {
		test(name, async ({ page }) => {
			let step: Step | null = null;
			const wait = (isIt: boolean) => new Promise((done) => setTimeout(done, isIt ? 1000 : 0));
			const asked = await openWithEvents(page, {
				async notes() {
					const now = step;
					await wait(now?.late === 'list');
					return now?.notes ?? before;
				},
				async page(route) {
					const now = step;
					await wait(now?.late === 'page');
					if (now && !now.hasPage) return route.fulfill({ status: 503, json: { error: 'made up' } });
					const text = now ? '<p>no picture <span class="internal-embed file-embed mod-empty" src="in/chart.png">gone</span></p>' : html;
					return route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html: text }], tasks: [] } });
				}
			});
			const image = page.locator('.note-html img');
			await expect(image).toHaveCount(1);
			const loads = loadsOf(asked);
			for (const now of steps) {
				step = now;
				await tell(page, 'note.updated', 'Like.md', { hash: 'x' });
				await expect.poll(() => loadsOf(asked)).toBe(loads + now.loads);
				await expect(image).toHaveCount(now.isGone ? 0 : 1);
				// Nobody asks again and again.
				await page.waitForTimeout(now.late ? 2500 : 1500);
				expect(loadsOf(asked)).toBe(loads + now.loads);
			}
		});
	}
});

test('a change of an embedded note counts also while the page is loaded after a click', async ({ page }) => {
	let [other, release] = ['version one', () => {}];
	const isReleased = new Promise<void>((done) => (release = done));
	const asked = await openWithEvents(page, {
		async page(route, count) {
			const parts = [PAGE.parts[0], { ...PAGE.parts[1], html: `<p>${other}</p>` }];
			if (count === 2) await isReleased;
			await route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts } });
		}
	});
	const loads = loadsOf(asked);
	await page.locator('.note-html input').first().click();
	await expect.poll(() => loadsOf(asked)).toBe(loads + 1);
	other = 'version two';
	await tell(page, 'note.updated', 'Other.md', { hash: 'x' });
	release();
	await expect(page.locator('.note-html')).toContainText('version two');
	await expect(page.locator('.note-html input:enabled')).toHaveCount(2);
});

test('a large page never blocks the window for long when it is loaded again', async ({ page }) => {
	const callout = `<div class="callout is-collapsible"><div class="callout-title"><div class="callout-title-inner">Title</div><div class="callout-fold"></div></div><div class="callout-content"><p>Body</p></div></div>`;
	const kinds = {
		callouts: `<div>${callout.repeat(16_667)}</div>`,
		tasks: `<ul>${Array.from({ length: 3000 }, (_, at) => box(at + 1)).join('')}</ul>`,
		links: `<div>${'<p>to <a class="internal-link" data-href="b">b</a></p>'.repeat(16_667)}</div>`,
		code: `<div>${'<pre><code class="language-js">let a = 1;</code></pre>'.repeat(3000)}</div>`
	};
	/** What each of them says. */
	const contents: Record<string, [selector: string, texts: string[]]> = {
		callouts: ['.callout', Array(16_667).fill('TitleBody')],
		tasks: ['.task-list-item', Array.from({ length: 3000 }, (_, at) => `Task ${at + 1}`)],
		links: ['p:has(> .internal-link)', Array(16_667).fill('to b')],
		code: ['pre > code', Array(3000).fill('let a = 1;')]
	};
	let [html, text] = [kinds.tasks, 'before'];
	await openWithEvents(page, {
		page: (route, count) =>
			route.fulfill({ json: { ...PAGE, hash: `file ${count}`, parts: [{ file: 'Note.md', frame: '', html: `${html}<p id="last">${text}</p>` }], tasks: [] } })
	});
	test.setTimeout(600_000);
	const busy = new Busy(page);
	for (const [name, value] of Object.entries(kinds)) {
		for (const step of ['first', 'again']) {
			[html, text] = [value, `${name} ${step}`];
			const viewer = page.locator('.note-viewer');
			await viewer.evaluate((it) => (it.scrollTop = it.scrollHeight / 2));
			await busy.start();
			await tell(page, 'note.updated', 'Note.md', { hash: text });
			// `expect` looks at the whole page for each try, which would be what is measured.
			const isThere = (text: string) => document.querySelector('.note-html #last')?.textContent === text;
			await page.waitForFunction(isThere, text, { timeout: 90_000, polling: 200 });
			await page.waitForTimeout(300);
			const { most, gap } = await busy.end(text);
			const [selector, texts] = contents[name];
			const others = await page.evaluate(
				({ selector, texts }) => {
					const found = [...document.querySelectorAll(`.note-html ${selector}`)].map((it) => it.textContent!.trim());
					return { count: found.length, wrong: texts.filter((text, at) => found[at] !== text).length };
				},
				{ selector, texts }
			);
			expect(others, text).toEqual({ count: texts.length, wrong: 0 });
			// Without stretches it is some seconds, or many.
			expect.soft(gap, text).toBeLessThan(LONGEST_GAP);
			expect.soft(most, text).toBeGreaterThan(0);
			// Of 150,000. A page that takes the place of another one comes in larger parts.
			if (name === 'callouts') expect.soft(most, text).toBeLessThan(90_000);
		}
	}
});

test('a paragraph that is shown in blocks is copied as it is', async ({ page }) => {
	const [arabic, russian] = ['\u0628\u0639\u0636 \u0627\u0644\u0643\u0644\u0645\u0627\u062a ', '\u0441\u043b\u043e\u0432\u043e '].map((some) => some.repeat(12_000).trim());
	const lines = Array.from({ length: 5000 }, (_, at) => `line ${at}`);
	const html = `<p>first</p><p>${arabic} <b>${russian}</b> end</p><p id="log">${lines.join('<br>')}</p><p>last</p>`;
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } }) });
	const note = page.locator('.note-html');
	// Such a page comes in parts, and a computer can be busy.
	await expect(note.getByText('last')).toBeVisible({ timeout: 30_000 });
	const copy = (from: string, to: string) =>
		note.evaluate((element, [from, to]) => {
			const [first, last] = [from, to].map((name) => element.querySelector(name)!);
			getSelection()!.setBaseAndExtent(first, 0, last, last.childNodes.length);
			const before = [getSelection()!.anchorNode, getSelection()!.focusNode];
			const clipboardData = new DataTransfer();
			first.dispatchEvent(new ClipboardEvent('copy', { clipboardData, bubbles: true, cancelable: true }));
			const isKept = getSelection()!.anchorNode === before[0] && getSelection()!.focusNode === before[1];
			return { isKept, text: clipboardData.getData('text/plain') };
		}, [from, to]);
	expect(await note.locator('p > div').count()).toBeGreaterThan(5);
	expect(await note.locator('p > b > div').count()).toBeGreaterThan(1);
	const all = await copy('p:first-child', 'p:last-child');
	expect(all.isKept).toBe(true);
	expect(all.text.replace(/\n+/g, '\n').trim() === ['first', `${arabic} ${russian} end`, ...lines, 'last'].join('\n')).toBe(true);
	const some = await copy('p:nth-child(2)', 'p:nth-child(2)');
	expect(some.text.trim() === `${arabic} ${russian} end`).toBe(true);
});

test('lines, cells and code in blocks are copied as they are', async ({ page }) => {
	const words = '\u0441\u043b\u043e\u0432\u043e '.repeat(30_000).trim();
	const items = Array.from({ length: 6 }, (_, line) => Array.from({ length: 999 + (line % 3) }, (_, at) => `x${line}-${at}`));
	const code = Array.from({ length: 30_000 }, (_, at) => `${'  '.repeat(at % 3)}\u0441\u043b\u043e\u0432\u043e ${at}`);
	const parts = {
		items: `<p id="items">${items.map((line) => line.map((it) => `<b>${it}</b> `).join('')).join('<br>')}</p>`,
		bold: `<p id="bold">${items.map((line) => line.map((it) => `<b>${it}</b> `).join('')).join('<b> <br></b>')}</p>`,
		table: `<table id="table"><tbody><tr><td>${words}</td><td>next</td></tr><tr><td>a</td><td>b</td></tr></tbody></table>`,
		code: `<pre id="few"><code>${code.slice(0, 100).join('\n')}\n</code></pre><pre id="code"><code>${code.join('\n')}\n</code></pre>`,
		field: `<p><textarea>${words}</textarea></p>`,
		// In no element, so it comes to the page in several pieces.
		loose: `${`${words} <i>and</i> `.repeat(6)}<i id="end">end</i>`
	};
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html: Object.values(parts).join('') }], tasks: [] } }) });
	const note = page.locator('.note-html');
	await expect(note.locator('#end')).toBeVisible({ timeout: 30_000 });
	const copied = await note.evaluate((element) => {
		const copy = (from: Node, to: Node) => {
			const range = document.createRange();
			range.setStartBefore(from);
			range.setEndAfter(to);
			getSelection()!.removeAllRanges();
			getSelection()!.addRange(range);
			const clipboardData = new DataTransfer();
			element.dispatchEvent(new ClipboardEvent('copy', { clipboardData, bubbles: true, cancelable: true }));
			return clipboardData.getData('text/plain').trim();
		};
		const of = (id: string) => copy(element.querySelector(id)!.firstChild!, element.querySelector(id)!.lastChild!);
		const paragraph = element.querySelector('textarea')!.closest('p')!;
		return { items: of('#items'), bold: of('#bold'), table: of('#table'), code: of('#code code'), loose: copy(paragraph.nextSibling!, element.lastChild!) };
	});
	expect(await note.locator('#items > div').count()).toBeGreaterThan(5);
	expect(copied.items.split('\n').map((line) => line.trim())).toEqual(items.map((line) => line.join(' ')));
	expect(copied.bold.split('\n').map((line) => line.trim())).toEqual(items.map((line) => line.join(' ')));
	expect(await note.locator('td > div').count()).toBeGreaterThan(1);
	expect(copied.table.replace(words, 'WORDS').replace(/\n+/g, '\n')).toBe('WORDS\tnext\na\tb');
	expect(await note.locator('#code div').count()).toBeGreaterThan(2);
	expect(copied.code === code.join('\n')).toBe(true);
	expect(copied.loose.split('\n').length).toBe(1);
	expect(copied.loose === `${`${words} and `.repeat(6)}end`).toBe(true);
	expect(await note.locator('textarea').evaluate((it) => (it as HTMLTextAreaElement).value)).toBe(words);
	// A line of code is as high as in a short block, whose padding and border are there only once.
	const heights = await note.evaluate((element) => ['#few', '#code'].map((id) => element.querySelector(`${id} code`)!.getBoundingClientRect().height));
	const tops = await note.locator('#few').evaluate((it) => it.clientHeight - parseFloat(getComputedStyle(it).paddingTop) * 2);
	expect(Math.abs(heights[1] / 30_000 - tops / 100)).toBeLessThan(0.05);
});

test('a cell beside a very long one is copied as beside a short one', async ({ page }) => {
	const cells = [
		...['normal', 'pre', 'pre-wrap', 'break-spaces', 'pre-line'].map((value) => `<td style="white-space: ${value}">  indented  twice\n  again</td>`),
		...['pre', 'pre-line'].map((value) => `<td><code style="white-space: ${value}">  indented</code> code</td>`),
		...['<td><pre>  indented\n  twice</pre></td>', '<td>  a <b> b </b></td>', '<td><br>  after a line</td>']
	];
	const html = cells.flatMap((cell) => ['\u0441\u043b\u043e\u0432\u043e '.repeat(30_000), 'x'].map((first) => `<table><tbody><tr><td>${first}</td>${cell}</tr></tbody></table>`)).join('');
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html: `${html}<p id="last">last</p>` }], tasks: [] } }) });
	const note = page.locator('.note-html');
	await expect(note.locator('#last')).toBeVisible({ timeout: 60_000 });
	const copied = await note.evaluate((element) =>
		[...element.querySelectorAll('tr')].map((row) => {
			getSelection()!.setBaseAndExtent(row, 0, row, 2);
			const clipboardData = new DataTransfer();
			const event = new ClipboardEvent('copy', { clipboardData, bubbles: true, cancelable: true });
			element.dispatchEvent(event);
			// The browser copies what is not parted.
			const text = event.defaultPrevented ? clipboardData.getData('text/plain') : getSelection()!.toString();
			const rest = text.replace(/^[x\u0430-\u044f ]+/, '');
			// A browser also has a line break before and after a `<pre>`.
			return { isParted: event.defaultPrevented, rest: row.querySelector('pre') ? rest.replace(/^\t\n/, '\t').trimEnd() : rest };
		})
	);
	for (const [at, cell] of cells.entries()) {
		const [long, short] = [copied[at * 2], copied[at * 2 + 1]];
		expect.soft([long.isParted, short.isParted], cell).toEqual([true, false]);
		expect.soft(long.rest, cell).toBe(short.rest);
	}
	expect(copied[2].rest).toMatch(/^\t  indented  twice\n  again/);
});

test('a line stays a line in a long paragraph, and bullets are next to their text', async ({ page }) => {
	const lines = (count: number) => `<p dir="auto">${Array.from({ length: count }, (_, at) => `line ${at}`).join('<br>')}</p>`;
	const task = (text: string, before = '') => `<ul><li class="task-list-item" dir="auto">${before}<input type="checkbox" class="task-list-item-checkbox"> ${text}</li></ul>`;
	const html = lines(1000) + lines(6000) + task('one') + task('\u05d0\u05d1') + task('<b>x</b> '.repeat(5000));
	await open(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } }) });
	const note = page.locator('.note-html');
	await expect(note.locator('li')).toHaveCount(3, { timeout: 30_000 });
	const [few, many] = await note.locator(':scope > p').evaluateAll((all) => all.map((it) => it.getBoundingClientRect().height));
	expect(await note.locator('p > div').count()).toBeGreaterThan(2);
	expect(Math.abs(many / few - 6)).toBeLessThan(0.02);
	const items = await note.locator('li').evaluateAll((all) =>
		all.map((item) => {
			const [list, own] = [item.parentElement!.getBoundingClientRect(), item.getBoundingClientRect()];
			const isRight = getComputedStyle(item).direction === 'rtl';
			const box = item.querySelector('input')!;
			return { isRight, room: isRight ? list.right - own.right : own.left - list.left, gap: getComputedStyle(box).marginInlineEnd, isParted: box.parentElement !== item };
		})
	);
	expect(items.map(({ isRight }) => isRight)).toEqual([false, true, false]);
	expect(items.map(({ isParted }) => isParted)).toEqual([false, false, true]);
	for (const { room } of items) expect(room).toBeGreaterThan(15);
	expect(new Set(items.map(({ gap }) => gap)).size).toBe(1);
	expect(items[0].gap).not.toBe('0px');
});

test('a link goes to its heading or block, in another note and in the same one', async ({ page }) => {
	const link = (to: string) => `<a data-href="${to}" href="${to}" class="internal-link">to ${to}</a>`;
	const lines = (count: number) => Array.from({ length: count }, (_, at) => `<p>line ${at}</p>`).join('');
	const places: Record<string, string> = { Far: 'h2', Folded: 'h3', '^id': 'p' };
	const asked: string[] = [];
	await openWithEvents(page, {
		page: (route) => {
			const url = new URL(route.request().url());
			const [at, name] = [url.searchParams.get('at'), decodeURIComponent(url.pathname).split('/').at(-1)!];
			asked.push(name + url.search);
			const start = (place: string) => `<${places[place]}${at === place ? ` data-ns-at="${KEY}"` : ''}>`;
			const callout = `<div class="callout is-collapsible is-collapsed" data-callout="tip" data-callout-fold="-"><div class="callout-title"><div class="callout-title-inner">Tip</div><div class="callout-fold is-collapsed"></div></div><div class="callout-content" style="display: none;">${start('Folded')}Folded</h3></div></div>`;
			const links = ['Other#Far', 'Other#Nowhere', '#^id', '#Folded'].map(link).join(' ');
			const html = `<p>${links}</p>${lines(200)}${start('Far')}Far</h2>${lines(200)}${callout}${lines(200)}${start('^id')}a block</p>${EMBED}${lines(200)}`;
			const parts = [
				{ file: name, frame: '', html },
				{ file: 'Other.md', frame: FRAME, html: `<p>${link('#Far')}</p>` }
			];
			return route.fulfill({ json: { ...PAGE, parts, hash: name, tasks: [] } });
		}
	});
	const note = page.locator('.note-html');
	/** How far below the top of the window it is. The page can be replaced in the meantime. */
	const below = (text: string) =>
		note.getByText(text, { exact: true }).evaluate((it) => it.getBoundingClientRect().top - (it.closest('.note-viewer')?.getBoundingClientRect().top ?? Infinity));
	const isAtTop = async (text: string) => expect.poll(async () => Math.abs(await below(text))).toBeLessThan(30);

	// In the note that is shown. It stays the same page.
	await note.getByText('to #^id').click();
	await isAtTop('a block');
	expect(asked).toEqual(['Note.md', 'Note.md?at=%5Eid']);
	await page.locator('.note-viewer').evaluate((it) => (it.scrollTop = 0));
	await note.getByText('to #Folded').click();
	await isAtTop('Folded');
	await expect(note.getByText('Folded', { exact: true })).toBeVisible();

	// From an embedded note, whose link means that one.
	await note.getByText('to #Far', { exact: true }).click();
	await expect.poll(() => asked.at(-1)).toBe('Other.md?at=Far');
	await isAtTop('Far');

	// Also if the reader was there before.
	await page.locator('.note-viewer').evaluate((it) => (it.scrollTop = 0));
	await note.getByText('to Other#Far').click();
	await isAtTop('Far');
	expect(asked.filter((it) => it === 'Other.md?at=Far')).toHaveLength(2);

	// What is not there: the start of the note, as for a link without a place.
	await page.locator('.note-viewer').evaluate((it) => (it.scrollTop = 0));
	await note.getByText('to Other#Nowhere').click();
	await expect.poll(() => asked.at(-1)).toBe('Other.md?at=Nowhere');
	await page.waitForTimeout(500);
	expect(await page.locator('.note-viewer').evaluate((it) => it.scrollTop)).toBe(0);
});

test('a link to the end of a large page does not block the window for long', async ({ page }) => {
	const callout = (text: string, start = '<p>') =>
		`<div class="callout is-collapsible is-collapsed" data-callout-fold="-"><div class="callout-title"><div class="callout-title-inner">Title</div><div class="callout-fold is-collapsed"></div></div><div class="callout-content" style="display: none;">${start}${text}</p></div></div>`;
	const link = '<p><a class="internal-link" data-href="#^id" href="#^id">to the end</a></p>';
	await openWithEvents(page, {
		page: (route) => {
			const at = new URL(route.request().url()).searchParams.get('at');
			const last = callout('the end', at === '^id' ? `<p data-ns-at="${KEY}">` : '<p>');
			const html = `${link}<div>${callout('Body').repeat(16_667)}${last}</div>`;
			return route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } });
		}
	});
	test.setTimeout(300_000);
	const isThere = () => document.querySelectorAll('.note-html .callout').length === 16_668;
	await page.waitForFunction(isThere, undefined, { timeout: 90_000, polling: 200 });
	const busy = new Busy(page);
	await busy.start();
	await page.evaluate(() => document.querySelector<HTMLElement>('.note-html .internal-link')!.click());
	// Whether the place is on the screen is looked at later, as that takes time too.
	const hasGone = () => document.querySelector('.note-viewer')!.scrollTop > 0;
	await page.waitForFunction(hasGone, undefined, { timeout: 90_000, polling: 200 });
	const { gap } = await busy.end('to the end');
	expect(gap).toBeLessThan(LONGEST_GAP);
	await expect(page.locator('.note-html .callout:not(.is-collapsed)')).toHaveCount(1);
	await expect(page.getByText('the end', { exact: true })).toBeInViewport();
});

test('a link to a diagram goes to its source', async ({ page }) => {
	const lines = '<p>line</p>'.repeat(200);
	await openWithEvents(page, {
		page: (route) => {
			const at = new URL(route.request().url()).searchParams.has('at') ? ` data-ns-at="${KEY}"` : '';
			const link = '<p><a data-href="#^chart" href="#^chart" class="internal-link">to the chart</a></p>';
			const html = `${link}${lines}<div${at} class="mermaid node-insert-event">graph TD; A--&gt;B</div>${lines}`;
			return route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } });
		}
	});
	await page.locator('.note-html').getByText('to the chart').click();
	await expect(page.locator('.note-html pre')).toBeInViewport();
});

test('a link to a place of a note that is not open leads there in the editor, but only once', async ({ page }) => {
	const text = `${'line\n'.repeat(200)}## Far\n${'line\n'.repeat(200)}`;
	const asked: string[] = [];
	let answered = Promise.resolve();
	await openWithEvents(page, {
		body: (path) => (path.endsWith('/Third.md') ? text : 'the source'),
		page: async (route) => {
			const url = new URL(route.request().url());
			if (!url.pathname.endsWith('/Third.md')) {
				const html = '<p><a data-href="Third#Far" href="Third#Far" class="internal-link">to Far</a></p>';
				return route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } });
			}
			asked.push(url.search);
			await answered;
			return route.fulfill({ json: { ...PAGE, hash: 'h', tasks: [], lines_below: 201 } });
		}
	});
	await page.locator('.note-html').getByText('to Far').click();
	const heading = page.locator('.cm-line', { hasText: 'Far' });
	await expect(heading).toBeInViewport();
	await expect(page.getByText(/Ln 201, Col 1/)).toBeVisible();
	expect(asked).toEqual(['?at=Far']);

	// Opened again without a link.
	await page.locator('.tab', { hasText: 'Other' }).click();
	await expect(page.locator('.cm-editor')).toHaveCount(0);
	await page.locator('.tab', { hasText: 'Third' }).click();
	await expect(page.locator('.cm-line').first()).toHaveText('line');
	await expect(heading).toHaveCount(0);
	expect(asked).toHaveLength(1);

	// Whoever is somewhere else by then stays there.
	let answer = () => {};
	answered = new Promise((resolve) => (answer = resolve));
	await page.locator('.tab', { hasText: 'Note' }).click();
	await page.locator('.note-html').getByText('to Far').click();
	await expect.poll(() => asked.length).toBe(2);
	await page.locator('.cm-line').nth(2).click();
	const response = page.waitForResponse(/Third\.md\?at=/);
	answer();
	await (await response).finished();
	await page.waitForTimeout(300);
	await expect(page.getByText(/Ln 3, /)).toBeVisible();
	await expect(heading).toHaveCount(0);
});

const FAR = [...Array(199).fill('line'), '', '## Far', ...Array(200).fill('line')];
const far = (page: Page) => page.locator('.cm-line', { hasText: 'Far' });

test('a link to a place finds it in a text that is not saved, or stays at the top', async ({ page }) => {
	await openWithEvents(page, {
		body: (path) => (path.endsWith('/Third.md') ? FAR.join('\n') : 'the source'),
		page: (route) => {
			const isThird = route.request().url().includes('/Third.md');
			const html = '<p><a data-href="Third#Far" href="Third#Far" class="internal-link">to Far</a></p>';
			return route.fulfill({ json: isThird ? { ...PAGE, hash: 'h', tasks: [], lines_below: 200 } : { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } });
		}
	});
	// Nothing can be saved.
	await page.route(/\/notes\/Third\.md/, (route) => (route.request().method() === 'PUT' ? route.fulfill({ status: 500, json: {} }) : route.fallback()));
	const link = page.locator('.note-html').getByText('to Far');
	await link.click();
	await expect(page.getByText(/Ln 201, Col 1\b/)).toBeVisible();
	await far(page).click();
	await page.keyboard.type('x');

	const more = Array.from({ length: 100 }, (_, at) => `new ${at}`);
	const [above, below] = [FAR.slice(0, 200), FAR.slice(201)];
	const texts: [string, string[], number | null][] = [
		['below', [...FAR, ...more], 201],
		['above', [...more, ...FAR], 301],
		['less above', FAR.slice(150), 51],
		['in the section', [...above, '## Far', ...more, ...below], 201],
		['in the heading', [...above, '## Farther', ...below], null],
		['above and below', [...more, ...FAR, ...more], null],
		['no heading', [...above, ...more, ...below], null],
		['another heading above', [...more, '## Other', ...FAR], null]
	];
	for (const [name, lines, line] of texts) {
		await test.step(name, async () => {
			await page.locator('.tab', { hasText: 'Note' }).click();
			await expect(link).toBeVisible();
			const kept = (text: string | null) =>
				page.evaluate((text) => {
					const keys = Object.keys(localStorage).filter((key) => key.startsWith('notesmith:kept-text:'));
					if (text !== null) for (const key of keys) localStorage.setItem(key, JSON.stringify({ ...JSON.parse(localStorage.getItem(key)!), text }));
					return keys.map((key) => JSON.parse(localStorage.getItem(key)!).text);
				}, text);
			const text = lines.join('\n');
			await expect.poll(() => kept(text)).toEqual([text]);
			const response = page.waitForResponse(/Third\.md\?at=/);
			await link.click();
			await (await response).finished();
			if (line === null) await page.waitForTimeout(300);
			await expect(page.getByText(new RegExp(`Ln ${line ?? 1}, Col 1\\b`))).toBeVisible();
			if (line === null) await expect(page.locator('.cm-line').first()).toHaveText(lines[0]);
			else await expect(far(page)).toBeInViewport();
			expect(await kept(null)).toEqual([text]);
		});
	}
});

test('a link in the source leads to the place in the other note', async ({ page }) => {
	const asked: string[] = [];
	const third = { body: `${FAR.join('\n')}\nsee [[Third#Far|again]]`, hash: 'h' };
	await openWithEvents(page, {
		body: () => 'see [[Third#Far|to Far]]',
		page: (route) => {
			asked.push(route.request().url());
			const isThird = route.request().url().includes('/Third.md');
			return route.fulfill({ json: isThird ? { ...PAGE, hash: third.hash, tasks: [], lines_below: 201 } : PAGE });
		}
	});
	await page.route(/\/notes\/Third\.md/, (route) => route.fulfill({ json: { path: 'Third.md', frontmatter: null, tasks: [], ...third } }));
	await page.locator('.note-html').getByRole('link', { name: 'other', exact: true }).click();
	await expect(page.locator('.cm-line').first()).toHaveText('line');
	// In the open note, which is not loaded again: it goes there, and not once more with a later load.
	// The end, on Linux and for the WebKit that says it is on a Mac.
	await page.locator('.cm-content').press('Control+End');
	await page.locator('.cm-content').press('Meta+ArrowDown');
	await page.locator('[data-wikilink-target]').click();
	await expect(page.getByText(/Ln 201, Col 1\b/)).toBeVisible();
	await expect(far(page).first()).toBeInViewport();
	await page.locator('.cm-content').press('Control+End');
	await page.locator('.cm-content').press('Meta+ArrowDown');
	Object.assign(third, { body: third.body.replace('line', 'changed'), hash: 'h2' });
	await tell(page, 'note.updated', 'Third.md', { hash: 'h2' });
	await expect(page.locator('.cm-line').first()).toHaveText('changed');
	await page.waitForTimeout(300);
	expect(asked.filter((url) => url.includes('?at='))).toHaveLength(1);
	await expect(page.getByText(/Ln 201, Col 1\b/)).toHaveCount(0);

	await page.addInitScript(() => {
		const tabs = [{ path: 'Note.md', title: 'Note', viewMode: 'source' }];
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs, activeIndex: 0 }));
	});
	await page.reload();
	await page.locator('[data-wikilink-target]').click();
	await expect(page.getByText(/Ln 201, Col 1\b/)).toBeVisible();
	await expect(far(page).first()).toBeInViewport();
	expect(asked.filter((url) => url.endsWith('/Third.md?at=Far'))).toHaveLength(2);
});

const lines = (count: number, name = 'line') => Array.from({ length: count }, (_, at) => `<p>${name} ${at}</p>`).join('');
const folded = (html: string) =>
	`<div class="callout is-collapsible is-collapsed" data-callout="tip" data-callout-fold="-"><div class="callout-title"><div class="callout-title-inner">Tip</div><div class="callout-fold is-collapsed"></div></div><div class="callout-content" style="display: none;">${html}</div></div>`;
const heading = (mark: number, level: number, text: string) => ({ mark, level, text });
const title = ({ mark, level, text }: ReturnType<typeof heading>) => `<h${level} data-ns-heading="${KEY} ${mark}">${text}</h${level}>`;
const inOutline = (page: Page) => page.locator('.toc-item');
/** How far below the top of the window the element is. */
const below = (page: Page, selector: string, at = 0) =>
	page.locator(selector).nth(at).evaluate((it) => it.getBoundingClientRect().top - it.closest('.note-viewer')!.getBoundingClientRect().top);

async function withOutline(page: Page) {
	await page.addInitScript(() => localStorage.setItem('notesmith:rail-tab:made-up', 'toc'));
}

test('the outline has the headings of the page, and a click goes there', async ({ page }) => {
	await withOutline(page);
	const all = [heading(0, 1, 'Note'), heading(10, 2, 'Same'), heading(20, 3, 'In a tip'), heading(30, 2, 'Same'), heading(40, 2, 'In a list'), heading(50, 2, 'Lost'), heading(60, 2, '')];
	const [note, same, tip, again, item, , empty] = all.map(title);
	const html = `${note}<p>text</p>${same}${lines(100)}${folded(tip)}${lines(100)}<blockquote>${again}</blockquote>${lines(100)}<ul><li>${item}</li></ul>${EMBED}${lines(3)}${empty}`;
	let answer = { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }, { ...PAGE.parts[1], html: '<h1>Inner</h1>' }], tasks: [], headings: all };
	await openWithEvents(page, { page: (route) => route.fulfill({ json: answer }) });
	// Not one that the page has lost or that says nothing, and none of the embedded note.
	await expect(inOutline(page)).toHaveText(['Note', 'Same', 'In a tip', 'Same', 'In a list']);
	const isAtTop = (selector: string, at = 0) => expect.poll(async () => Math.abs(await below(page, selector, at))).toBeLessThan(30);

	await inOutline(page).nth(3).click();
	await isAtTop('.note-html h2', 1);
	await expect(inOutline(page).nth(3)).toHaveClass(/active/);
	await inOutline(page).nth(1).click();
	await isAtTop('.note-html h2', 0);
	await inOutline(page).nth(2).click();
	await isAtTop('.note-html h3');
	await expect(page.locator('.note-html h3')).toBeVisible();
	// It cannot come to the top, but it is the one that was chosen.
	await inOutline(page).nth(4).click();
	await expect(page.locator('.note-html li h2')).toBeInViewport();
	await page.waitForTimeout(100);
	await expect(inOutline(page).nth(4)).toHaveClass(/active/);
	// The title is above the page and not on it.
	await inOutline(page).nth(0).click();
	await expect.poll(() => page.locator('.note-viewer').evaluate((it) => it.scrollTop)).toBe(0);

	// The outline goes with the reader.
	await page.locator('.note-viewer').dispatchEvent('wheel');
	await page.locator('.note-html h2').nth(1).evaluate((it) => it.scrollIntoView());
	await expect(inOutline(page).nth(3)).toHaveClass(/active/);

	await inOutline(page).nth(3).click();
	const changed = [heading(5, 2, 'New'), heading(25, 2, 'Same')];
	answer = { ...answer, hash: 'file 2', headings: changed, parts: [{ file: 'Note.md', frame: '', html: `${lines(50)}${title(changed[0])}${lines(100)}${title(changed[1])}${lines(100)}` }] };
	await tell(page, 'note.updated', 'Note.md', { hash: 'file 2' });
	await expect(inOutline(page)).toHaveText(['New', 'Same']);
	// Where the reader is now, and not what was chosen before.
	await expect(page.locator('.toc-item.active')).toHaveCount(1);
	await inOutline(page).nth(1).click();
	await isAtTop('.note-html h2', 1);

	// The other note has none, and the editor has its own.
	answer = { ...PAGE, headings: [] };
	await page.locator('.tab', { hasText: 'Other' }).click();
	await expect(page.getByText('No headings found')).toBeVisible();
});

test('the outline leads to a heading that is not drawn yet', async ({ page }) => {
	await withOutline(page);
	test.setTimeout(180_000);
	const last = heading(9, 2, 'Last');
	const html = `${title(heading(1, 2, 'First'))}${lines(60_000)}${title(last)}${lines(30_000, 'end')}`;
	// Clicks as soon as it can.
	await page.addInitScript(() => {
		const look = setInterval(() => {
			const button = document.querySelectorAll<HTMLElement>('.toc-item')[1];
			if (!button || !document.querySelector('.note-html p')) return;
			clearInterval(look);
			(window as unknown as { wasThere: boolean }).wasThere = document.querySelectorAll('.note-html h2').length > 1;
			button.click();
			const element = document.querySelector('.note-viewer')!;
			element.addEventListener('scroll', () => ((window as unknown as { hadAll: boolean }).hadAll ??= document.querySelector('.note-html')!.lastElementChild?.textContent === 'end 29999'));
		}, 5);
	});
	await openWithEvents(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [], headings: [heading(1, 2, 'First'), last] } }) });
	await page.waitForFunction(() => document.querySelector('.note-html')?.lastElementChild?.textContent === 'end 29999', undefined, { timeout: 120_000, polling: 200 });
	expect(await page.evaluate(() => (window as unknown as { wasThere: boolean }).wasThere)).toBe(false);
	// It did not wait for the rest.
	expect(await page.evaluate(() => (window as unknown as { hadAll: boolean }).hadAll)).toBe(false);
	await expect.poll(async () => Math.abs(await below(page, '.note-html h2', 1))).toBeLessThan(30);
});

/** What is marked on the page, and whether all of it can be seen. */
const marked = (page: Page) =>
	page.evaluate(() => {
		const [range] = [...(CSS.highlights.get('note-hit') ?? [])] as Range[];
		if (!range) return null;
		const { left, right, top, bottom } = range.getBoundingClientRect();
		const isSeen = [left + 1, right - 1].every((x) => {
			const element = document.elementFromPoint(x, (top + bottom) / 2);
			return !!element && !!range.startContainer.parentElement && (element.contains(range.startContainer) || range.commonAncestorContainer.contains(element));
		});
		return { text: range.toString(), before: range.startContainer.textContent!.slice(0, range.startOffset).slice(-4), isSeen };
	});

const HITS: Record<string, { html: string; before: number | null; expected: string | null; shown?: string }> = {
	'a paragraph': { html: `<p data-ns-at="${KEY}">a rocket and a rocket</p>`, before: 15, expected: 'd a ' },
	'a folded callout': { html: folded(`<p data-ns-at="${KEY}">in rocket</p>`), before: 3, expected: 'in ' },
	'code with colours': { html: `<pre class="language-js" data-ns-at="${KEY}"><code class="language-js">${'let a = 1;\n'.repeat(300)}let rocket = 1;\n${'let a = 1;\n'.repeat(300)}</code></pre>`, before: 3304, expected: '' },
	'a wide table': {
		html: `<table data-ns-at="${KEY}"><tbody><tr>${Array.from({ length: 60 }, (_, at) => `<td>number${at}</td>`).join('')}<td>a rocket</td></tr></tbody></table>`,
		before: Array.from({ length: 60 }, (_, at) => `number${at}`).join('').length + 2,
		expected: 'a '
	},
	'HTML of the note': { html: `<span data-ns-at="${KEY}"></span><div>in <i>rocket</i></div>`, before: 3, expected: '' },
	'a table in HTML': { html: '<table><tbody><tr><td>a rocket</td></tr></tbody></table>', before: 5, expected: 'a ' },
	// The place is that of the block around it or before it.
	'a comment': { html: `<p data-ns-at="${KEY}">the nearest</p>`, before: null, expected: null, shown: 'the nearest' }
};

async function search(page: Page, path: string, hit?: object) {
	await page.route(/\/search\?/, (route) => route.fulfill({ json: [{ path, title: 'Found', snippet: 'a <b>rocket</b>', hit }] }));
	await page.getByLabel('Search notes').fill('rocket');
	await page.locator('.content-match').click();
}

for (const [name, { html, before, expected, shown }] of Object.entries(HITS)) {
	test(`a search result leads to its text in ${name}`, async ({ page }) => {
		const asked: string[] = [];
		const answer = (file: string) => ({ ...PAGE, parts: [{ file, frame: '', html: `${lines(200)}${html}${lines(200)}` }], hash: file, tasks: [], hit: { column: 0, before } });
		await openWithEvents(page, {
			page: (route) => {
				const { pathname, search } = new URL(route.request().url());
				asked.push(pathname.split('/').at(-1)! + search);
				return route.fulfill({ json: answer(pathname.split('/').at(-1)!) });
			}
		});
		// In another note, and then in the one that is open.
		for (const again of [false, true]) {
			await page.locator('.note-viewer').evaluate((it) => (it.scrollTop = 0));
			await search(page, 'Other.md', { rest: 12, text: 'rocket' });
			await expect.poll(() => asked.filter((it) => it === 'Other.md?hit_rest=12&hit_text=rocket').length).toBe(again ? 2 : 1);
			if (expected === null) {
				await expect(page.getByText(shown!, { exact: true })).toBeInViewport();
				expect(await marked(page)).toBeNull();
			} else {
				await expect.poll(() => marked(page)).toEqual({ text: 'rocket', before: expected, isSeen: true });
			}
		}
		// It is gone with the note.
		await page.locator('.tab', { hasText: 'Note' }).click();
		await expect.poll(() => marked(page)).toBeNull();
	});
}

test('a search result leads to its text in the editor', async ({ page }) => {
	const source = [...Array(200).fill('line'), 'ä 😀 a rocket and a rocket', ...Array(200).fill('line')].join('\n');
	await openWithEvents(page, {
		body: () => source,
		page: (route) => route.fulfill({ json: { ...PAGE, hash: 'h', tasks: [], lines_below: 200, hit: { column: 20, before: 20 } } })
	});
	const selected = () => page.locator('.cm-content').evaluate(() => getSelection()?.toString());
	for (const again of [false, true]) {
		await search(page, 'Third.md', { rest: 1006, text: 'rocket' });
		// The end of the text, as that is where the cursor is.
		await expect(page.getByText(/Ln 201, Col 27\b/)).toBeVisible();
		await expect(page.locator('.cm-line', { hasText: 'rocket' })).toBeInViewport();
		await page.locator('.cm-content').focus();
		expect(await selected()).toBe('rocket');
		if (!again) {
			await page.locator('.cm-content').press('Control+Home');
			await page.locator('.cm-content').press('Meta+ArrowUp');
			await expect(page.getByText(/Ln 1, Col 1\b/)).toBeVisible();
		}
	}
});

test('a link at the very start of a note in the editor needs one click', async ({ page }) => {
	const asked = await openWithEvents(page, { body: (path) => (path.endsWith('/Third.md') ? '[[Other|to it]]' : 'other') });
	await search(page, 'Third.md');
	await page.locator('[data-wikilink-target]').click();
	await expect.poll(() => asked.filter((path) => path.endsWith('/page/Other.md')).length).toBeGreaterThan(0);
});

/** `Third.md` in the editor, with links to two places in it, and a daemon that saves it as the real one does. */
async function openLinks(page: Page) {
	const text = { frontmatter: 'a: 1', body: `see [[Third#Near|to Near]] and [[Third#Far|to Far]]\n\n## Near\n${FAR.join('\n')}\na rocket`, hash: 'h' };
	const hold: { page: Promise<void>; save: Promise<void> } = { page: Promise.resolve(), save: Promise.resolve() };
	const asked: string[] = [];
	const answer = async (route: Route) => {
		const url = new URL(route.request().url());
		if (!url.pathname.endsWith('/Third.md')) return route.fulfill({ json: PAGE });
		const place = url.searchParams.get('at') ?? 'rocket';
		const { body, hash } = text;
		asked.push(place);
		await hold.page;
		const rest = body.slice(body.lastIndexOf(place === 'rocket' ? 'rocket' : `## ${place}`));
		await route.fulfill({ json: { ...PAGE, hash, tasks: [], lines_below: rest.split('\n').length - 1, hit: { column: 2, before: 2 } } }).catch(() => {});
	};
	await openWithEvents(page, { page: answer });
	await page.route(/\/notes\/Third\.md/, async (route) => {
		if (route.request().method() === 'PUT') {
			const { content } = route.request().postDataJSON();
			await hold.save;
			const [, body] = /^---\na: 1\n(?:[a-z]+: 2026\n)*---\n([^]*)$/.exec(content)!;
			Object.assign(text, { frontmatter: 'a: 1\ncreated: 2026\nupdated: 2026', body: `${body.trimEnd()}\n`, hash: `${text.hash}+` });
			return route.fulfill({ json: { path: 'Third.md', hash: text.hash } });
		}
		return route.fulfill({ json: { path: 'Third.md', body: text.body, raw_frontmatter: text.frontmatter, frontmatter: {}, tasks: [], hash: text.hash } });
	});
	await page.locator('.note-html').getByRole('link', { name: 'other', exact: true }).click();
	const links = page.locator('[data-wikilink-target]');
	await expect(links).toHaveCount(2);
	/** With the keyboard, so that the cursor stays. */
	const go = (at: number) => links.nth(at).dispatchEvent('click');
	const until = (what: 'page' | 'save') => {
		let release = () => {};
		hold[what] = new Promise((done) => (release = done));
		return () => release();
	};
	return { text, asked, go, until, isAt: (line: number) => expect(page.getByText(new RegExp(`Ln ${line}, `))).toBeVisible() };
}
const [NEAR_LINE, FAR_LINE] = [6, 207];
/** The editor scrolls to the cursor a little after it has set it, and draws only what is in view. */
async function toTop(page: Page) {
	await expect(async () => {
		await page.locator('.cm-scroller').evaluate((it) => (it.scrollTop = 0));
		await expect(page.locator('[data-wikilink-target]').first()).toBeInViewport({ timeout: 300 });
	}).toPass();
}
/** Changes the text at the start of the second line of the note, which is empty. */
async function change(page: Page) {
	await page.locator('.cm-line').nth(4).click();
	await page.keyboard.type('new');
}

test('a jump in the editor counts from the text that was saved', async ({ page }) => {
	const { text, go, isAt } = await openLinks(page);
	await change(page);
	await go(1);
	await isAt(FAR_LINE);
	expect(text.body.endsWith('\n')).toBe(true);
	await expect(far(page).last()).toBeInViewport();
	await change(page);
	await search(page, 'Third.md', { rest: 6, text: 'rocket' });
	await expect(page.getByText(/Ln 408, Col 9\b/)).toBeVisible();
	await page.locator('.cm-content').focus();
	expect(await page.locator('.cm-content').evaluate(() => getSelection()?.toString())).toBe('rocket');
});

test('a jump in the editor that waits gives way to what comes after it', async ({ page }) => {
	const { asked, go, until, isAt } = await openLinks(page);
	const scroller = page.locator('.cm-scroller');
	const settled = () => page.waitForTimeout(400);
	await test.step('another jump', async () => {
		const release = until('page');
		await go(1);
		await expect.poll(() => asked.at(-1)).toBe('Far');
		await go(0);
		await expect.poll(() => asked.at(-1)).toBe('Near');
		release();
		await isAt(NEAR_LINE);
		await settled();
		await isAt(NEAR_LINE);
	});
	await test.step('scrolling', async () => {
		const release = until('page');
		await go(1);
		await expect.poll(() => asked.at(-1)).toBe('Far');
		await scroller.dispatchEvent('wheel');
		await scroller.evaluate((it) => (it.scrollTop = 400));
		release();
		await settled();
		await isAt(NEAR_LINE);
		expect(await scroller.evaluate((it) => it.scrollTop)).toBe(400);
		await scroller.evaluate((it) => (it.scrollTop = 0));
	});
	await test.step('typing while it is saved', async () => {
		await change(page);
		const count = asked.length;
		const release = until('save');
		const saving = page.waitForRequest((request) => request.method() === 'PUT');
		await go(1);
		await saving;
		await page.keyboard.type('more');
		release();
		await settled();
		await isAt(5);
		expect(asked.length).toBe(count);
	});
	await test.step('another mode', async () => {
		await page.waitForTimeout(1500);
		const count = asked.length;
		const release = until('page');
		await go(1);
		await expect.poll(() => asked.length).toBe(count + 1);
		await page.locator('.view-mode:not(.active):not([aria-label="Reading View"])').click();
		release();
		await settled();
		await expect(page.getByText(new RegExp(`Ln ${FAR_LINE}, `))).toHaveCount(0);
	});
});

test('a jump in the reading view that waits gives way to what comes after it', async ({ page }) => {
	await withOutline(page);
	const all = [heading(0, 2, 'Near'), heading(10, 2, 'Far')];
	const link = '<p><a data-href="Note#Far" href="Note#Far" class="internal-link">to Far</a></p>';
	const html = `${link}${title(all[0])}${lines(100)}${title(all[1]).replace('<h2', `<h2 data-ns-at="${KEY}"`)}${lines(100)}`;
	let [held, count] = [Promise.resolve(), 0];
	await openWithEvents(page, {
		page: async (route) => {
			count += 1;
			await held;
			await route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [], headings: all } }).catch(() => {});
		}
	});
	const viewer = page.locator('.note-viewer');
	const go = async (then: () => Promise<void>) => {
		let release = () => {};
		held = new Promise((done) => (release = done));
		const before = count;
		await page.locator('.note-html').getByText('to Far').dispatchEvent('click');
		await expect.poll(() => count).toBe(before + 1);
		await then();
		release();
		await page.waitForTimeout(400);
	};
	await go(async () => {});
	expect(Math.abs(await below(page, '.note-html h2', 1))).toBeLessThan(30);
	await go(async () => {
		await viewer.dispatchEvent('wheel');
		await viewer.evaluate((it) => (it.scrollTop = 300));
	});
	expect(await viewer.evaluate((it) => it.scrollTop)).toBe(300);
	await go(async () => {
		await inOutline(page).nth(0).click();
	});
	expect(Math.abs(await below(page, '.note-html h2', 0))).toBeLessThan(30);
	// And a jump gives way to a later one from a link.
	await inOutline(page).nth(0).click();
	await go(async () => {});
	expect(Math.abs(await below(page, '.note-html h2', 1))).toBeLessThan(30);
});

test('a search result marks the text that was found and no other one', async ({ page }) => {
	// The answer of the daemon for twenty entities, "rocket then rocket".
	let before: number | null = 20;
	const html = `${lines(100)}<span data-ns-at="${KEY}"></span><p>${'A'.repeat(20)}rocket then rocket</p>${lines(100)}`;
	await openWithEvents(page, { page: (route) => route.fulfill({ json: { ...PAGE, parts: [{ file: 'Other.md', frame: '', html }], tasks: [], hit: { column: 0, before } } }) });
	const start = () => page.evaluate(() => ([...(CSS.highlights.get('note-hit') ?? [])] as Range[])[0]?.startOffset ?? null);
	await search(page, 'Other.md', { rest: 23, text: 'rocket' });
	await expect.poll(start).toBe(20);
	// If it is not there, nobody knows which one it is.
	before = 25;
	await search(page, 'Other.md', { rest: 23, text: 'rocket' });
	await expect.poll(start).toBeNull();
	await expect(page.getByText('rocket then')).toBeInViewport();
});

test.describe('on a touch screen', () => {
	test.use({ hasTouch: true });

	test('a tap on a link in the reading view leads to its place', async ({ page }) => {
		let hold = 0;
		const link = '<p><a data-href="Note#Far" href="Note#Far" class="internal-link">to Far</a></p>';
		const html = `${link}${lines(100)}<h2 data-ns-at="${KEY}">Far</h2>${lines(100)}`;
		await openWithEvents(page, {
			page: async (route) => {
				await page.waitForTimeout(hold);
				await route.fulfill({ json: { ...PAGE, parts: [{ file: 'Note.md', frame: '', html }], tasks: [] } });
			}
		});
		for (hold of [0, 1500]) {
			await page.locator('.note-viewer').evaluate((it) => (it.scrollTop = 0));
			await page.locator('.note-html').getByText('to Far').tap();
			// The page is drawn again meanwhile, so the heading can be gone for a moment.
			await expect(async () => expect(Math.abs(await below(page, '.note-html h2'))).toBeLessThan(30)).toPass({ timeout: 5000 });
		}
	});

	test('a tap on a link in the editor leads to its place', async ({ page }) => {
		const { asked, until, isAt } = await openLinks(page);
		const [near, toFar] = [page.locator('[data-wikilink-target]').nth(0), page.locator('[data-wikilink-target]').nth(1)];
		const back = () => toTop(page);
		await test.step('once', async () => {
			await toFar.tap();
			await isAt(FAR_LINE);
			await expect(far(page).last()).toBeInViewport();
			await back();
		});
		await test.step('with a daemon that takes long', async () => {
			const count = asked.length;
			const release = until('page');
			await toFar.tap();
			await expect.poll(() => asked.length).toBe(count + 1);
			// The browser has set the cursor by then.
			await isAt(4);
			await page.waitForTimeout(1500);
			release();
			await isAt(FAR_LINE);
			await back();
		});
		await test.step('twice', async () => {
			const release = until('page');
			await toFar.tap();
			await toFar.tap();
			await page.waitForTimeout(300);
			release();
			await isAt(FAR_LINE);
			await back();
		});
		await test.step('and then on another one', async () => {
			const release = until('page');
			await toFar.tap();
			await expect.poll(() => asked.at(-1)).toBe('Far');
			await near.tap();
			await expect.poll(() => asked.at(-1)).toBe('Near');
			release();
			await isAt(NEAR_LINE);
			await back();
		});
		for (const [name, wish] of Object.entries({
			'and then in the text': () => page.locator('.cm-line').nth(8).tap(),
			'and then a key': () => page.keyboard.press('ArrowRight'),
			// As with the handles of the selection, for which there is no press and no key. In the link it is still of the tap.
			'and then a selection beyond the link': () =>
				page.evaluate(() => {
					const [link, line] = [document.querySelectorAll('[data-wikilink-target]')[1], document.querySelectorAll('.cm-line')[8]];
					getSelection()!.setBaseAndExtent(link.firstChild!, 0, line.firstChild!, 1);
				})
		})) {
			await test.step(name, async () => {
				const count = asked.length;
				const release = until('page');
				await toFar.tap();
				await expect.poll(() => asked.length).toBe(count + 1);
				await isAt(4);
				await wish();
				release();
				await page.waitForTimeout(400);
				await expect(page.getByText(new RegExp(`Ln ${FAR_LINE}, `))).toHaveCount(0);
				await back();
			});
		}
	});
});

test('a press with the mouse or a pen on a link leads to its place, also twice and slowly', async ({ page, browserName }) => {
	const { asked, until, isAt } = await openLinks(page);
	const link = page.locator('[data-wikilink-target]').nth(1);
	const presses = [() => link.click(), () => link.click({ delay: 700 }), () => link.dblclick()];
	if (browserName === 'chromium') {
		// Playwright has no pen.
		const browser = await page.context().newCDPSession(page);
		presses.push(async () => {
			const { x, y, width, height } = (await link.boundingBox())!;
			const pen = { x: x + width / 2, y: y + height / 2, button: 'left', clickCount: 1, pointerType: 'pen' } as const;
			await browser.send('Input.dispatchMouseEvent', { ...pen, type: 'mousePressed' });
			await browser.send('Input.dispatchMouseEvent', { ...pen, type: 'mouseReleased' });
		});
	}
	for (const press of presses) {
		await page.locator('.cm-line').nth(4).click();
		await isAt(5);
		const count = asked.length;
		const release = until('page');
		await press();
		await expect.poll(() => asked.length).toBeGreaterThan(count);
		await page.waitForTimeout(300);
		release();
		await isAt(FAR_LINE);
		await toTop(page);
	}
});
