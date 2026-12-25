import { expect, test, type Page } from '@playwright/test';

/** A daemon with two notes that refuses a save which expects another text than it has. */
async function openNotes(page: Page, answerSave: (path: string) => Promise<number | void>) {
	const notes: Record<string, { body: string; hash: string }> = {
		'First.md': { body: 'first', hash: 'first-0' },
		'Second.md': { body: 'second', hash: 'second-0' }
	};
	const answers: string[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, async (route) => {
		const url = decodeURIComponent(new URL(route.request().url()).pathname);
		if (url.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (url.endsWith('/notes')) {
			return route.fulfill({
				json: Object.keys(notes).map((path) => ({
					path,
					title: path.replace('.md', ''),
					tags: []
				}))
			});
		}
		const path = Object.keys(notes).find((path) => url.endsWith(`/notes/${path}`));
		if (!path) {
			return route.fulfill({ json: [] });
		}
		const note = notes[path];
		if (route.request().method() !== 'PUT') {
			return route.fulfill({ json: { path, frontmatter: null, tasks: [], ...note } });
		}
		const { content, expected_hash } = route.request().postDataJSON();
		let status = (await answerSave(path)) ?? 200;
		if (status === 200 && expected_hash && expected_hash !== note.hash) {
			status = 409;
		}
		answers.push(`${path} ${status}`);
		if (status !== 200) {
			return route.fulfill({ status, json: { error: 'made up' } });
		}
		note.body = content;
		note.hash += '+';
		return route.fulfill({ json: { path, hash: note.hash } });
	});
	await page.addInitScript(() => {
		const tabs = ['First', 'Second'].map((title) => ({
			path: `${title}.md`,
			title,
			viewMode: 'source'
		}));
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs, activeIndex: 0 }));
	});
	await page.goto('/app/?vault=made-up');
	return { notes, answers };
}

async function type(page: Page, text: string) {
	await page.locator('.cm-content').click();
	await page.keyboard.press('Control+End');
	await page.keyboard.type(text);
}

// The dev server compiles the whole app for the first page that needs it.
test.describe.configure({ timeout: 90_000 });

test('a save that ends after another note was opened changes nothing there', async ({ page }) => {
	let answer = () => {};
	const { notes, answers } = await openNotes(page, (path) =>
		path === 'First.md' ? new Promise((resolve) => (answer = resolve)) : Promise.resolve()
	);
	const saving = page.waitForRequest((request) => request.method() === 'PUT');
	await expect(page.locator('.cm-content')).toHaveText('first');
	await type(page, ' changed');
	await saving;
	await page.getByRole('tab', { name: 'Second' }).click();
	await expect(page.locator('.cm-content')).toHaveText('second');
	answer();
	await expect.poll(() => answers).toEqual(['First.md 200']);

	await type(page, ' changed');
	await expect.poll(() => answers).toEqual(['First.md 200', 'Second.md 200']);
	expect(notes['First.md'].body).toContain('first changed');
	expect(notes['Second.md'].body).toContain('second changed');
	await expect(page.getByText('changed on disk')).toHaveCount(0);
});

test('a note can be saved again after the queue sent its last save', async ({ page }) => {
	let isDown = true;
	const { notes, answers } = await openNotes(page, async () => {
		if (isDown) {
			isDown = false;
			return 503;
		}
	});
	await expect(page.locator('.cm-content')).toHaveText('first');
	await type(page, ' one');
	await expect.poll(() => answers).toEqual(['First.md 503', 'First.md 200']);
	await type(page, ' two');
	await expect.poll(() => answers).toEqual(['First.md 503', 'First.md 200', 'First.md 200']);
	expect(notes['First.md'].body).toContain('first one two');
	await expect(page.getByText('changed on disk')).toHaveCount(0);
});
