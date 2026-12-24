import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

beforeEach(() => {
	vi.stubGlobal('$state', <T>(value: T) => value);
});

afterEach(() => {
	vi.unstubAllGlobals();
	vi.resetModules();
});

async function setUp() {
	const module = await import('./link-captures.svelte.ts');
	const target = new EventTarget() as EventTarget & { notesmithCaptures?: unknown[] };
	/** What the desktop shell runs in the page for one link. */
	const open = (text: string, vault = 'work') => {
		(target.notesmithCaptures = target.notesmithCaptures || []).push({ vault, text });
		target.dispatchEvent(new Event('notesmith://capture'));
	};
	return { ...module, target, open };
}

describe('linkCaptures', () => {
	it('takes links from before and after the page listens, in their order', async () => {
		const { linkCaptures, target, open } = await setUp();
		open('one');
		open('two', 'home');
		const stop = linkCaptures.listen(target);
		open('three');
		expect(linkCaptures.waiting.map(({ vault, text }) => [vault, text])).toEqual([
			['work', 'one'],
			['home', 'two'],
			['work', 'three']
		]);
		expect(target.notesmithCaptures).toEqual([]);

		stop();
		open('four');
		expect(linkCaptures.waiting).toHaveLength(3);
	});

	it('keeps an edited text when another link arrives', async () => {
		const { linkCaptures, target, open } = await setUp();
		linkCaptures.listen(target);
		open('one');
		linkCaptures.waiting[0].text = 'one, and mine';
		open('two');
		expect(linkCaptures.waiting.map(({ text }) => text)).toEqual(['one, and mine', 'two']);

		linkCaptures.remove(linkCaptures.waiting[0].id);
		expect(linkCaptures.waiting.map(({ text }) => text)).toEqual(['two']);
	});

	it('drops links when too many wait', async () => {
		const { linkCaptures, target, open, MAX_WAITING } = await setUp();
		linkCaptures.listen(target);
		for (let i = 0; i < MAX_WAITING + 3; i++) open(`${i}`);
		expect(linkCaptures.waiting).toHaveLength(MAX_WAITING);
		expect(linkCaptures.dropped).toBe(3);
		linkCaptures.clear();
		expect(linkCaptures.waiting).toHaveLength(0);
		expect(linkCaptures.dropped).toBe(0);
	});

	it('ignores what is not a capture', async () => {
		const { linkCaptures, target } = await setUp();
		target.notesmithCaptures = [null, 'x', { vault: 'work' }, { text: 'x' }, { vault: 1, text: 2 }];
		linkCaptures.listen(target);
		expect(linkCaptures.waiting).toEqual([]);
	});
});

describe('textFromLink', () => {
	it('leaves ordinary text alone', async () => {
		const { textFromLink } = await setUp();
		for (const text of [
			'Buy milk',
			'# A\n\n---\n\nb\tc',
			'👩‍👩‍👧 ❤️ नमस्ते',
			'----',
			'--- a',
			'--'
		]) {
			expect(textFromLink(text)).toEqual({ text, changes: [] });
		}
	});

	it('turns frontmatter into text, however it is written', async () => {
		const { textFromLink, startsWithFrontmatter } = await setUp();
		for (const start of ['---\n', '\n\n---\n', '---\r\n', '---\r', '--- \t\n', '\ufeff---\n', '\u200b-\u2060--\n', '---\u2028']) {
			const raw = `${start}status: active\n---\nbody`;
			const { text, changes } = textFromLink(raw);
			expect(startsWithFrontmatter(text), JSON.stringify(start)).toBe(false);
			expect(text).toMatch(/^\\---[ \t]*\nstatus: active\n---\nbody$/);
			expect(changes.at(-1)).toContain('frontmatter');
		}
	});

	it('removes characters that the user could not see', async () => {
		const { textFromLink } = await setUp();
		const hidden = '\u0000\u0007\u001b\u0085\u00ad\u200b\u202e\u2066\ufeff\u{e0041}\u{e0101}';
		expect(textFromLink(`a${hidden}b`)).toEqual({
			text: 'ab',
			changes: ['Invisible characters were removed.']
		});
		expect(textFromLink('a\r\nb\rc\u2029d').text).toBe('a\nb\nc\nd');
	});
});
