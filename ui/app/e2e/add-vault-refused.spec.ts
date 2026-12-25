import { expect, test } from '@playwright/test';

const refusal = 'Vaults can only be added on the computer where the daemon runs';
const deleteRefusal = 'Files can only be deleted on the computer where the daemon runs';

// The dev server compiles the whole app for the first page that needs it.
test.describe.configure({ timeout: 90_000 });
const firstLoad = { timeout: 60_000 };

test.beforeEach(async ({ page }) => {
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const url = route.request().url();
		if (url.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/made-up', is_default: true }] });
		}
		return route.fulfill({
			json: url.endsWith('/api/capabilities')
				? { add_vault_refusal: refusal, delete_vault_files_refusal: deleteRefusal }
				: []
		});
	});
});

test('the dialog says why no vault can be added', async ({ page }) => {
	await page.goto('/app/');
	await expect(page.getByText('made-up').first()).toBeVisible(firstLoad);
	await page.evaluate(() =>
		window.dispatchEvent(new CustomEvent('notesmith://open-folder-as-vault'))
	);
	const dialog = page.getByRole('dialog');
	await expect(dialog.getByText(refusal)).toBeVisible();
	await expect(dialog.getByRole('textbox')).toHaveCount(0);
	await dialog.getByRole('button', { name: 'Close' }).click();
	await expect(dialog).toHaveCount(0);
});

test('the settings say why no vault can be added', async ({ page }) => {
	await page.goto('/app/settings?section=vaults');
	await expect(page.getByText(refusal)).toBeVisible(firstLoad);
	await expect(page.getByRole('button', { name: 'Add Vault' })).toHaveCount(0);
});

test('a vault can be removed, but not its files', async ({ page }) => {
	await page.goto('/app/settings?section=vaults');
	await page.getByRole('button', { name: 'Remove', exact: true }).click(firstLoad);
	const dialog = page.getByRole('dialog');
	await expect(dialog.getByText(deleteRefusal)).toBeVisible();
	await expect(dialog.getByRole('checkbox')).toBeDisabled();
	await expect(dialog.getByRole('button', { name: 'Remove', exact: true })).toBeEnabled();
});
