import { expect, test } from '@playwright/test';

test('files that a commit left out can be committed in a second step', async ({ page }) => {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const commits: unknown[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const request = route.request();
		const url = new URL(request.url()).pathname;
		if (url.endsWith('/git/commit')) {
			const body = request.postDataJSON();
			commits.push(body);
			return route.fulfill({
				json: body.include_held
					? { committed: true, sha: 'abc', files: ['Gone.md'], held: [] }
					: { committed: false, sha: null, files: [], held: ['Gone.md'] }
			});
		}
		if (url.endsWith('/git/status')) {
			return route.fulfill({
				json: { changed: ['Gone.md'], staged: [], untracked: [], clean: false }
			});
		}
		if (url.endsWith('/config')) {
			const config = { git: { enabled: true }, editor: {}, appearance: {} };
			return route.fulfill({ json: { config, hash: 'h', path: '', warnings: {} } });
		}
		return route.fulfill({
			json: url.endsWith('/api/app/vaults')
				? [{ name: 'made-up', path: '/made-up', is_default: true }]
				: []
		});
	});
	await page.goto('/app/?vault=made-up');
	await page.getByRole('button', { name: '1 changed' }).click({ timeout: 60_000 });

	const dialog = page.getByRole('dialog');
	await dialog.getByRole('button', { name: 'Commit now' }).click();
	await expect(page.getByText('Nothing committed. Left out for now')).toBeVisible();
	await dialog.getByText('Left out for now: 1 file').click();
	await expect(dialog.getByText('Gone.md')).toBeVisible();
	expect(commits).toEqual([{}]);

	await dialog.getByRole('button', { name: 'Commit these too' }).click();
	await expect(dialog.getByRole('button', { name: 'Commit these too' })).toHaveCount(0);
	expect(commits).toEqual([{}, { include_held: true }]);
});
