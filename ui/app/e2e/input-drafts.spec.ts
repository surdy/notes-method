import { expect, test, type Page } from '@playwright/test';

/** Opens the real app with a made-up server that has one template, and refuses while `isDown`. */
async function openApp(page: Page) {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	const server = { isDown: false, saved: [] as unknown[] };
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const request = route.request();
		const url = new URL(request.url()).pathname;
		const isSave = /\/(capture|notes|templates\/[^/]+\/instantiate|templates\/instantiate)$/.test(url);
		if (request.method() === 'POST' && isSave) {
			if (server.isDown) return route.fulfill({ status: 500, json: {} });
			server.saved.push(request.postDataJSON());
			return route.fulfill({ status: 201, json: { path: 'Inbox/New.md', hash: 'h' } });
		}
		if (url.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/made-up', is_default: true }] });
		}
		if (url.endsWith('/templates')) {
			const prompts = [{ name: 'customer', type: 'text', required: true }];
			return route.fulfill({ json: [{ name: 'Meeting', description: '', prompts }] });
		}
		return route.fulfill({ json: [] });
	});
	await page.goto('/app/?vault=made-up');
	await expect(page.getByText('made-up').first()).toBeVisible({ timeout: 60_000 });
	return server;
}

const dialog = (page: Page) => page.getByRole('dialog');

const forms: Record<string, { open: (page: Page) => Promise<void>; steps: number }> = {
	'Quick Capture': { open: (page) => page.keyboard.press('Meta+Shift+n'), steps: 2 },
	'a new note': { open: (page) => page.keyboard.press('Meta+n'), steps: 2 },
	'a new note from the sidebar': {
		open: (page) => page.getByRole('button', { name: 'New note' }).first().click(),
		steps: 2
	},
	'the prompts of a template': {
		open: async (page) => {
			await page.keyboard.press('Meta+p');
			await page.keyboard.type('New Note from Template');
			await page.keyboard.press('Enter');
			await dialog(page).getByText('Meeting').click();
			await expect(page.getByPlaceholder('Enter customer...')).toBeVisible();
		},
		steps: 1
	}
};

for (const [name, { open, steps }] of Object.entries(forms)) {
	test(`${name} keeps the text until it is saved`, async ({ page }) => {
		const server = await openApp(page);
		const field = dialog(page).locator('input');
		await open(page);
		await field.fill('a long thought');

		await field.press('Escape');
		await expect(dialog(page)).toHaveCount(0);
		await open(page);
		await expect(field).toHaveValue('a long thought');
		await dialog(page).click({ position: { x: 2, y: 2 } });
		await expect(dialog(page)).toHaveCount(0);

		await page.reload();
		await expect(page.getByText('made-up').first()).toBeVisible();
		await open(page);
		await expect(field).toHaveValue('a long thought');

		server.isDown = true;
		for (let step = 0; step < steps; step += 1) await field.press('Enter');
		await expect(dialog(page).getByRole('alert')).toContainText('Your text is still here');
		await expect(field).toHaveValue('a long thought');
		expect(server.saved).toEqual([]);

		server.isDown = false;
		for (let step = 0; step < steps; step += 1) await field.press('Enter');
		await expect(dialog(page)).toHaveCount(0);
		expect(server.saved).toHaveLength(1);
		expect(JSON.stringify(server.saved)).toContain('a long thought');
		await open(page);
		await expect(field).toHaveValue('');
	});
}

test('an old text can be thrown away', async ({ page }) => {
	await openApp(page);
	const field = dialog(page).locator('input');
	await page.keyboard.press('Meta+Shift+n');
	await field.fill('not that');
	await field.press('Escape');
	await page.keyboard.press('Meta+Shift+n');
	await dialog(page).getByRole('button', { name: 'Start over' }).click();
	await expect(field).toHaveValue('');
	await expect(field).toBeFocused();
	await field.press('Escape');
	await page.keyboard.press('Meta+Shift+n');
	await expect(field).toHaveValue('');
	await expect(dialog(page).getByRole('button', { name: 'Start over' })).toHaveCount(0);
});

test('a lost answer makes no second note, and the user looks first', async ({ page }) => {
	const server = await openApp(page);
	await page.route('**/capture', async (route) => {
		server.saved.push(route.request().postDataJSON());
		await route.abort('connectionreset');
	});
	const field = dialog(page).locator('input');
	await page.keyboard.press('Meta+Shift+n');
	await field.fill('a long thought');
	await field.press('Enter');
	await field.press('Enter');
	await expect(dialog(page).getByRole('alert')).toContainText('may have done it even so');
	await expect(dialog(page).getByRole('alert')).toContainText('Your text is still here');
	await page.waitForTimeout(1500);
	expect(server.saved).toHaveLength(1);

	await field.press('Escape');
	await expect(dialog(page)).toHaveCount(0);
	await page.keyboard.press('Meta+Shift+n');
	await expect(field).toHaveValue('a long thought');
});
