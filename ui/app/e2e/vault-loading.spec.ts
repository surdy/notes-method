import { expect, test, type Page } from '@playwright/test';

// The dev server compiles the whole app for the first page that needs it.
test.describe.configure({ timeout: 120_000 });

const REASON = 'The vault is still being loaded.';

/** A daemon with two notes, which answers for its vault only while `isLoading` is false. */
async function serve(page: Page) {
	const daemon = {
		isLoading: true,
		body: 'first',
		refused: new Set<string>(),
		saves: [] as string[]
	};
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const request = route.request();
		const url = decodeURIComponent(new URL(request.url()).pathname);
		if (url.endsWith('/api/app/vaults')) {
			const problem = daemon.isLoading ? REASON : null;
			const vault = { name: 'made-up', path: '/made-up', is_default: true, problem };
			return route.fulfill({ json: [vault] });
		}
		const rest = /\/api\/v\/made-up\/(.*)$/.exec(url)?.[1];
		if (rest && daemon.isLoading) {
			daemon.refused.add(`${request.method()} ${rest}`);
			return route.fulfill({
				status: 503,
				headers: { 'Retry-After': '2' },
				json: { error: 'vault_loading', message: REASON }
			});
		}
		if (rest === 'notes') {
			const note = (title: string) => ({ path: `${title}.md`, title, tags: [], frontmatter: null });
			return route.fulfill({ json: ['First', 'Second'].map(note) });
		}
		if (rest === 'notes/First.md') {
			if (request.method() === 'PUT') {
				daemon.body = request.postDataJSON().content;
				daemon.saves.push(daemon.body);
			}
			const hash = `v${daemon.saves.length}`;
			const { body } = daemon;
			return route.fulfill({ json: { path: rest.slice(6), frontmatter: null, tasks: [], body, hash } });
		}
		return route.fulfill({ json: [] });
	});
	await page.addInitScript(() => {
		const tabs = [{ path: 'First.md', title: 'First', viewMode: 'source' }];
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs, activeIndex: 0 }));
	});
	return daemon;
}

const editor = (page: Page) => page.locator('.cm-content');
const tree = (page: Page) => page.locator('#left-sidebar').getByText('Second', { exact: true });
const banner = (page: Page) => page.getByRole('status').filter({ hasText: REASON });

test('a window that opens before its vault is loaded shows all of it afterwards', async ({ page }) => {
	const daemon = await serve(page);
	await page.goto('/app/?vault=made-up');
	await expect(banner(page)).toBeVisible({ timeout: 60_000 });
	const end = Date.now() + 15_000;
	while (Date.now() < end) {
		await expect(banner(page)).toBeVisible();
		await expect(page.getByRole('tab', { name: 'First' })).toBeVisible();
		await expect(page.getByText(/no longer exists|not there any more|Try again/)).toHaveCount(0);
		await page.waitForTimeout(500);
	}
	expect([...daemon.refused]).toContain('GET notes');
	daemon.isLoading = false;
	await expect(editor(page)).toHaveText('first', { timeout: 10_000 });
	await expect(tree(page).first()).toBeVisible();
	await expect(banner(page)).toHaveCount(0);
});

test('a text typed while the vault is loaded again is saved afterwards', async ({ page }) => {
	const daemon = await serve(page);
	daemon.isLoading = false;
	await page.goto('/app/?vault=made-up');
	await expect(editor(page)).toHaveText('first', { timeout: 60_000 });
	daemon.isLoading = true;
	await editor(page).click();
	await page.keyboard.press('Control+End');
	await page.keyboard.insertText(' changed');
	await expect(banner(page)).toBeVisible();
	await page.waitForTimeout(5000);
	expect(daemon.saves).toEqual([]);
	expect([...daemon.refused]).toContain('PUT notes/First.md');
	await expect(editor(page)).toHaveText('first changed');
	daemon.isLoading = false;
	await expect.poll(() => daemon.saves.length, { timeout: 10_000 }).toBe(1);
	expect(daemon.saves[0]).toContain('first changed');
	await expect(banner(page)).toHaveCount(0);
	await expect(page.getByRole('region', { name: 'Changes that are not saved' })).toHaveCount(0);
});
