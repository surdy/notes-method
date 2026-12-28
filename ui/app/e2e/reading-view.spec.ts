import { expect, test, type Page, type Route } from '@playwright/test';
import { TASK_BOX_CASES } from '../src/lib/task-box-cases';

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

type Answers = { page?: (route: Route, count: number) => Promise<void>; toggle?: (route: Route) => Promise<void> };

/** The app with an answer for each question, as the daemon gives it (`plans/viewer-switch.md`). */
async function open(page: Page, { notePage = 1, isNew = true, isShown = true, ...answers }: Answers & { notePage?: number; isNew?: boolean; isShown?: boolean } = {}) {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const asked: string[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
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
		if (path.includes('/html/')) {
			const body = `<ul><li><input data-toggle-task="key one done" type="checkbox" disabled=""> Old</li></ul>`;
			return route.fulfill({ contentType: 'text/html', headers: { 'X-Notesmith-Task-Key': 'key' }, body });
		}
		if (path.endsWith('/tasks/toggle')) {
			return answers.toggle?.(route) ?? route.fulfill({ json: { path: 'Note.md', hash: 'file 2' } });
		}
		if (/\/notes\/.+/.test(path)) {
			const json = { path: 'Note.md', body: 'the source', frontmatter: null, tasks: [], hash: 'h' };
			return route.fulfill({ json });
		}
		const notes = ['Note', 'Other', 'Third'].map((title) => ({ path: `${title}.md`, title, tags: [] }));
		return route.fulfill({ json: path.endsWith('/notes') ? notes : [] });
	});
	await page.addInitScript((isNew) => {
		const tabs = ['Note', 'Other'].map((title) => ({ path: `${title}.md`, title, viewMode: 'reading' }));
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs, activeIndex: 0 }));
		if (isNew) localStorage.setItem('notesmith.newPage', '1');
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

test('without the hidden setting nobody asks for the new page', async ({ page }) => {
	const asked = await open(page, { isNew: false });
	await expect(page.locator('.note-html')).toHaveText('Old');
	await expect(page.locator('.note-html input')).toBeEnabled();
	expect(asked.filter((path) => path.includes('/page/'))).toEqual([]);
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
