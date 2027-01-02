import { expect, test, type Page } from '@playwright/test';

/** Opens a vault with the note `Old.md`. `links` is what the daemon says of them after a rename. */
async function openNote(page: Page, links: object): Promise<string[]> {
	// The dev server compiles the whole app for the first page that needs it.
	test.setTimeout(90_000);
	let name = 'Old';
	const asked: string[] = [];
	await page.route(/^https?:\/\/[^/]+\/api\//, (route) => {
		const path = decodeURIComponent(new URL(route.request().url()).pathname);
		if (path.endsWith('/api/app/vaults')) {
			return route.fulfill({ json: [{ name: 'made-up', path: '/x', is_default: true }] });
		}
		if (path.endsWith('/notes-rename/Old.md')) {
			name = route.request().postDataJSON().name;
			asked.push(name);
			return route.fulfill({
				json: { from: 'Old.md', to: `${name}.md`, ...links }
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
	return asked;
}

test('a rename says how many notes still link to the old name', async ({ page }) => {
	const long = `${'longname'.repeat(15)}.md`;
	await openNote(page, { references_rewritten: 3, notes_not_updated: [long, 'Closed.md'] });
	const input = page.getByRole('textbox', { name: 'Note name' });
	await input.fill('New');
	await input.press('Enter');
	const notice = page.getByText(`2 notes may have links that lead elsewhere now: ${long}, Closed.md`);
	await expect(notice).toBeVisible();
	await expect(page.locator('.title-header')).toHaveText('New');
	expect(await notice.evaluate((text) => text.scrollWidth - text.clientWidth)).toBe(0);
	// Other notices are gone after 4 seconds.
	await page.waitForTimeout(6000);
	await expect(notice).toBeVisible();
});

test('a name that no link can have is asked for twice', async ({ page }) => {
	const error = 'no link can lead to a name with `#`, `^`, `[` or `]`';
	const links = { references_rewritten: 0, notes_not_updated: [], links_error: error };
	const asked = await openNote(page, links);
	const input = page.getByRole('textbox', { name: 'Note name' });
	await input.fill('New #1');
	await input.press('Enter');
	await expect(page.getByText('Press Enter again to rename it')).toBeVisible();
	expect(asked).toEqual([]);
	// Another name of this kind has its own warning.
	await input.fill('New #2');
	await input.press('Enter');
	await expect(page.getByText('Press Enter again to rename it')).toBeVisible();
	expect(asked).toEqual([]);
	await input.press('Enter');
	await expect(page.locator('.title-header')).toHaveText('New #2');
	expect(asked).toEqual(['New #2']);
});

test('a note is not renamed while another window has a text of it that is not saved', async ({ page }) => {
	const asked = await openNote(page, { references_rewritten: 0 });
	const input = page.getByRole('textbox', { name: 'Note name' });
	await input.fill('New');
	// As another window writes it. Nothing tells this page.
	await page.evaluate(() => {
		const kept = { id: 'k', page: 'p', at: Date.now(), vault: 'made-up', path: 'Old.md', text: 'typed', hash: 'h' };
		localStorage.setItem('notesmith:kept:k', JSON.stringify(kept));
	});
	await input.press('Enter');
	await expect(page.getByText('A note has changes that are not saved yet')).toBeVisible();
	expect(asked).toEqual([]);
	expect(await page.evaluate(() => localStorage.getItem('notesmith:kept:k'))).toContain('typed');
	await page.evaluate(() => localStorage.removeItem('notesmith:kept:k'));
	await input.press('Enter');
	await expect(page.locator('.title-header')).toHaveText('New');
	expect(asked).toEqual(['New']);
});
