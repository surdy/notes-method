import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, describe, it, expect, vi } from 'vitest';
import type { NoteSummary } from '$lib/api';
import { anchorOf, haveSameNames, noteFor, resolveWikilink, stripAnchor, splitWikilinkTarget } from './wikilink-resolver.ts';

function note(path: string, title = ''): NoteSummary {
	return { path, title, tags: [] };
}

describe('stripAnchor', () => {
	it('drops a trailing heading anchor and trims', () => {
		expect(stripAnchor('Roadmap#Q1 Goals')).toBe('Roadmap');
		expect(stripAnchor('  Roadmap  ')).toBe('Roadmap');
		expect(stripAnchor('#only-anchor')).toBe('');
	});
});

describe('anchorOf', () => {
	it('has all after the first #', () => {
		expect(anchorOf('Roadmap#Q1 Goals#Costs')).toBe('Q1 Goals#Costs');
		expect(anchorOf('# ^id ')).toBe('^id');
		expect(anchorOf('Roadmap')).toBeNull();
		expect(anchorOf('Roadmap#')).toBeNull();
	});
});

describe('splitWikilinkTarget', () => {
	it('splits folder from title', () => {
		expect(splitWikilinkTarget('Projects/Roadmap')).toEqual({ folder: 'Projects', title: 'Roadmap' });
	});
	it('returns just a title when there is no folder', () => {
		expect(splitWikilinkTarget('Roadmap')).toEqual({ title: 'Roadmap' });
	});
	it('strips a .md extension', () => {
		expect(splitWikilinkTarget('Projects/Roadmap.md')).toEqual({
			folder: 'Projects',
			title: 'Roadmap'
		});
	});
});

describe('resolveWikilink — confident matches', () => {
	const notes = [
		note('Inbox/Roadmap.md', 'Roadmap'),
		note('Projects/Planning.md', 'Planning'),
		note('Areas/Health.md', 'Health')
	];

	it('matches an exact path', () => {
		expect(resolveWikilink('Inbox/Roadmap.md', notes).path).toBe('Inbox/Roadmap.md');
	});
	it('matches path + .md', () => {
		expect(resolveWikilink('Inbox/Roadmap', notes).path).toBe('Inbox/Roadmap.md');
	});
	it('matches strip-.md equality', () => {
		const n = [note('Roadmap.md', '')];
		expect(resolveWikilink('Roadmap', n).path).toBe('Roadmap.md');
	});
	it('matches an exact title', () => {
		expect(resolveWikilink('Planning', notes).path).toBe('Projects/Planning.md');
	});
	it('matches a basename', () => {
		expect(resolveWikilink('Health', [note('Areas/Health.md', '')]).path).toBe('Areas/Health.md');
	});
	it('ignores an #anchor when matching', () => {
		expect(resolveWikilink('Planning#Section', notes).path).toBe('Projects/Planning.md');
	});
	it('treats a unique case-insensitive basename as confident', () => {
		expect(resolveWikilink('roadmap', notes).path).toBe('Inbox/Roadmap.md');
	});
});

describe('resolveWikilink — the cases that the index has too', () => {
	type Group = { about: string; notes: [string, string?][]; files?: string[]; links: [string, string, string | null][] };
	const groups: Group[] = JSON.parse(
		readFileSync(resolve(process.cwd(), '../../test-fixtures/link-resolution/cases.json'), 'utf8')
	);

	it('has them', () => expect(groups.length).toBe(7));
	for (const { about, notes, files, links } of groups) {
		it(about, () => {
			// The daemon gives the name of the file as the title of a note that has none.
			const all = notes.map(([path, title]) => note(path, title ?? path.replace(/^.*\//, '').replace(/\.md$/, '')));
			// The daemon gives each to the notes that are like it.
			all[0].other_files = files;
			const found = links.map(([from, link]) => [from, link, resolveWikilink(link, all, from).path]);
			expect(found).toEqual(links);
			const reversed = [...all].reverse();
			expect(links.map(([from, link]) => [from, link, resolveWikilink(link, reversed, from).path])).toEqual(links);
		});
	}

	it('goes by the notes that are there now', () => {
		expect(resolveWikilink('b', [note('b.md')]).path).toBe('b.md');
		expect(resolveWikilink('b', [note('a/b.md')]).path).toBe('a/b.md');
	});
});

describe('noteFor', () => {
	afterEach(() => void vi.restoreAllMocks());

	it('does not look at all files again for each link', () => {
		const count = 2000;
		const all = Array.from({ length: count }, (_, at) => ({
			...note(`n${at}/chart.png.md`, 'chart.png'),
			other_files: [`f${at}/chart.png`]
		}));
		const links = ['chart.png', '5/chart.png', 'none/chart.png', 'chart.png.md', 'nothing', 'f7/chart.png', '../n9/chart.png.md'];
		const ask = () => links.map((link) => noteFor(link, all, 'a/b.md'));
		// Makes the names, for which each note is looked at.
		noteFor('x', all);
		const looks = (['endsWith', 'startsWith', 'includes'] as const).map((name) => vi.spyOn(String.prototype, name));
		const looked = () => looks.reduce((sum, { mock }) => sum + mock.calls.length, 0);
		const first = ask();
		expect(looked()).toBeLessThan(links.length * 6 * count);
		const before = looked();
		for (let i = 0; i < 1000; i += 1) ask();
		// Each link is looked at for what stands at its start, but no file.
		expect(looked() - before).toBeLessThan(1000 * links.length * 3);
		vi.restoreAllMocks();
		expect(ask()).toEqual(first);
		expect(first).toEqual([null, null, null, 'n0/chart.png.md', null, null, 'n9/chart.png.md']);
	});

	it('tells notes in other folders apart, also after many links', () => {
		const all = [note('a/x.md'), note('b/x.md')];
		const both = () => [noteFor('x', all, 'a/n.md'), noteFor('x', all, 'b/n.md')];
		expect(both()).toEqual(['a/x.md', 'b/x.md']);
		for (let i = 0; i < 20_001; i += 1) noteFor(`link ${i}`, all);
		expect(both()).toEqual(['a/x.md', 'b/x.md']);
	});
});

describe('haveSameNames', () => {
	const like = { ...note('Fallback.md', 'chart.png'), other_files: ['in/Chart.png'] };
	const before = [note('n.md'), like, note('a/b.md')];
	const isSame = (after: NoteSummary[], ...links: string[]) => haveSameNames(links.length ? links : ['../in/chart.png#x'], before, after);

	it('sees what comes and goes, by name and by title', () => {
		expect(isSame([...before].reverse().map((it) => ({ ...it })))).toBe(true);
		expect(isSame([note('n.md')])).toBe(false);
		expect(isSame([{ ...like, other_files: undefined }])).toBe(false);
		expect(isSame([{ ...like, title: 'other' }])).toBe(false);
		expect(isSame([...before, note('chart.png.md')])).toBe(false);
		expect(isSame([...before, note('c/B.md'), note('chart.md')])).toBe(true);
		expect(isSame([...before, note('c/B.md')], 'chart.png', 'b')).toBe(false);
		expect(isSame([note('n.md'), like, note('c/b.md')], 'b')).toBe(false);
	});
});

describe('resolveWikilink — missing', () => {
	const notes = [note('Inbox/Roadmap.md', 'Roadmap'), note('Projects/Planning.md', 'Planning')];

	it('returns no path and no candidates for a truly dead link', () => {
		const res = resolveWikilink('Nonexistent Note', notes);
		expect(res.path).toBeNull();
		expect(res.candidates).toEqual([]);
		expect(res.name).toBe('Nonexistent Note');
	});

	it('offers fuzzy substring candidates instead of silently navigating', () => {
		const res = resolveWikilink('Plan', notes);
		expect(res.path).toBeNull();
		expect(res.candidates.map((c) => c.path)).toContain('Projects/Planning.md');
	});

	it('caps fuzzy candidates at 8', () => {
		const many = Array.from({ length: 20 }, (_, i) => note(`Notes/Item ${i}.md`, `Item ${i}`));
		const res = resolveWikilink('Item', many);
		expect(res.path).toBeNull();
		expect(res.candidates.length).toBe(8);
	});

	it('returns an empty resolution for an empty target', () => {
		expect(resolveWikilink('', notes)).toEqual({ path: null, candidates: [], name: '' });
	});
});
