import { expect, test } from '@playwright/test';

const refusal = 'Agent jobs can only be turned on in the file .notesmith/vault.toml';

// The dev server compiles the whole app for the first page that needs it.
test.describe.configure({ timeout: 90_000 });
const firstLoad = { timeout: 60_000 };

const config = {
	name: 'made-up',
	capture: { folder: '', template: '' },
	daily: { folder: '', template: '', catch_up: false },
	editor: {
		live_preview: true,
		default_mode: 'source',
		strict_line_breaks: false,
		show_line_numbers: true,
		hide_duplicate_h1: true,
		paste_url_image_whitelist: ''
	},
	git: { enabled: false },
	hooks: {},
	embed: { enabled: false },
	jobs: [{ name: 'briefing', at: '07:30', agent: { prompt: 'daily-note' } }]
};
const saved = { config, hash: 'one', path: '.notesmith/vault.toml', warnings: {} };

test('the settings say why the jobs were refused', async ({ page }) => {
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const url = route.request().url();
		if (url.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/made-up', is_default: true }] });
		}
		if (!url.endsWith('/config')) return route.fulfill({ json: [] });
		if (route.request().method() === 'GET') return route.fulfill({ json: saved });
		// The file changed in the meantime, and there the job is turned off.
		if (route.request().headers()['if-match']?.includes('one')) {
			return route.fulfill({ status: 409, json: { ...saved, error: 'conflict', hash: 'two' } });
		}
		const errors = { 'jobs[0].enabled': refusal };
		return route.fulfill({ status: 422, json: { error: 'validation_failed', errors } });
	});
	await page.goto('/app/settings?section=editor');
	await page.getByLabel('Strict line breaks').click(firstLoad);
	await page.getByRole('button', { name: 'Overwrite' }).click();
	await expect(page.getByRole('alert').getByText(refusal)).toBeVisible();
});
