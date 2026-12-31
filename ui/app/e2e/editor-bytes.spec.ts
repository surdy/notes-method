import { expect as expectSoon, test, type Page } from '@playwright/test';
import { fakeEvents } from './events';

/** Whatever is done in the editor, the file of the note is different only where it was done, and in its two dates. */

const expect = expectSoon.configure({ timeout: 20_000 });
test.describe.configure({ timeout: 90_000 });

const NOW = '2026-01-01 10:00';

/** A daemon with one note, whose file has the bytes that it is sent, and the time in `updated`. */
class Daemon {
	file: string;
	version = 0;
	/** The texts as they were sent. */
	sent: string[] = [];
	answer = 200;
	ticked: string[] = [];

	constructor(file: string) {
		this.file = file;
	}

	get hash() {
		return `v${this.version}`;
	}

	change(file: string) {
		this.file = file;
		this.version += 1;
	}

	/** As the real one, for notes that have both dates in lines of their own. */
	save(text: string) {
		this.change(text.replace(/^(\uFEFF?---\r?\n(?:.*\r?\n)*?updated: )[^\r\n]*/, `$1${NOW}`));
	}

	async serve(page: Page) {
		await page.context().route(/^https?:\/\/[^/]+\/api\//, async (route) => {
			const request = route.request();
			const url = decodeURIComponent(new URL(request.url()).pathname);
			if (url.endsWith('/api/app/vaults')) return route.fulfill({ json: [{ name: 'v', path: '/v', is_default: true }] });
			if (url.endsWith('/v/v/notes')) return route.fulfill({ json: [{ path: 'N.md', title: 'N', tags: [], frontmatter: null }] });
			if (url.endsWith('/tasks/toggle')) {
				this.ticked.push(request.postDataJSON().task_hash);
				this.save(this.file.replace('- [ ] task', '- [x] task'));
				return route.fulfill({ json: { path: 'N.md', hash: this.hash } });
			}
			if (!url.endsWith('/v/v/notes/N.md')) return route.fulfill({ json: [] });
			if (request.method() === 'PUT') {
				const { content, expected_hash } = request.postDataJSON();
				this.sent.push(content);
				if (this.answer !== 200) return route.fulfill({ status: this.answer, json: { error: 'made up' } });
				if (expected_hash && expected_hash !== this.hash) return route.fulfill({ status: 409, json: { error: 'made up' } });
				this.save(content);
				return route.fulfill({ json: { path: 'N.md', hash: this.hash } });
			}
			const before_body = /^\uFEFF?---\r?\n(?:.*\r?\n)*?---(?:\r?\n|$)/.exec(this.file)?.[0] ?? '';
			const body = this.file.slice(before_body.length);
			const line = body.split('\n').findIndex((it) => it.startsWith('- [ ] task')) + 1;
			const position = { line, column: 0, offset: 0, length: 0 };
			const task = { status_char: ' ', status_group: 'open', content: 'task', position, content_hash: 'the task' };
			return route.fulfill({
				json: { path: 'N.md', before_body, body, raw_frontmatter: null, frontmatter: null, tasks: line > 0 ? [task] : [], hash: this.hash }
			});
		});
	}
}

const editor = (page: Page) => page.locator('.cm-content');

async function open(page: Page, file: string, viewMode = 'source') {
	const daemon = new Daemon(file);
	await fakeEvents(page);
	await daemon.serve(page);
	await page.addInitScript((mode) => {
		if (localStorage.getItem('notesmith:tabs:v')) return;
		localStorage.setItem('notesmith:tabs:v', JSON.stringify({ tabs: [{ path: 'N.md', title: 'N', viewMode: mode }], activeIndex: 0 }));
	}, viewMode);
	await page.goto('/app/?vault=v');
	await expect(editor(page)).toContainText('here', { timeout: 30_000 });
	return daemon;
}

/** Puts the cursor behind the word `here`, as keys do it. */
async function goBehindHere(page: Page, file: string) {
	const lines = file.slice(0, file.indexOf('here')).split(/\r\n?|\n/);
	await editor(page).focus();
	await page.keyboard.press('ControlOrMeta+Home');
	for (let line = 1; line < lines.length; line += 1) await page.keyboard.press('ArrowDown');
	await page.keyboard.press('Home');
	const letters = [...lines.at(-1)!.replace(/^\uFEFF/, ''), ...'here'].length;
	for (let letter = 0; letter < letters; letter += 1) await page.keyboard.press('ArrowRight');
}

const dates = 'created: 2020-01-01\r\nupdated: 2020-01-01';
const NOTES: Record<string, string> = {
	'CR LF': `---\r\na: 1  # c\r\n${dates}\r\n\r\n\r\n---\r\n# A  \r\n\r\nsay here  \r\n\r\n\r\n`,
	'mixed line endings and no end': 'one\r\ntwo\nsay here\r\nfour\rfive\n\nlast',
	'a byte order mark': '\uFEFFsay here\r\nb\r\n',
	'a byte order mark and properties': `\uFEFF---\r\n${dates}\r\n---\r\nsay here`,
	// WebKit shows U+2028 and U+2029 as new lines, so they are below the cursor.
	'signs that nobody sees': 'a\0b\v\f\x7f\x85\uFEFFc\nx\0\u00adsay here\0\0\u00a0\u200d\uffff\u202e\u0007\n\0\u2028\u2029d\n'
};
const saved = (file: string) => file.replace('updated: 2020-01-01', `updated: ${NOW}`);

for (const [name, file] of Object.entries(NOTES)) {
	for (const mode of ['source', 'live-preview', 'split']) {
		test(`a note with ${name} keeps them when it is changed in ${mode}`, async ({ page }) => {
			const daemon = await open(page, file, mode);
			await goBehindHere(page, file);
			await page.keyboard.type(' new');
			await expect.poll(() => daemon.file).toBe(saved(file.replace('here', 'here new')));

			const end = /here[^\r\n]*(\r\n|\n)/.exec(file)?.[1] ?? (file.includes('\r\n') ? '\r\n' : '\n');
			await page.keyboard.press('Enter');
			await page.keyboard.type('line');
			await page.keyboard.press('ControlOrMeta+s');
			// Enter takes the spaces behind the cursor away.
			await expect.poll(() => daemon.file).toBe(saved(file.replace(/here */, `here new${end}line`)));

			// Undo leads over the saves to the note as it was.
			for (let step = 0; step < 8; step += 1) await page.keyboard.press('ControlOrMeta+z');
			await expect.poll(() => daemon.file).toBe(saved(file));
		});
	}
}

test('text that is pasted or dropped gets the line endings of the note', async ({ page }) => {
	const file = NOTES['CR LF'];
	const daemon = await open(page, file);
	await goBehindHere(page, file);
	const give = (type: 'paste' | 'drop') =>
		editor(page).evaluate((element, type) => {
			const data = new DataTransfer();
			data.setData('text/plain', `${type} 1\n${type} 2\r\n${type} 3`);
			const line = [...element.querySelectorAll('.cm-line')].find((it) => it.textContent!.startsWith('say'))!;
			const { left: clientX, top, height } = line.getBoundingClientRect();
			const init = { bubbles: true, cancelable: true };
			const event =
				type === 'paste'
					? new ClipboardEvent('paste', { ...init, clipboardData: data })
					: new DragEvent('drop', { ...init, dataTransfer: data, clientX: clientX + 1, clientY: top + height / 2 });
			line.dispatchEvent(event);
		}, type);
	await give('paste');
	const pasted = file.replace('here', 'herepaste 1\r\npaste 2\r\npaste 3');
	await expect.poll(() => daemon.file).toBe(saved(pasted));
	await give('drop');
	await expect.poll(() => daemon.file).toBe(saved(pasted.replace('say', 'drop 1\r\ndrop 2\r\ndrop 3say')));
});

test('a text that could not be saved has its bytes after a reload', async ({ page }) => {
	const file = NOTES['mixed line endings and no end'];
	const daemon = await open(page, file);
	daemon.answer = 503;
	await goBehindHere(page, file);
	await page.keyboard.type(' new');
	await expect.poll(() => daemon.sent.length).toBeGreaterThan(0);
	daemon.answer = 200;
	await page.reload();
	await expect(editor(page)).toContainText('here new');
	await expect.poll(() => daemon.file).toBe(file.replace('here', 'here new'));
});

/** Types and pastes without an answer from the daemon, and loads the page again. */
async function reloadUnsaved(page: Page, daemon: Daemon, change: () => Promise<void>, shown: string) {
	daemon.answer = 503;
	await change();
	await expect(editor(page)).toContainText(shown);
	const count = daemon.sent.length;
	await page.keyboard.press('ControlOrMeta+s');
	await expect.poll(() => daemon.sent.length).toBeGreaterThan(count);
	daemon.answer = 200;
	await page.reload();
	await expect(editor(page)).toContainText(shown);
}

const paste = (page: Page, text: string) =>
	editor(page).evaluate((element, text) => {
		const clipboardData = new DataTransfer();
		clipboardData.setData('text/plain', text);
		element.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData }));
	}, text);

test('a byte order mark that was pasted is still there after a reload', async ({ page }) => {
	const daemon = await open(page, 'here\n');
	const change = async () => {
		await editor(page).focus();
		await page.keyboard.press('ControlOrMeta+Home');
		await paste(page, '\uFEFF');
		await page.keyboard.press('End');
		await page.keyboard.type(' new');
	};
	await reloadUnsaved(page, daemon, change, 'here new');
	await expect.poll(() => daemon.file).toBe('\uFEFFhere new\n');
});

test('the lines that are left keep their endings over a reload, also if all have the same now', async ({ page }) => {
	const daemon = await open(page, 'a\r\nb\nhere');
	const change = async () => {
		await editor(page).focus();
		await page.keyboard.press('ControlOrMeta+Home');
		for (const key of ['Delete', 'Delete', 'End']) await page.keyboard.press(key);
		await page.keyboard.type(' new');
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type(' changed');
	};
	await reloadUnsaved(page, daemon, change, 'here changed');
	await expect.poll(() => daemon.file).toBe('b new\nhere changed');
});

test('pasted lines do not get the lone CR of those that they replace', async ({ page }) => {
	const daemon = await open(page, 'here\rb\rc');
	await editor(page).focus();
	await page.keyboard.press('ControlOrMeta+a');
	await paste(page, 'x\ny\nz');
	await expect.poll(() => daemon.file).toBe('x\ny\nz');
});

test('a line of a text that only looks like the date is a change by others', async ({ page }) => {
	const of = (inner: string, own: string, word: string) => `---\na: |\n  updated: ${inner}\ncreated: x\nupdated: ${own}\n---\n${word}`;
	const daemon = await open(page, of('x', 'old', 'here'));
	await goBehindHere(page, daemon.file);
	daemon.answer = 503;
	await page.keyboard.type(' new');
	await expect.poll(() => daemon.sent.at(-1)).toBe(of('x', 'old', 'here new'));
	// The text arrived all the same, and then others changed the line.
	const theirs = of('2026-01-01 10:00', NOW, 'here new');
	daemon.change(theirs);
	daemon.answer = 200;
	await page.keyboard.press('ControlOrMeta+s');
	await expect(page.getByRole('button', { name: 'Keep mine' })).toBeVisible();
	expect(daemon.file).toBe(theirs);
});

test('a note that was changed by others is shown and saved with the new bytes', async ({ page }) => {
	const daemon = await open(page, 'say here\n\n');
	const tell = () =>
		page.evaluate((hash) => {
			const event = JSON.stringify({ type: 'note.updated', vault: 'v', path: 'N.md', hash });
			(window as unknown as { tell: (data: string) => void }).tell(event);
		}, daemon.hash);
	const theirs = '\uFEFFtheirs here\r\n\r\n\r\n';
	daemon.change(theirs);
	await tell();
	await expect(editor(page)).toContainText('theirs here');
	await goBehindHere(page, theirs);
	await page.keyboard.type(' new');
	const mine = theirs.replace('here', 'here new');
	await expect.poll(() => daemon.file).toBe(mine);

	// Only the ends of the lines are other ones now, and that is a change by others too.
	daemon.answer = 503;
	await page.keyboard.type('er');
	daemon.change(mine.replaceAll('\r\n', '\n'));
	daemon.answer = 200;
	await page.getByRole('button', { name: 'Keep mine' }).click();
	await expect.poll(() => daemon.file).toBe(mine.replace('new', 'newer'));
});

test('a task that is ticked in the editor changes nothing else', async ({ page }) => {
	const file = `---\r\n${dates}\r\n\r\n---\r\nsay here  \r\n- [ ] task  \r\n\r\n`;
	const daemon = await open(page, file, 'live-preview');
	await goBehindHere(page, file);
	await page.keyboard.type(' new');
	await page.locator('.cm-ofm-task-toggle').click();
	const wanted = saved(file.replace('here', 'here new').replace('[ ]', '[x]'));
	await expect.poll(() => daemon.file).toBe(wanted);
	expect(daemon.ticked).toEqual(['the task']);
	await expect(page.locator('.cm-ofm-task-toggle')).toBeChecked();
	await goBehindHere(page, file);
	await page.keyboard.type('er');
	await expect.poll(() => daemon.file).toBe(wanted.replace('here', 'hereer'));
});

test('a cell that is changed in a table leaves the rest of the table alone', async ({ page }) => {
	const table = '|one|  two |\r\n|:-|-|\r\n|a\\\\|b|\r\n| c|d|';
	const file = `say here\r\n\r\n${table}\r\n\r\n`;
	const daemon = await open(page, file, 'live-preview');
	const cell = page.locator('.cm-lp-table td').getByText('d', { exact: true });
	await cell.click();
	await page.keyboard.press('End');
	await page.keyboard.type('!');
	await page.keyboard.press('Enter');
	await expect.poll(() => daemon.file).toBe(file.replace('|d|', '|d!|'));
});
