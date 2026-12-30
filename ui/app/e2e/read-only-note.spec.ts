import { expect, test } from '@playwright/test';

/** In the old viewer. `reading-view.spec.ts` has the same for the new one. */
test('a task in a read-only note stays as it is, and the reason is shown', async ({ page }) => {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const message = 'nothing was saved: Note.md is read-only';
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const path = new URL(route.request().url()).pathname;
		if (path.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (path.includes('/html/')) {
			const box = '<input data-toggle-task="key one done" type="checkbox" disabled="">';
			const headers = { 'X-Notesmith-Task-Key': 'key' };
			return route.fulfill({ contentType: 'text/html', headers, body: `<ul><li>${box} One</li></ul>` });
		}
		if (path.endsWith('/tasks/toggle')) {
			return route.fulfill({ status: 403, json: { error: 'note_read_only', message } });
		}
		if (path.endsWith('/notes/Note.md')) {
			return route.fulfill({
				json: { path: 'Note.md', body: '- [ ] One', frontmatter: null, tasks: [], hash: 'h' }
			});
		}
		const notes = [{ path: 'Note.md', title: 'Note', tags: [] }];
		return route.fulfill({ json: path.endsWith('/notes') ? notes : [] });
	});
	await page.addInitScript(() => {
		localStorage.setItem('notesmith.newPage', '0');
		const tab = { path: 'Note.md', title: 'Note', viewMode: 'reading' };
		localStorage.setItem('notesmith:tabs:made-up', JSON.stringify({ tabs: [tab], activeIndex: 0 }));
	});
	await page.goto('/app/?vault=made-up');

	const box = page.locator('.note-html input');
	await expect(box).toBeEnabled({ timeout: 60_000 });
	await box.click();
	await expect(page.getByText(message)).toBeVisible();
	await expect(box).not.toBeChecked();
});
