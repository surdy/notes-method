import { expect, test, type Page } from '@playwright/test';

type Saved = { url: string; body: { text: string; title?: string } };

/** Opens the real app with a made-up server, and returns the captures it gets. */
async function openApp(page: Page, path = '/app/?vault=made-up'): Promise<Saved[]> {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const saved: Saved[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const request = route.request();
		const url = new URL(request.url()).pathname;
		if (request.method() === 'POST' && url.endsWith('/capture')) {
			saved.push({ url, body: request.postDataJSON() });
			return route.fulfill({ status: 201, json: { path: 'Inbox/New.md', hash: 'h' } });
		}
		return route.fulfill({
			json: url.endsWith('/api/app/vaults')
				? [{ name: 'made-up', path: '/made-up', is_default: true }]
				: []
		});
	});
	await page.goto(path);
	return saved;
}

/** What the desktop shell runs in the page for a capture link. */
function openLink(page: Page, text: string, vault = 'made-up') {
	return page.evaluate(
		(capture) => {
			const target = window as unknown as { notesmithCaptures?: unknown[] };
			(target.notesmithCaptures = target.notesmithCaptures || []).push(capture);
			window.dispatchEvent(new Event('notesmith://capture'));
		},
		{ vault, text }
	);
}

const form = (page: Page) => page.getByRole('dialog', { name: 'Quick capture' });
const text = (page: Page) => form(page).getByLabel('Text of the note');
const save = (page: Page) => form(page).getByRole('button', { name: 'Save' });

test('a link fills in quick capture, and only the user saves it', async ({ page }) => {
	const saved = await openApp(page);
	await expect(page.getByText('made-up').first()).toBeVisible({ timeout: 60_000 });

	const markup = '<img src=x onerror="document.title=1">\n\n- [ ] second';
	await openLink(page, markup, 'other vault');
	await expect(text(page)).toHaveValue(markup);
	await expect(text(page)).toBeFocused();
	await expect(form(page)).toContainText('other vault');
	await expect(form(page).locator('img')).toHaveCount(0);

	// A key or click that was meant for something else does not save.
	await expect(save(page)).toBeDisabled();
	await page.keyboard.press('Control+Enter');
	await expect(save(page)).toBeEnabled();
	await page.keyboard.press('Enter');
	expect(saved).toEqual([]);

	await text(page).fill(`${markup}\nmine`);
	await form(page).getByLabel('Title').fill('A title');
	await save(page).click();
	await expect(form(page)).toHaveCount(0);
	expect(saved).toEqual([
		{
			url: '/api/v/other%20vault/capture',
			body: { text: `${markup}\nmine`, title: 'A title' }
		}
	]);
});

test('text of a link cannot set frontmatter, and the user sees all of it', async ({ page }) => {
	const saved = await openApp(page);
	await openLink(page, '---\nstatus: active\n---\nbody');
	const shown = '\\---\nstatus: active\n---\nbody';
	await expect(text(page)).toHaveValue(shown, { timeout: 60_000 });
	await expect(form(page)).toContainText('A backslash before the first line');
	await save(page).click();
	await expect(form(page)).toHaveCount(0);
	expect(saved.map(({ body }) => body.text)).toEqual([shown]);
});

test('several links wait for each other', async ({ page }) => {
	const saved = await openApp(page);
	await openLink(page, 'one');
	await expect(text(page)).toHaveValue('one', { timeout: 60_000 });
	await text(page).fill('one, edited');
	await openLink(page, 'two');
	await openLink(page, 'three');
	await expect(text(page)).toHaveValue('one, edited');
	await expect(form(page)).toContainText('2 more waiting');

	// Escape does not throw away what the user wrote.
	await page.keyboard.press('Escape');
	await expect(text(page)).toHaveValue('one, edited');

	await expect(save(page)).toBeEnabled();
	await save(page).dblclick();
	await expect(text(page)).toHaveValue('two');
	expect(saved.map(({ body }) => body.text)).toEqual(['one, edited']);

	await page.keyboard.press('Escape');
	await expect(text(page)).toHaveValue('three');
	await form(page).getByRole('button', { name: 'Discard' }).click();
	await expect(form(page)).toHaveCount(0);
	expect(saved).toHaveLength(1);
});

test('a link does not touch what the user is capturing', async ({ page }) => {
	const saved = await openApp(page);
	await expect(page.getByText('made-up').first()).toBeVisible({ timeout: 60_000 });
	await page.keyboard.press('Meta+Shift+n');
	const own = page.getByPlaceholder("What's on your mind?");
	await own.fill('my own thought');

	await openLink(page, 'from a link');
	await expect(page.getByRole('status').filter({ hasText: 'A link wants' })).toBeVisible();
	await expect(form(page)).toHaveCount(0);
	await expect(own).toHaveValue('my own thought');
	await expect(own).toBeFocused();

	await own.press('Enter');
	await page.getByPlaceholder('Auto-generated if empty').press('Enter');
	await expect(text(page)).toHaveValue('from a link');
	expect(saved.map(({ body }) => body.text)).toEqual(['my own thought']);
});

test('a text that could not be saved stays', async ({ page }) => {
	await openApp(page);
	await page.route('**/capture', (route) => route.fulfill({ status: 500, json: {} }));
	await openLink(page, 'one');
	await expect(text(page)).toHaveValue('one', { timeout: 60_000 });
	await save(page).click();
	await expect(form(page).getByRole('alert')).toContainText('could not be saved');
	await expect(text(page)).toHaveValue('one');
	await expect(save(page)).toBeEnabled();
});

test('after a lost answer the user can look first, and nothing is saved twice', async ({ page }) => {
	await openApp(page);
	let requests = 0;
	await page.route('**/capture', (route) => {
		requests += 1;
		return route.abort('connectionreset');
	});
	await openLink(page, 'one');
	await expect(text(page)).toHaveValue('one', { timeout: 60_000 });
	await save(page).click();
	await expect(form(page).getByRole('alert')).toContainText('may have done it even so');
	await form(page).getByRole('button', { name: 'Look first' }).click();
	await expect(form(page)).toHaveCount(0);
	await page.waitForTimeout(1500);
	expect(requests).toBe(1);
	await page.getByRole('button', { name: 'Show it' }).click();
	await expect(text(page)).toHaveValue('one');
});

test('a link also reaches the settings page', async ({ page }) => {
	await openApp(page, '/app/settings?vault=made-up');
	await openLink(page, 'one');
	await expect(text(page)).toHaveValue('one', { timeout: 60_000 });
});

test('texts of links wait again after a reload, and are still not saved', async ({ page }) => {
	const saved = await openApp(page);
	await openLink(page, 'one', 'other vault');
	await expect(text(page)).toHaveValue('one', { timeout: 60_000 });
	await openLink(page, 'two');
	await text(page).fill('one, edited');
	await page.reload();
	await expect(text(page)).toHaveValue('one, edited');
	await expect(form(page)).toContainText('comes from a link');
	await expect(form(page)).toContainText('other vault');
	await expect(save(page)).toBeDisabled();
	await page.keyboard.press('Escape');
	await expect(text(page)).toHaveValue('one, edited');

	// It never gets into the form of the user's own captures.
	await form(page).getByRole('button', { name: 'Discard', exact: true }).click();
	await expect(text(page)).toHaveValue('two');
	await form(page).getByRole('button', { name: 'Discard', exact: true }).click();
	await page.reload();
	await expect(page.getByText('made-up').first()).toBeVisible();
	await expect(form(page)).toHaveCount(0);
	await page.keyboard.press('Meta+Shift+n');
	await expect(page.getByPlaceholder("What's on your mind?")).toHaveValue('');
	expect(saved).toEqual([]);
});
