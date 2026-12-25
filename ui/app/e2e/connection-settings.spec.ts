import { expect, test } from '@playwright/test';

test.describe.configure({ timeout: 90_000 });

test('the settings say when the token of a server has to be entered again', async ({ page }) => {
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => route.fulfill({ json: [] }));
	await page.addInitScript(() => {
		const server = { id: 'home', name: 'Home', url: 'https://home.example', has_token: true };
		const invoke = async (command: string, args: { url?: string; token?: string | null }) => {
			if (command === 'connection_list') return { active_id: 'local', servers: [{ ...server }] };
			if (command === 'connection_update') {
				// As the shell does it.
				server.has_token = args.url === server.url || args.token !== null;
				server.url = args.url!;
				return { ...server };
			}
			return null;
		};
		Object.assign(window, { __TAURI__: { core: { invoke }, event: { listen: async () => () => {} } } });
	});
	await page.goto('/app/settings?section=connection');
	await page.getByRole('button', { name: 'Edit' }).click({ timeout: 60_000 });
	await expect(page.getByText('A token is saved for this address.')).toBeVisible();

	const removed = page.getByText('has been removed');
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByRole('button', { name: 'Save' })).toHaveCount(0);
	await expect(removed).toHaveCount(0);

	await page.getByRole('button', { name: 'Edit' }).click();
	await page.getByLabel('Server URL').fill('https://other.example');
	await expect(page.getByText('will be removed')).toBeVisible();
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(removed).toBeVisible();
	await expect(page.getByTitle('An access token is stored')).toHaveCount(0);
});
