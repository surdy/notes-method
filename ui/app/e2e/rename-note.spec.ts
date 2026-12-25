import { expect, test } from '@playwright/test';

test('a rename says how many notes still link to the old name', async ({ page }) => {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	let name = 'Old';
	const long = `${'longname'.repeat(15)}.md`;
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const path = decodeURIComponent(new URL(route.request().url()).pathname);
		if (path.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (path.endsWith('/notes-rename/Old.md')) {
			name = route.request().postDataJSON().name;
			return route.fulfill({
				json: {
					from: 'Old.md',
					to: `${name}.md`,
					references_rewritten: 3,
					notes_not_updated: [long, 'Closed.md']
				}
			});
		}
		if (path.includes('/html/')) {
			return route.fulfill({ contentType: 'text/html', body: '<p>text</p>' });
		}
		if (path.endsWith(`/notes/${name}.md`)) {
			return route.fulfill({
				json: { path: `${name}.md`, body: 'text', frontmatter: null, tasks: [], hash: 'h' }
			});
		}
		const notes = [{ path: `${name}.md`, title: name, tags: [] }];
		return route.fulfill({ json: path.endsWith('/notes') ? notes : [] });
	});
	await page.addInitScript(() => {
		const tab = { path: 'Old.md', title: 'Old', viewMode: 'reading' };
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs: [tab], activeIndex: 0 }));
	});
	await page.goto('/app/?vault=made-up');

	await page.locator('.title-header').click();
	const input = page.getByRole('textbox', { name: 'Note name' });
	await input.fill('New');
	await input.press('Enter');
	const notice = page.getByText(`2 notes may still link to the old name: ${long}, Closed.md`);
	await expect(notice).toBeVisible();
	await expect(page.locator('.title-header')).toHaveText('New');
	expect(await notice.evaluate((text) => text.scrollWidth - text.clientWidth)).toBe(0);
	// Other notices are gone after 4 seconds.
	await page.waitForTimeout(6000);
	await expect(notice).toBeVisible();
});
