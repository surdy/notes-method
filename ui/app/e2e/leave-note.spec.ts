import { expect as expectSoon, test, type Page, type Route } from '@playwright/test';
import { fakeEvents } from './events';

// Pages are loaded again here, which takes a while when other tests run too.
const expect = expectSoon.configure({ timeout: 20_000 });

type Note = { body: string; hash: string; raw_frontmatter?: string; title?: string; tasks?: object[] };

/** A daemon with two vaults of two notes. It outlives the pages that a test opens. */
class Daemon {
	readonly notes: Record<string, Note> = {};
	/** Its answer to the next saves of notes, or 200. */
	answer: (path: string) => number | Promise<number> = () => 200;
	saves: string[] = [];
	/** The texts of all saves, also of those without an answer. */
	texts: string[] = [];
	/** Its answer to who reads a note, or 200. */
	readAnswer = 200;
	/** How many reads of notes have their answer, also those of a note that is not there. */
	reads = 0;
	/** If set, who reads a note waits until its function here is called. */
	heldReads: (() => void)[] | null = null;
	/** The same for the list of notes. */
	heldLists: (() => void)[] | null = null;
	/** Whether to archive a note moves it. */
	isMoving = false;
	/** The title that a rule for archived notes sets. */
	movedTitle: string | undefined;

	constructor() {
		for (const vault of ['made-up', 'other']) {
			for (const name of ['First', 'Second']) {
				const body = vault === 'made-up' ? name.toLowerCase() : `${name.toLowerCase()} of other`;
				this.notes[`${vault}/${name}.md`] = { body, hash: `${vault}-${name}-0` };
			}
		}
	}

	text(id: string): string {
		return this.notes[id].body.trimEnd();
	}

	async serve(page: Page) {
		await page.context().route(/^https?:\/\/[^/]+\/api\//, (route) => this.reply(route));
	}

	/** As the real one: it adds dates, and an end to the last line. */
	write(id: string, content: string) {
		const note = this.notes[id];
		note.body = `${content.replace(/^---\n[^]*?\n---\n/, '').trimEnd()}\n`;
		note.hash += '+';
		note.raw_frontmatter = `updated: ${note.hash.length}`;
	}

	move(from: string, to: string) {
		this.notes[`made-up/${to}.md`] = this.notes[`made-up/${from}.md`];
		delete this.notes[`made-up/${from}.md`];
		if (this.movedTitle) this.notes[`made-up/${to}.md`].title = this.movedTitle;
	}

	private async reply(route: Route) {
		const url = decodeURIComponent(new URL(route.request().url()).pathname);
		if (url.endsWith('/api/app/vaults')) {
			return route.fulfill({
				json: ['made-up', 'other'].map((name) => ({
					name,
					path: `/${name}`,
					is_default: name === 'made-up'
				}))
			});
		}
		const [, vault, rest] = /\/api\/v\/([^/]+)\/(.*)$/.exec(url) ?? [];
		if (rest === 'notes') {
			const held = this.heldLists;
			if (held) await new Promise<void>((resolve) => held.push(resolve));
			return route.fulfill({
				json: ['First', 'Second', 'Renamed']
					.filter((title) => this.notes[`${vault}/${title}.md`])
					.map((name) => {
						const { title } = this.notes[`${vault}/${name}.md`];
						const frontmatter = title ? { title } : null;
						return { path: `${name}.md`, title: title ?? name, tags: [], frontmatter };
					})
			});
		}
		if (rest === 'route/apply') {
			this.saves.push('archive');
			if (this.isMoving) this.move('First', 'Renamed');
			return route.fulfill({
				json: {
					routed: 1,
					results: [{ from: 'First.md', to: this.isMoving ? 'Renamed.md' : 'Second.md' }]
				}
			});
		}
		if (rest?.startsWith('html/')) {
			return route.fulfill({
				contentType: 'text/html',
				body: `<p>${this.notes[`${vault}/${rest.slice(5)}`]?.body}</p>`
			});
		}
		const id = rest?.startsWith('notes/') ? `${vault}/${rest.slice(6)}` : '';
		const note = this.notes[id];
		const path = id.slice((vault ?? '').length + 1);
		if (!note && path) {
			if (route.request().method() === 'PUT') this.saves.push(`${id} 404`);
			else this.reads += 1;
			return route.fulfill({ status: 404, json: { error: `Note not found: ${path}` } });
		}
		if (!note) return route.fulfill({ json: [] });
		if (route.request().method() !== 'PUT') {
			const held = this.heldReads;
			// What the note was when it was asked for.
			const before = { ...note };
			if (held) await new Promise<void>((resolve) => held.push(resolve));
			this.reads += 1;
			if (this.readAnswer !== 200) return route.fulfill({ status: this.readAnswer, json: {} });
			const frontmatter = before.title ? { title: before.title } : null;
			return route.fulfill({ json: { path, frontmatter, tasks: [], ...before } });
		}
		const { content, expected_hash } = route.request().postDataJSON();
		this.texts.push(content);
		let status = await this.answer(id);
		if (status === 200 && expected_hash && expected_hash !== note.hash) status = 409;
		this.saves.push(`${id} ${status}`);
		// The page can be gone by now.
		if (status !== 200) {
			return route.fulfill({ status, json: { error: 'made up' } }).catch(() => {});
		}
		this.write(id, content);
		return route.fulfill({ json: { path, hash: note.hash } }).catch(() => {});
	}
}

async function open(page: Page, tabs = ['First', 'Second']) {
	const daemon = new Daemon();
	await daemon.serve(page);
	await page.addInitScript((titles) => {
		const key = 'notesmith:tabs:made-up';
		if (localStorage.getItem(key)) return;
		const tabs = titles.map((title) => ({ path: `${title}.md`, title, viewMode: 'source' }));
		localStorage.setItem(key, JSON.stringify({ tabs, activeIndex: 0 }));
	}, tabs);
	await page.goto('/app/?vault=made-up');
	await expect(editor(page)).toHaveText('first', { timeout: 30_000 });
	return daemon;
}

const editor = (page: Page) => page.locator('.cm-content');
const notice = (page: Page) => page.getByRole('region', { name: 'Changes that are not saved' });

async function type(page: Page, text: string) {
	await editor(page).click();
	await page.keyboard.press('Control+End');
	await page.keyboard.insertText(text);
}

// The dev server compiles the whole app for the first page that needs it.
test.describe.configure({ timeout: 90_000 });

/** Each has code of its own. Links, search and palettes select a note as the tree does. */
const ways: Record<string, (page: Page) => Promise<unknown>> = {
	'another tab': async (page) => {
		await page.getByRole('tab', { name: 'Second' }).click();
		await expect(editor(page)).toHaveText('second');
	},
	'the file tree': async (page) => {
		await page.locator('aside.sidebar').getByText('Second', { exact: true }).first().click();
		await expect(editor(page)).toHaveText('second');
	},
	'closing the tab': async (page) => {
		await page.keyboard.press('Meta+w');
		await expect(editor(page)).toHaveText('second');
	},
	'the reading view': async (page) => {
		await page.getByRole('button', { name: 'Reading View' }).click();
		await expect(page.getByText('first changed')).toBeVisible();
	},
	'the settings': async (page) => {
		await page.keyboard.press('Meta+,');
		await expect(page).toHaveURL(/settings/);
		await expect(editor(page)).toHaveCount(0);
	},
	'another vault': async (page) => {
		await page.locator('.vault-trigger').click();
		await page.getByRole('menuitem', { name: 'other' }).click();
		await expect(page).toHaveURL(/vault=other/);
	},
	'a reload': async (page) => {
		await page.reload();
		await expect(editor(page)).toContainText('first changed');
	},
	'another address': async (page) => {
		await page.goto('about:blank');
		await page.goBack();
		await expect(editor(page)).toContainText('first changed');
	}
};

for (const [name, leave] of Object.entries(ways)) {
	test(`changes are saved when the note is left at once by ${name}`, async ({ page }) => {
		const daemon = await open(page);
		await type(page, ' changed');
		await leave(page);
		await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
		expect(daemon.text('made-up/Second.md')).toBe('second');
		expect(daemon.text('other/First.md')).toBe('first of other');
		await expect(notice(page)).toHaveCount(0);
	});
}

test('changes are saved when the only tab is closed', async ({ page }) => {
	const daemon = await open(page, ['First']);
	await type(page, ' changed');
	await page.keyboard.press('Meta+w');
	await expect(editor(page)).toHaveCount(0);
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
});

test('a save that arrives when its page is gone is no change by someone else', async ({ page }) => {
	const daemon = await open(page);
	await type(page, ' changed');
	// Saved, but the page does not hear of it.
	daemon.answer = async () => {
		await new Promise((resolve) => setTimeout(resolve, 300));
		return 200;
	};
	await page.reload();
	await expect(editor(page)).toContainText('first changed');
	await expect(notice(page)).toHaveCount(0);
	expect(daemon.text('made-up/First.md')).toBe('first changed');
	expect(await page.evaluate(() => Object.keys(localStorage).join())).not.toContain('kept');
});

test('changes are saved before a note is archived', async ({ page }) => {
	const daemon = await open(page);
	await type(page, ' changed');
	await page.keyboard.press('Meta+Shift+a');
	await expect.poll(() => daemon.saves).toEqual(['made-up/First.md 200', 'archive']);
});

test('a note whose changes cannot be saved is not archived', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => 422;
	await type(page, ' changed');
	await page.keyboard.press('Meta+Shift+a');
	await expect(page.getByText('changes that are not saved yet')).toBeVisible();
	expect(daemon.saves).not.toContain('archive');
	await expect(editor(page)).toContainText('first changed');
});

test('changes are saved by the next window when a window is closed', async ({ page }) => {
	const daemon = await open(page);
	// No save gets through any more, as if the app was quit.
	daemon.answer = () => new Promise(() => {});
	await type(page, ' changed');
	const next = await page.context().newPage();
	await page.close({ runBeforeUnload: true });
	await expect.poll(() => page.isClosed()).toBe(true);
	daemon.answer = () => 200;
	await next.goto('/app/?vault=made-up');
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
	await expect(editor(next)).toContainText('first changed');
});

/**
 * Kills the processes of all open pages, as `kill -9` does. A crash that the browser is asked for
 * is not the same: its handler can hang, and then the page lives on.
 */
async function killRenderers(page: Page) {
	const browser = page.context().browser();
	const session = await browser!.newBrowserCDPSession();
	const { processInfo } = await session.send('SystemInfo.getProcessInfo');
	const renderers = processInfo.filter(({ type }) => type === 'renderer');
	expect(renderers.length).toBeGreaterThan(0);
	for (const { id } of renderers) process.kill(id, 'SIGKILL');
	await session.detach();
}

const locksOfPages = (page: Page) =>
	page.evaluate(async () => {
		const { held = [] } = await navigator.locks.query();
		return held.filter(({ name }) => name?.startsWith('notesmith:page:')).length;
	});

test('changes are saved by the next window when the page got no chance to do anything', async ({
	page
}) => {
	const daemon = await open(page);
	let sent = 0;
	daemon.answer = () => {
		sent += 1;
		return new Promise(() => {});
	};
	await page.evaluate(() => {
		for (const event of ['beforeunload', 'pagehide', 'visibilitychange']) {
			window.addEventListener(event, () => localStorage.setItem(`test:${event}`, 'seen'), true);
		}
	});
	await type(page, ' changed');
	await expect
		.poll(() => page.evaluate(() => Object.values(localStorage).join().includes('first changed')))
		.toBe(true);
	await expect.poll(() => sent).toBe(1);
	expect(await locksOfPages(page)).toBe(1);

	await killRenderers(page);
	// A page that is gone holds no lock, which a page without the app can see.
	const next = await page.context().newPage();
	await page.context().route('**/without-the-app', (route) =>
		route.fulfill({ contentType: 'text/html', body: '' })
	);
	await next.goto('/without-the-app');
	await expect.poll(() => locksOfPages(next)).toBe(0);
	const seen = () => Object.keys(localStorage).filter((key) => key.startsWith('test:'));
	expect(await next.evaluate(seen)).toEqual([]);
	expect(sent).toBe(1);
	expect(daemon.text('made-up/First.md')).toBe('first');

	daemon.answer = () => 200;
	await next.goto('/app/?vault=made-up');
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
});

test('a second window leaves alone what is typed in the first', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => 422;
	await type(page, ' changed');
	await expect.poll(() => daemon.saves.length).toBe(1);
	const next = await page.context().newPage();
	await next.goto('/app/?vault=made-up');
	await expect(editor(next)).toHaveText('first');
	await next.waitForTimeout(1500);
	expect(daemon.saves).toHaveLength(1);
});

test('leaving does not wait for the save, but opening the note again does', async ({ page }) => {
	const daemon = await open(page);
	let answer = (_status: number) => {};
	daemon.answer = () => new Promise((resolve) => (answer = resolve));
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(editor(page)).toHaveText('second');
	expect(daemon.text('made-up/First.md')).toBe('first');
	await page.getByRole('tab', { name: 'First' }).click();
	await expect(page.getByText('Loading...')).toBeVisible();
	answer(200);
	await expect(editor(page)).toContainText('first changed');
});

test('a text that could not be saved can be copied and saved again', async ({ page, context }) => {
	await context.grantPermissions(['clipboard-read', 'clipboard-write']);
	const daemon = await open(page);
	daemon.answer = () => 422;
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('First.md');
	await expect(editor(page)).toHaveText('second');

	// It is still there after a reload.
	await page.reload();
	await expect(notice(page)).toContainText('First.md');
	await notice(page).getByRole('button', { name: 'Copy' }).click();
	expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('first changed');

	daemon.answer = () => 200;
	await notice(page).getByRole('button', { name: 'Save again' }).click();
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
	await expect(notice(page)).toHaveCount(0);
});

test('a text that could not be saved is in the editor when its note is opened again', async ({
	page
}) => {
	const daemon = await open(page);
	daemon.answer = () => 422;
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('First.md');
	daemon.answer = () => 200;
	await page.getByRole('tab', { name: 'First' }).click();
	await expect(editor(page)).toContainText('first changed');
	await expect(notice(page)).toHaveCount(0);
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
});

test('a text replaces that of someone else only if the user says so', async ({ page }) => {
	const daemon = await open(page);
	const first = daemon.notes['made-up/First.md'];
	await type(page, ' changed');
	Object.assign(first, { body: 'theirs', hash: 'theirs' });
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('changed somewhere else');
	page.once('dialog', (dialog) => void dialog.dismiss());
	await notice(page).getByRole('button', { name: 'Save again' }).click();
	expect(first.body).toBe('theirs');
	page.once('dialog', (dialog) => void dialog.accept());
	await notice(page).getByRole('button', { name: 'Save again' }).click();
	await expect.poll(() => first.body.trimEnd()).toBe('first changed');
	await expect(notice(page)).toHaveCount(0);
});

test('what is typed while a save runs is not taken for saved', async ({ page }) => {
	const daemon = await open(page);
	const answers: ((status: number) => void)[] = [];
	daemon.answer = () => new Promise((resolve) => answers.push(resolve));
	await type(page, ' one');
	await expect.poll(() => answers.length).toBe(1);
	await type(page, ' two');
	answers[0](200);
	await expect.poll(() => answers.length).toBe(2);
	await expect(page.getByRole('tab', { name: 'First' }).locator('..')).toContainText('●');
	await page.getByRole('tab', { name: 'Second' }).click();
	answers[1](422);
	await expect.poll(() => answers.length).toBe(3);
	answers[2](422);
	await expect(notice(page)).toContainText('First.md');
	await expect(notice(page).locator('textarea')).toHaveValue('first one two');
});

test('closing asks only if a text can neither be saved nor kept', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => 422;
	await page.evaluate(() => {
		Storage.prototype.setItem = () => {
			throw new Error('full');
		};
	});
	await type(page, ' changed');
	const asked = page.waitForEvent('dialog');
	await page.close({ runBeforeUnload: true });
	const dialog = await asked;
	expect(dialog.type()).toBe('beforeunload');
	await dialog.dismiss();
	await expect(editor(page)).toContainText('first changed');
});

test('a save that waits in the queue does not replace a change made elsewhere', async ({ page }) => {
	const daemon = await open(page);
	const first = daemon.notes['made-up/First.md'];
	daemon.answer = () => 503;
	await type(page, ' changed');
	await expect.poll(() => daemon.saves.length).toBe(1);
	Object.assign(first, { body: 'theirs', hash: 'theirs' });
	daemon.answer = () => 200;
	await expect(page.getByText('changed on disk')).toBeVisible();
	await expect(editor(page)).toHaveText('first changed');
	expect(first.body).toBe('theirs');

	// The text is not lost with the note, and the queue does not send it any more.
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('First.md');
	const saves = daemon.saves.length;
	await page.waitForTimeout(3000);
	expect(daemon.saves).toHaveLength(saves);
	expect(first.body).toBe('theirs');

	await page.getByRole('tab', { name: 'First' }).click();
	await expect(editor(page)).toHaveText('theirs');
	await expect(notice(page).locator('textarea')).toHaveValue('first changed');
});

test('“Keep mine” saves a text of the queue that was refused', async ({ page }) => {
	const daemon = await open(page);
	const first = daemon.notes['made-up/First.md'];
	daemon.answer = () => 503;
	await type(page, ' changed');
	await expect.poll(() => daemon.saves.length).toBe(1);
	Object.assign(first, { body: 'theirs', hash: 'theirs' });
	daemon.answer = () => 200;
	await page.getByRole('button', { name: 'Keep mine' }).click();
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first changed');
	await expect(page.getByText('changed on disk')).toHaveCount(0);
});

test('a text that is discarded in the notice is not sent by the queue either', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => 503;
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('First.md', { timeout: 20_000 });
	const retry = page.getByText('Save failed - Click to retry');
	await expect(retry).toBeVisible();
	page.once('dialog', (dialog) => void dialog.accept());
	await notice(page).getByRole('button', { name: 'Discard' }).click();
	await expect(notice(page)).toHaveCount(0);
	await expect(retry).toHaveCount(0);

	daemon.answer = () => 200;
	const saves = daemon.saves.length;
	await page.evaluate(() => window.dispatchEvent(new Event('notesmith://wake')));
	await page.reload();
	await expect(editor(page)).toHaveText('second');
	await page.waitForTimeout(1500);
	expect(daemon.saves).toHaveLength(saves);
	expect(daemon.text('made-up/First.md')).toBe('first');
});

test('“Keep mine” replaces no change that comes after it', async ({ page, context }) => {
	const daemon = await open(page);
	const first = daemon.notes['made-up/First.md'];
	Object.assign(first, { body: 'theirs', hash: 'theirs' });
	await type(page, ' changed');
	await expect(page.getByText('changed on disk')).toBeVisible();
	daemon.answer = () => 503;
	const saves = daemon.saves.length;
	await page.getByRole('button', { name: 'Keep mine' }).click();
	await expect.poll(() => daemon.saves.length).toBeGreaterThan(saves);
	await page.goto('about:blank');

	Object.assign(first, { body: 'theirs again', hash: 'theirs-again' });
	daemon.answer = () => 200;
	const next = await context.newPage();
	await next.goto('/app/?vault=made-up');
	await expect(notice(next)).toContainText('First.md');
	await expect(notice(next).locator('textarea')).toHaveValue('first changed');
	expect(first.body).toBe('theirs again');
});

test('a save without an answer holds up neither its note nor a rename', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => new Promise(() => {});
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(editor(page)).toHaveText('second');
	await page.getByRole('tab', { name: 'First' }).click();
	await expect(editor(page)).toHaveText('first changed', { timeout: 10_000 });
	await page.keyboard.press('Meta+Shift+a');
	await expect(page.getByText('changes that are not saved yet')).toBeVisible({ timeout: 10_000 });
	expect(daemon.saves).not.toContain('archive');
});

test('without locks, a second window leaves the texts of the first alone', async ({ page, context }) => {
	await context.addInitScript(() =>
		Object.defineProperty(navigator, 'locks', { value: undefined })
	);
	const daemon = await open(page);
	let isAsked = false;
	daemon.answer = () => {
		isAsked = true;
		return new Promise(() => {});
	};
	await type(page, ' changed');
	await expect.poll(() => isAsked).toBe(true);
	daemon.answer = () => 200;
	const second = await context.newPage();
	await second.goto('/app/?vault=made-up');
	await expect(editor(second)).toHaveText('first');
	await second.waitForTimeout(2000);
	expect(daemon.saves).toEqual([]);

	await page.goto('about:blank');
	await expect.poll(() => daemon.text('made-up/First.md'), { timeout: 20_000 }).toBe('first changed');
});

test('two windows send what waits once, and both go on', async ({ page, context }) => {
	const daemon = await open(page);
	const second = await context.newPage();
	await second.goto('/app/?vault=made-up');
	await expect(editor(second)).toHaveText('first');
	await second.getByRole('tab', { name: 'Second' }).click();
	await expect(editor(second)).toHaveText('second');

	daemon.answer = () => 503;
	await type(page, ' of one');
	await type(second, ' of two');
	const retry = (window: Page) => window.getByText('Save failed - Click to retry');
	// A window also shows it when only the other one gave up. Once each text was sent for the first
	// time and three times again, no timer is left that could be faster than the click.
	for (const name of ['First', 'Second']) {
		const refused = () => daemon.saves.filter((save) => save === `made-up/${name}.md 503`);
		await expect.poll(() => refused().length).toBe(4);
	}
	await expect(retry(page)).toBeVisible();
	await expect(retry(second)).toBeVisible();

	daemon.saves = [];
	daemon.answer = () => 200;
	await retry(second).click();
	await expect.poll(() => daemon.saves.length).toBe(2);
	await expect(retry(page)).toHaveCount(0);
	await expect(retry(second)).toHaveCount(0);

	await type(page, ' and more');
	await type(second, ' and more');
	await expect.poll(() => daemon.text('made-up/First.md')).toBe('first of one and more');
	await expect.poll(() => daemon.text('made-up/Second.md')).toBe('second of two and more');
	expect(daemon.saves.filter((save) => !save.endsWith('200'))).toEqual([]);
	expect(daemon.saves).toHaveLength(4);
	for (const window of [page, second]) {
		await expect(window.getByText('changed on disk')).toHaveCount(0);
		await expect(notice(window)).toHaveCount(0);
	}
});

for (const isSavedAlready of [false, true]) {
	test(`a window that looks at the note leaves the newer text of the other one alone${isSavedAlready ? ', also if the older is saved' : ''}`, async ({ page, context }) => {
		const daemon = await open(page);
		daemon.answer = () => 422;
		await type(page, ' older');
		await page.getByRole('tab', { name: 'Second' }).click();
		await expect(notice(page)).toContainText('First.md');
		const second = await context.newPage();
		await second.goto('/app/?vault=made-up');
		const again = notice(second).getByRole('button', { name: 'Save again' });
		await expect(again).toBeVisible();
		await expect(editor(second)).toHaveText('second');

		const [asked, held] = [Promise.withResolvers<void>(), Promise.withResolvers<void>()];
		await second.route(/\/notes\/First\.md/, async (route) => {
			if (route.request().method() === 'PUT') return route.fallback();
			asked.resolve();
			await held.promise;
			const note = isSavedAlready ? { body: 'first older', hash: 'later' } : daemon.notes['made-up/First.md'];
			await route.fulfill({ json: { path: 'First.md', frontmatter: null, tasks: [], ...note } });
		});
		await again.click();
		await asked.promise;
		// Meanwhile the first window opens the note and goes on, and its save gets no answer.
		daemon.answer = () => new Promise(() => {});
		await page.getByRole('tab', { name: 'First' }).click();
		await expect(editor(page)).toHaveText('first older');
		await type(page, ' newer');
		const kept = () =>
			second.evaluate(() => {
				const keys = Object.keys(localStorage).filter((key) => key.startsWith('notesmith:kept:'));
				return keys.map((key) => JSON.parse(localStorage.getItem(key)!).text);
			});
		await expect.poll(kept).toEqual(['first older newer']);

		const sent = daemon.texts.length;
		const answer = second.waitForResponse(/\/notes\/First\.md/);
		held.resolve();
		await (await answer).finished();
		// The look has to be over, whatever came of it: the button can be used again, or is gone.
		await expect(second.locator('button:disabled', { hasText: 'Save again' })).toHaveCount(0);
		await second.evaluate(() => new Promise((resolve) => setTimeout(resolve)));
		expect(await kept()).toEqual(['first older newer']);
		expect(daemon.texts.slice(sent)).not.toContain('first older');
	});
}

/** So often both windows start at the same moment. Each window is a process of its own, so a few times are not enough to see it. */
const ROUNDS = Number(process.env.KEPT_ROUNDS ?? 10);

for (const how of ['refused', 'discarded', 'saved already'] as const) {
	test(`a newer text stays when the older one is ${how} in another window at the same moment`, async ({ page, context }) => {
		await open(page);
		const second = await context.newPage();
		await second.goto('/app/?vault=made-up');
		await expect(editor(second)).toHaveText('first');

		const newer: string[][] = [];
		for (let round = 0; round < ROUNDS; round += 1) {
			const path = `${how}-${round}.md`;
			const start = Date.now() + 250;
			const writes = page.evaluate(
				async ({ path, start }) => {
					const { NoteTexts } = await import('/app/src/lib/note-text.ts' as string);
					const texts = new NoteTexts({ queue: { hasQueued: async () => false, forget: async () => {}, save: () => new Promise(() => {}) } });
					const text = texts.openNote('v', path, 'v0');
					text.changed('first draft');
					text.keep();
					text.changed('first draft newer');
					while (Date.now() < start);
					text.keep();
				},
				{ path, start }
			);
			const meanwhile = second.evaluate(
				async ({ path, start, how }) => {
					const { NoteTexts } = await import('/app/src/lib/note-text.ts' as string);
					const wait = () => {
						while (Date.now() < start);
					};
					const queue = { hasQueued: async () => false, forget: async () => {}, save: () => new Promise(() => {}) };
					const body = how === 'saved already' ? 'first draft' : 'old';
					const getNote = async () => {
						if (how === 'saved already') wait();
						return { path, body, frontmatter: null, hash: 'v0' };
					};
					const texts = new NoteTexts({ queue, getNote });
					const { kept } = texts.deps;
					const find = () => kept.of('v', (it: string) => it === path)[0];
					while (!find() && Date.now() < start) await new Promise((resolve) => setTimeout(resolve, 5));
					const shown = find();
					if (!shown) return false;
					if (how === 'saved already') await texts.saveKept(shown);
					else if (how === 'discarded') {
						wait();
						await texts.discardKept(shown);
					} else {
						// This window sends what the other one left in the queue.
						const { SaveQueue } = await import('/app/src/lib/save-queue.ts' as string);
						const { ApiError } = await import('/app/src/lib/api/core.ts' as string);
						const save = { id: 1, vault: 'v', path, content: shown.text, timestamp: 0, retryCount: 0, expectedHash: 'v0' };
						const stored = { getAll: async () => [save], getCount: async () => 1, get: async () => save, update: async () => {}, dequeue: async () => {} };
						const putNote = async () => {
							wait();
							throw new ApiError('refused', 422);
						};
						await new SaveQueue({ autoInit: false, queue: stored, putNote }).flushOnReconnect();
					}
					return shown.text === 'first draft';
				},
				{ path, start, how }
			);
			await writes;
			// Else the other window came too late to see the older one, and this round says nothing.
			if (!(await meanwhile)) continue;
			await page.waitForTimeout(50);
			newer.push(
				await page.evaluate(async (path) => {
					const { keptTexts } = await import('/app/src/lib/kept-texts.ts' as string);
					return keptTexts.of('v', (it: string) => it === path).map(({ text }: { text: string }) => text);
				}, path)
			);
		}
		expect(newer.length).toBeGreaterThan(ROUNDS / 2);
		expect(newer.filter((texts) => !texts.includes('first draft newer'))).toEqual([]);
	});
}

test('a text for a note that is gone says so', async ({ page }) => {
	const daemon = await open(page);
	daemon.answer = () => 503;
	await type(page, ' changed');
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(notice(page)).toContainText('First.md');
	await page.route('**/notes/First.md', (route) =>
		route.fulfill({
			status: route.request().method() === 'PUT' ? 409 : 404,
			json: { error: 'made up' }
		})
	);
	await page.getByText('Save failed - Click to retry').click();
	await expect(notice(page)).toContainText('not there any more');
	await expect(page.getByText('Save failed')).toHaveCount(0);
});

test.describe('a change of the open note that the page hears of', () => {
	const id = 'made-up/First.md';
	const banner = (page: Page) => page.getByText('changed on disk');

	/** With an event stream that `tell` writes to, and saves that give up after 3 seconds. */
	async function openWithEvents(page: Page) {
		await fakeEvents(page);
		await page.addInitScript(() => {
			const timeout = AbortSignal.timeout.bind(AbortSignal);
			AbortSignal.timeout = (ms) => timeout(Math.min(ms, 3000));
		});
		const daemon = await open(page);
		// The page listens only once it has the list of notes.
		await page.waitForFunction(
			() => (window as unknown as { streams: unknown[] }).streams.length > 0
		);
		// The real one often tells the same change twice.
		const tell = (
			type = 'note.updated',
			path = 'First.md',
			hash = daemon.notes[id]?.hash
		) =>
			page.evaluate(
				(data) => {
					const { tell } = window as unknown as { tell: (data: string) => void };
					tell(data);
					tell(data);
				},
				JSON.stringify({
					vault: 'made-up',
					type,
					path,
					timestamp: '',
					hash: type === 'note.deleted' ? undefined : hash
				})
			);
		return { daemon, tell };
	}

	/**
	 * `tell` tells twice, which makes two looks at the disk, one after the other. Waits until both
	 * have their answer, so that none of them sees what the test does next. No list may come
	 * meanwhile, as it can lead to one more look.
	 */
	async function tellAndLook(daemon: Daemon, tell: () => Promise<void>) {
		daemon.heldLists = [];
		const { reads } = daemon;
		await tell();
		await expect.poll(() => daemon.reads).toBe(reads + 2);
	}

	/** The daemon writes the text at the last moment, and its answer is lost. */
	async function saveWithoutAnswer(page: Page, daemon: Daemon) {
		daemon.answer = () => new Promise(() => {});
		await type(page, ' one');
		await expect.poll(() => daemon.texts.length).toBe(1);
		daemon.answer = () => 200;
	}

	/** A note with a task whose status is one of the vault's own. */
	async function openWithTask(page: Page) {
		const { daemon } = await openWithEvents(page);
		const position = { line: 1, column: 1, offset: 0, length: 7 };
		const setGroup = (status_group: string) => {
			daemon.notes[id].tasks = [{ status_char: 'd', status_group, content: 'a', content_hash: 'x', position }];
		};
		daemon.notes[id].body = '- [d] a';
		setGroup('open');
		const tellConfig = () =>
			page.evaluate(() => {
				const { tell } = window as unknown as { tell: (data: string) => void };
				const config = { key: 'vault', status: 'changed' };
				tell(JSON.stringify({ vault: 'made-up', type: 'config.changed', path: '', timestamp: '', config }));
			});
		return { daemon, setGroup, tellConfig, box: editor(page).locator('input') };
	}

	test('the boxes follow the statuses of the vault, and the text stays as it was typed', async ({ page }) => {
		const { daemon, setGroup, tellConfig, box } = await openWithTask(page);
		await page.reload();
		await expect(box).not.toBeChecked();
		// Nothing of it may be saved or lost by the change.
		daemon.answer = () => new Promise(() => {});
		await type(page, ' typed');
		setGroup('done');
		await tellConfig();
		await expect(box).toBeChecked();
		await page.keyboard.insertText(' more');
		await expect(editor(page)).toContainText('a typed more');
		await expect(banner(page)).toHaveCount(0);
		await page.keyboard.press('ControlOrMeta+z');
		await expect(editor(page)).not.toContainText('typed');
		await expect(box).toBeChecked();
	});

	test('the boxes follow a change of the statuses while the note is read', async ({ page }) => {
		const { daemon, setGroup, tellConfig, box } = await openWithTask(page);
		daemon.heldReads = [];
		await page.reload();
		await expect.poll(() => daemon.heldReads!.length).toBeGreaterThan(0);
		await page.waitForFunction(() => (window as unknown as { streams: EventTarget[] }).streams.length > 0);
		setGroup('done');
		await tellConfig();
		const held = daemon.heldReads;
		daemon.heldReads = null;
		for (const release of held) release();
		await expect(box).toBeChecked();
	});

	for (const more of ['', ' two']) {
		test(`it is the own text, late, and ${more ? 'more' : 'nothing'} was typed`, async ({ page }) => {
			const { daemon, tell } = await openWithEvents(page);
			await saveWithoutAnswer(page, daemon);
			if (more) await type(page, more);
			daemon.write(id, daemon.texts[0]);
			await tell();
			await expect.poll(() => daemon.texts.length, { timeout: 15_000 }).toBeGreaterThan(1);
			await expect.poll(() => daemon.text(id)).toBe(`first one${more}`);
			await page.waitForTimeout(1500);
			await expect(editor(page)).toContainText(`first one${more}`);
			await expect(banner(page)).toHaveCount(0);
			await expect(page.getByRole('alert')).toHaveCount(0);
			await type(page, ' three');
			await expect.poll(() => daemon.text(id)).toBe(`first one${more} three`);
			await expect(banner(page)).toHaveCount(0);
		});
	}

	test('others changed the own late text', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		await saveWithoutAnswer(page, daemon);
		await type(page, ' two');
		daemon.write(id, daemon.texts[0]);
		await tell();
		daemon.write(id, 'first one, and theirs');
		await tell();
		await expect(banner(page)).toBeVisible();
		await page.waitForTimeout(4000);
		await expect(banner(page)).toBeVisible();
		await expect(editor(page)).toHaveText('first one two');
		expect(daemon.text(id)).toBe('first one, and theirs');
	});

	test('another window saved what this one could not', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.answer = () => 503;
		await type(page, ' one');
		await expect(page.getByText('Save failed - Click to retry')).toBeVisible();
		daemon.answer = () => 200;
		daemon.write(id, daemon.texts[0]);
		await tell();
		await page.waitForTimeout(1000);
		await expect(banner(page)).toHaveCount(0);
		await type(page, ' two');
		await expect.poll(() => daemon.text(id)).toBe('first one two');
		await expect(banner(page)).toHaveCount(0);
	});

	test('it cannot be read at first, and the editor stays', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.write(id, 'theirs');
		daemon.readAnswer = 500;
		await tellAndLook(daemon, tell);
		await expect(page.getByRole('alert')).toBeVisible();
		await expect(editor(page)).toHaveText('first');
		daemon.readAnswer = 200;
		await page.getByRole('alert').getByRole('button').first().click();
		await expect(editor(page)).toContainText('theirs');
		await expect(page.getByRole('alert')).toHaveCount(0);
	});

	test('a reload that fails leaves the text and the choice', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.answer = () => 422;
		await type(page, ' mine');
		await expect(page.getByRole('alert')).toBeVisible();
		daemon.write(id, 'theirs');
		await tellAndLook(daemon, tell);
		await expect(banner(page)).toBeVisible();
		daemon.readAnswer = 500;
		await page.getByRole('button', { name: 'Reload' }).click();
		await expect(page.getByText('trying to open this note')).toBeVisible();
		await expect(editor(page)).toHaveText('first mine');
		await expect(banner(page)).toBeVisible();
		daemon.readAnswer = 200;
		await page.getByRole('button', { name: 'Reload' }).click();
		await expect(editor(page)).toContainText('theirs');
		await expect(banner(page)).toHaveCount(0);
		await expect(notice(page)).toHaveCount(0);
	});

	test('what is typed while the note is read again stays', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.write(id, 'theirs');
		const held: (() => void)[] = (daemon.heldReads = []);
		const answer = async () => {
			await expect.poll(() => held.length).toBeGreaterThan(0);
			// All that ask for the same reason.
			await page.waitForTimeout(500);
			for (const go of held.splice(0)) go();
		};
		await tell();
		// First comes the look. Only then the editor reads the note.
		await answer();
		await expect.poll(() => held.length).toBeGreaterThan(0);
		await type(page, ' mine');
		await answer();
		daemon.heldReads = null;
		for (const go of held) go();
		await expect(banner(page)).toBeVisible();
		await expect(editor(page)).toHaveText('first mine');
		expect(daemon.text(id)).toBe('theirs');
	});

	const gone = (page: Page) => page.getByText('This note is not there any more');

	for (const [how, type_, path] of [
		['deleted', 'note.deleted', 'First.md'],
		['renamed', 'note.moved', 'Renamed.md']
	]) {
		test(`it says at once that the note was ${how}`, async ({ page }) => {
			const { daemon, tell } = await openWithEvents(page);
			const note = daemon.notes[id];
			delete daemon.notes[id];
			if (how === 'renamed') daemon.notes['made-up/Renamed.md'] = note;
			await tell(type_, path);
			await expect(gone(page)).toBeVisible();
			await expect(editor(page)).toHaveText('first');
			expect(daemon.saves).toEqual([]);

			await type(page, ' more');
			await expect.poll(() => daemon.saves).toContain(`${id} 404`);
			await page.waitForTimeout(1500);
			await expect(gone(page)).toBeVisible();
			await expect(page.getByText('Version mismatch')).toHaveCount(0);
			await expect(page.getByRole('alert')).toHaveCount(1);
			await expect(editor(page)).toHaveText('first more');
			expect(daemon.notes[id]).toBeUndefined();

			await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
			await page.getByRole('button', { name: 'Copy text' }).click();
			expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('first more');

			await page.getByRole('tab', { name: 'Second' }).click();
			await expect(notice(page)).toContainText('not there any more');
			expect(daemon.notes[id]).toBeUndefined();
		});
	}

	test('it goes on when the note is back', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		const note = daemon.notes[id];
		delete daemon.notes[id];
		await tellAndLook(daemon, () => tell('note.deleted'));
		await expect(gone(page)).toBeVisible();
		await type(page, ' more');
		await expect.poll(() => daemon.saves).toContain(`${id} 404`);
		daemon.notes[id] = note;
		await tell('note.created');
		await expect.poll(() => daemon.text(id)).toBe('first more');
		await expect(gone(page)).toHaveCount(0);
	});

	test('it is back while nobody could tell', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		const note = daemon.notes[id];
		delete daemon.notes[id];
		await tellAndLook(daemon, () => tell('note.deleted'));
		await expect(gone(page)).toBeVisible();
		daemon.heldLists = null;
		daemon.notes[id] = note;
		await page.evaluate(() => (window as unknown as { disconnect: () => void }).disconnect());
		await expect(gone(page)).toHaveCount(0);
		await expect(editor(page)).toHaveText('first');
	});

	test('it is deleted while a change is loaded', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.write(id, 'theirs');
		const held: (() => void)[] = (daemon.heldReads = []);
		await tell();
		await expect.poll(() => held.length).toBeGreaterThan(0);
		await page.waitForTimeout(500);
		for (const go of held.splice(0)) go();
		// Now the editor reads the change.
		await expect.poll(() => held.length).toBeGreaterThan(0);
		await page.waitForTimeout(500);
		daemon.heldReads = null;
		delete daemon.notes[id];
		await tell('note.deleted');
		await expect(gone(page)).toBeVisible();
		for (const go of held) go();
		await page.waitForTimeout(1000);
		await expect(gone(page)).toBeVisible();
		await expect(editor(page)).toHaveText('first');
	});

	test('it is deleted while a save has no answer', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		// Longer than this test waits.
		await page.evaluate(() => (AbortSignal.timeout = () => new AbortController().signal));
		daemon.answer = () => new Promise(() => {});
		await type(page, ' one');
		await expect.poll(() => daemon.texts.length).toBe(1);
		delete daemon.notes[id];
		await tell('note.deleted');
		await expect(gone(page)).toBeVisible({ timeout: 5_000 });
		await expect(editor(page)).toHaveText('first one');
	});

	test('it is archived here, and the list never comes', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.isMoving = true;
		daemon.heldLists = [];
		await editor(page).click();
		await page.keyboard.press('Meta+Shift+a');
		await expect(page.getByRole('tab', { name: 'Renamed' })).toBeVisible({ timeout: 5_000 });
		await tell('note.deleted');
		await expect(editor(page)).toHaveText('first');
		await type(page, ' more');
		await expect.poll(() => daemon.text('made-up/Renamed.md')).toBe('first more');
		await expect(page.getByRole('alert')).toHaveCount(0);
		expect(daemon.notes[id]).toBeUndefined();
	});

	test('it is archived here, which gives it another title', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		daemon.notes[id].title = 'Before';
		await tell('note.updated', 'First.md');
		await expect(page.locator('aside.sidebar').getByText('Before').first()).toBeVisible();
		daemon.isMoving = true;
		daemon.movedTitle = 'After';
		daemon.heldLists = [];
		await editor(page).click();
		await page.keyboard.press('Meta+Shift+a');
		await expect(page.getByRole('tab', { name: 'After' })).toBeVisible({ timeout: 5_000 });
		const viewed = await page.evaluate(() => localStorage.getItem('notesmith:recently-viewed'));
		expect(JSON.parse(viewed ?? '')['made-up'][0]).toMatchObject({
			path: 'Renamed.md',
			title: 'After'
		});
	});

	test('it changes once more after “Keep mine”', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		const first = daemon.notes[id];
		daemon.readAnswer = 500;
		Object.assign(first, { body: 'theirs', hash: 'theirs' });
		await type(page, ' mine');
		await expect(banner(page)).toBeVisible();
		await page.waitForTimeout(500);
		const saves = daemon.saves.length;

		daemon.readAnswer = 200;
		const held: (() => void)[] = (daemon.heldReads = []);
		Object.assign(first, { body: 'theirs again', hash: 'theirs-again' });
		await page.getByRole('button', { name: 'Keep mine' }).click();
		await expect.poll(() => held.length).toBe(1);
		// With each new list, the panel at the side reads the note too.
		daemon.heldLists = [];
		await tell();
		await expect.poll(() => held.length).toBe(2);
		// The version is known before the look at the disk ends.
		held[0]();
		await page.waitForTimeout(1500);
		expect(daemon.saves).toHaveLength(saves);
		daemon.heldReads = null;
		// On a slow machine the look can have given up, and the next one waits here.
		for (const go of held.slice(1)) go();
		await page.waitForTimeout(1500);
		await expect(banner(page)).toBeVisible();
		await expect(editor(page)).toHaveText('first mine');
		expect(first.body).toBe('theirs again');

		// Now the user knows of it.
		await page.getByRole('button', { name: 'Keep mine' }).click();
		await expect.poll(() => daemon.text(id)).toBe('first mine');
	});

	test('a late event of an own save, and the note cannot be read', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		await type(page, ' one');
		await expect.poll(() => daemon.text(id)).toBe('first one');
		const { hash } = daemon.notes[id];
		await type(page, ' two');
		await expect.poll(() => daemon.text(id)).toBe('first one two');
		await expect(page.locator('.dirty-dot')).toHaveCount(0);

		// Two looks: one waits for its answer here, and one for the first.
		daemon.heldLists = [];
		const held: (() => void)[] = (daemon.heldReads = []);
		const { reads } = daemon;
		await tell('note.updated', 'First.md', hash);
		await expect.poll(() => held.length).toBe(1);
		let save = () => {};
		daemon.answer = () => new Promise((resolve) => (save = () => resolve(200)));
		daemon.readAnswer = 500;
		daemon.heldReads = null;
		await type(page, ' three');
		held[0]();
		await expect.poll(() => daemon.reads).toBe(reads + 2);
		await expect(page.getByRole('alert')).toContainText('check this note on the disk');
		await expect(banner(page)).toHaveCount(0);
		await expect.poll(() => daemon.texts.at(-1)).toContain('first one two three');
		save();
		await expect.poll(() => daemon.text(id)).toBe('first one two three');
		// Looks again after the save, which also fails.
		await expect.poll(() => daemon.reads).toBe(reads + 3);
		await expect(page.getByRole('alert')).toContainText('check this note on the disk');
		await expect(banner(page)).toHaveCount(0);
		daemon.readAnswer = 200;
		await page.getByRole('button', { name: 'Try again' }).click();
		await expect(page.getByRole('alert')).toHaveCount(0);
		await expect(banner(page)).toHaveCount(0);
	});

	test('it is deleted while it is opened', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		const held: (() => void)[] = (daemon.heldReads = []);
		await page.getByRole('tab', { name: 'Second' }).click();
		await expect.poll(() => held.length).toBeGreaterThan(0);
		await page.waitForTimeout(500);
		daemon.heldLists = [];
		delete daemon.notes['made-up/Second.md'];
		await tell('note.deleted', 'Second.md');
		daemon.heldReads = null;
		for (const go of held) go();
		await expect(editor(page)).toHaveText('second');
		await expect(gone(page)).toBeVisible();
	});

	test('it is back after it could not be opened', async ({ page }) => {
		const { daemon, tell } = await openWithEvents(page);
		const second = 'made-up/Second.md';
		const note = daemon.notes[second];
		delete daemon.notes[second];
		await page.getByRole('tab', { name: 'Second' }).click();
		await expect(page.getByRole('alert')).toContainText('does not find this note any more');
		daemon.notes[second] = note;
		await tell('note.created', 'Second.md');
		await expect(editor(page)).toHaveText('second');
	});

	test('a note that is gone before it is opened', async ({ page }) => {
		const { daemon } = await openWithEvents(page);
		delete daemon.notes['made-up/Second.md'];
		await page.getByRole('tab', { name: 'Second' }).click();
		await expect(page.getByRole('alert')).toContainText('does not find this note any more');
	});
});
