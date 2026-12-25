import { afterEach, describe, expect, it, vi } from 'vitest';
import { NotSavedError, registerOpenEditor } from './open-editor';
import {
	computeStem,
	hasFrontmatterTitle,
	oldLinksNotice,
	renameNoteWhenSaved,
	validateName
} from './title-rename';

describe('computeStem', () => {
	it('returns the basename without extension', () => {
		expect(computeStem('Inbox/Foo.md')).toBe('Foo');
	});

	it('handles paths with no folder', () => {
		expect(computeStem('Foo.md')).toBe('Foo');
	});

	it('returns null for empty string', () => {
		expect(computeStem('')).toBeNull();
	});

	it('handles names without .md suffix', () => {
		expect(computeStem('Foo')).toBe('Foo');
	});

	it('strips .MD case-insensitively', () => {
		expect(computeStem('Foo.MD')).toBe('Foo');
	});

	it('returns null when the file is just an extension', () => {
		expect(computeStem('.md')).toBeNull();
	});
});

describe('validateName', () => {
	it('accepts a normal name', () => {
		expect(validateName('My Note')).toBeNull();
	});

	it('rejects empty name', () => {
		expect(validateName('')).toMatch(/empty/i);
	});

	it('rejects path separators', () => {
		expect(validateName('a/b')).toMatch(/invalid/i);
		expect(validateName('a\\b')).toMatch(/invalid/i);
	});

	it('rejects reserved chars', () => {
		for (const bad of ['a:b', 'a*b', 'a?b', 'a"b', 'a<b', 'a>b', 'a|b']) {
			expect(validateName(bad)).not.toBeNull();
		}
	});

	it('rejects . and ..', () => {
		expect(validateName('.')).not.toBeNull();
		expect(validateName('..')).not.toBeNull();
	});
});

describe('hasFrontmatterTitle', () => {
	it('returns false for null/undefined', () => {
		expect(hasFrontmatterTitle(null)).toBe(false);
		expect(hasFrontmatterTitle(undefined)).toBe(false);
	});

	it('returns false when title is missing', () => {
		expect(hasFrontmatterTitle({})).toBe(false);
	});

	it('returns false for empty/whitespace title', () => {
		expect(hasFrontmatterTitle({ title: '' })).toBe(false);
		expect(hasFrontmatterTitle({ title: '   ' })).toBe(false);
	});

	it('returns true for a non-empty string title', () => {
		expect(hasFrontmatterTitle({ title: 'My Title' })).toBe(true);
	});

	it('returns false for non-string title values', () => {
		expect(hasFrontmatterTitle({ title: 42 })).toBe(false);
		expect(hasFrontmatterTitle({ title: ['a'] })).toBe(false);
	});
});

describe('renameNoteWhenSaved', () => {
	let unregister = () => {};
	afterEach(() => unregister());

	function setup(save: () => Promise<void>, queued: string[] = []) {
		unregister = registerOpenEditor({ path: () => 'a/n.md', save, setReadOnly: () => {} });
		const rename = vi.fn(async (_vault: string, from: string, name: string) => ({
			from,
			to: `a/${name}.md`,
			references_rewritten: 0
		}));
		const hasQueued = async (_vault: string, isAsked: (path: string) => boolean) =>
			queued.some(isAsked);
		return { rename, run: () => renameNoteWhenSaved('v', 'a/n.md', 'new', { rename, hasQueued }) };
	}

	it('saves the open note before it gets its new name', async () => {
		const { rename, run } = setup(async () => expect(rename).not.toHaveBeenCalled(), ['a/other.md']);
		await expect(run()).resolves.toMatchObject({ from: 'a/n.md', to: 'a/new.md' });
		expect(rename).toHaveBeenCalledWith('v', 'a/n.md', 'new');
	});

	it('keeps the name when the text could not be saved', async () => {
		const { rename, run } = setup(async () => {
			throw new Error('conflict');
		});
		await expect(run()).rejects.toBeInstanceOf(NotSavedError);
		expect(rename).not.toHaveBeenCalled();
	});

	it('keeps the name while a save of the note waits for the daemon', async () => {
		const { rename, run } = setup(async () => {}, ['a/n.md']);
		await expect(run()).rejects.toBeInstanceOf(NotSavedError);
		expect(rename).not.toHaveBeenCalled();
	});
});

describe('oldLinksNotice', () => {
	it('says how many notes still have old links, and names some', () => {
		expect(oldLinksNotice(['a.md'])).toBe('1 note still links to the old name: a.md');
		expect(oldLinksNotice(['a.md', 'b.md', 'c.md', 'd.md', 'e.md'])).toBe(
			'5 notes still link to the old name: a.md, b.md, c.md and 2 more'
		);
	});

	it('says nothing if there are none, or if the daemon is too old to say', () => {
		expect(oldLinksNotice([])).toBeNull();
		expect(oldLinksNotice(undefined)).toBeNull();
	});
});
