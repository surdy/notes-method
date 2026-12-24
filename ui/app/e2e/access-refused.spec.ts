import { expect, test } from '@playwright/test';

test('shows why the server refuses the app, and starts once it does not', async ({ page }) => {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const firstLoad = { timeout: 60_000 };
	const message = 'To reach it under that name, add the name to allowed_hosts';
	let refused = true;
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) =>
		refused
			? route.fulfill({ status: 403, json: { error: 'host_not_allowed', message } })
			: route.fulfill({
					json: route.request().url().endsWith('/api/app/vaults')
						? [{ name: 'made-up', path: '/made-up', is_default: true }]
						: []
				})
	);

	await page.goto('/app/');
	const alert = page.getByRole('alert').filter({ hasText: message });
	await expect(alert).toBeVisible(firstLoad);

	refused = false;
	await alert.getByRole('button', { name: 'Try again' }).click();
	await expect(page.getByText('made-up').first()).toBeVisible();
	await expect(alert).toHaveCount(0);
});
