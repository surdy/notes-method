import { describe, expect, it } from 'vitest';

import { isSavedAs, lineBefore, linesAsHere, noteSource } from './note-source.ts';

const DATES = 'created: 2026-01-01 10:00\nupdated: 2026-01-01 10:00';

describe('isSavedAs', () => {
	it.each([
		['plain', undefined, 'plain\n'],
		['', undefined, '\n'],
		['---\na: 1\n---\nbody\n', `a: 1\n${DATES}`, 'body\n'],
		['---\na: 1\n---\n\nbody', `a: 1\n${DATES}`, '\nbody\n'],
		['---\n---\nbody', DATES, 'body\n'],
		['---\na: 1\n---', `a: 1\n${DATES}`, ''],
		['---\ncreated: 2020-01-01\n---\nb', 'created: 2020-01-01\nupdated: 2026-01-01', 'b\n']
	])('knows %j again', (text, raw_frontmatter, body) => {
		expect(isSavedAs(text, { raw_frontmatter, body })).toBe(true);
	});

	it.each([
		['plain more', undefined, 'plain\n'],
		['---\na: 2\n---\nbody', `a: 1\n${DATES}`, 'body\n'],
		['---\na: 1\n---\nbody', DATES, 'body\n'],
		['---\ncreated: 2020-01-01\n---\nb', DATES, 'b\n'],
		[' body', undefined, 'body\n'],
		['updated: 1\nb', undefined, 'b\n']
	])('does not take %j for saved', (text, raw_frontmatter, body) => {
		expect(isSavedAs(text, { raw_frontmatter, body })).toBe(false);
	});
});

describe('the text of the file', () => {
	const NOW = '2026-01-01 10:00';
	const as = (file: string) => {
		const above = /^\uFEFF*---\r?\n(?:[^]*?\n)??---\r?(?:\n|$)/.exec(file)?.[0] ?? '';
		return { before_body: above, body: file.slice(above.length), raw_frontmatter: 'not: looked at' };
	};

	it('is that of the daemon byte for byte', () => {
		for (const file of ['', 'a\r\n', '---\r\na: 1 # c\r\n\r\n---\r\nb  \r\n\r\n', '\uFEFF---\n---\n', '---\n---']) {
			expect(noteSource(as(file))).toBe(file);
		}
	});

	it.each([
		['plain', 'plain'],
		['---\na: 1\n---\nbody  ', `---\na: 1\ncreated: ${NOW}\nupdated: ${NOW}\n---\nbody  `],
		['\uFEFF---\r\nupdated:  "x" # c\r\n---', `\uFEFF---\r\nupdated:  "${NOW}" # c\r\ncreated: ${NOW}\r\n---`],
		['---\nupdated:\ncreated: x\n\n---\nb', `---\nupdated: ${NOW}\ncreated: x\n\n---\nb`],
		['---\n---\nb', `---\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\nupdated: [a]\n---\nb', '---\nupdated: [a]\n---\nb']
	])('knows %j again with its dates', (text, file) => {
		expect(isSavedAs(text, as(file))).toBe(true);
	});

	// These are in the tests of the daemon too, in `save_keeps.rs`. `N` is the time.
	it.each([
		['---\nupdated: 2024-01-02 10:00\ncreated: 2024-01-01\n---\nb', '---\nupdated: N\ncreated: 2024-01-01\n---\nb'],
		['---\nupdated: 2024-01-02\ncreated:\n---\n', '---\nupdated: N\ncreated:\n---\n'],
		['---\nz: 1\na: 2\n---\nb', '---\nz: 1\na: 2\ncreated: N\nupdated: N\n---\nb'],
		['---\n# why\nupdated:   \'2024-01-02\'   # by hand\ncreated: x\n\n# end\n---\n', '---\n# why\nupdated:   \'N\'   # by hand\ncreated: x\n\n# end\n---\n'],
		['---\r\n"updated" : "x"\t\r\nk: \'a\'\r\n---\r\nb\r\n', '---\r\n"updated" : "N"\t\r\nk: \'a\'\r\ncreated: N\r\n---\r\nb\r\n'],
		['---\r\na: 1\n---\r\nb\r\nc\nd', '---\r\na: 1\ncreated: N\nupdated: N\n---\r\nb\r\nc\nd'],
		['---\na: 1\r\n---\nb', '---\na: 1\r\ncreated: N\r\nupdated: N\r\n---\nb'],
		['---\nupdated:\ncreated: x\n---\n', '---\nupdated: N\ncreated: x\n---\n'],
		['---\nupdated:  # soon\ncreated: x\n---\n', '---\nupdated: N  # soon\ncreated: x\n---\n'],
		['---\nupdated: ~\ncreated: [a]\n---\n', '---\nupdated: N\ncreated: [a]\n---\n'],
		['---\n---\n', '---\ncreated: N\nupdated: N\n---\n'],
		['---\n---', '---\ncreated: N\nupdated: N\n---'],
		['---\n\n# only this\n---\nb', '---\n\n# only this\ncreated: N\nupdated: N\n---\nb'],
		['---\n  a: 1\n  b: 2\n---\n', '---\n  a: 1\n  b: 2\n  created: N\n  updated: N\n---\n'],
		['\uFEFF---\na: 1\n---\nb', '\uFEFF---\na: 1\ncreated: N\nupdated: N\n---\nb'],
		['---\na: |\n  updated: x\n\n---\n', '---\na: |\n  updated: x\n\ncreated: N\nupdated: N\n---\n'],
		['---\nb: {updated: x}\ncreated: y\n---\nupdated: z\n---\n', '---\nb: {updated: x}\ncreated: y\nupdated: N\n---\nupdated: z\n---\n'],
		['---\nl:\n- a\n-  b\ncreated: "c"\n---\n', '---\nl:\n- a\n-  b\ncreated: "c"\nupdated: N\n---\n'],
		['---\na: &x 1\nb: *x\n---\n', '---\na: &x 1\nb: *x\ncreated: N\nupdated: N\n---\n']
	])('knows %j again as the daemon saves it', (text, saved) => {
		const file = saved.replaceAll('N', NOW);
		expect(isSavedAs(text, as(file))).toBe(true);
		expect(isSavedAs(file, as(file))).toBe(true);
		expect(isSavedAs(text, as(`${file} `))).toBe(false);
	});

	const [OLD, NEW] = ['2025-01-01 10:00', '2026-01-01 10:00'];

	// In each, others have changed the line with `N`, and it is not the property that the daemon sets.
	it.each([
		'a: |\n  updated: N\ncreated: x\nupdated: O',
		'a: |\n  updated: N\nupdated: O\ncreated: x',
		'a:\n  - b: >-\n      updated: N\n    c: 1\ncreated: x\nupdated: O',
		'a: "\nupdated: N\n"\ncreated: x\nupdated: O',
		"a: 'b\nupdated: N\n'\ncreated: x\nupdated: O",
		"a:\n  - c\n  - 'b\nupdated: N\n  '\ncreated: x\n'updated': O",
		'a: {\nupdated: N\n}\ncreated: x\n"updated": O',
		'a: [b,\nupdated: N\n]\ncreated: x\n"updated": O',
		'a: b\n  updated: N\ncreated: x\nupdated: O',
		'a:\n  updated: N\ncreated: x\nupdated: O',
		'a:\n- updated: N\ncreated: x\nupdated: O',
		'b: {updated: N}\ncreated: x\nupdated: O',
		'# updated: N\ncreated: x\nupdated: O',
		'created: x\nupdated: O # updated: N',
		'created: x\nupdated: O # N',
		'created: N\nupdated: O',
		'created: x\nupdated: N\nupdated: O',
		'created: x\nupdated: N\n"updated": O',
		'created: x\nupdated: N\n"up\\u0064ated": O',
		'created: x\nupdated: N\n? updated\n: O',
		'{created: x,\nupdated: N\n}',
		'created: x\nupdated: [N]',
		'created: x\nupdated:\n  - N',
		'created: x\nupdated: |\n  N',
		'created: x\nupdated: !t N',
		'created: x\nupdated: &a N',
		'<<: {updated: O}\nupdated: N\nupdated : O\ncreated: x'
	])('sees a change by others in %j', (properties) => {
		for (const end of ['\n', '\r\n']) {
			const of = (time: string, own: string) =>
				`---\n${properties.replace('N', time).replace('O', own)}\n---\nhere`.replaceAll('\n', end);
			expect(isSavedAs(of(OLD, OLD), as(of(NEW, OLD)))).toBe(false);
			expect(isSavedAs(of('x', OLD), as(of(NEW, NEW)))).toBe(false);
		}
	});

	// Here the note has no date yet, so the daemon would have added one.
	it.each([
		'a: "\nupdated: N\n  b"\ncreated: x',
		"a: 'b\nupdated: N\n  c'\ncreated: x",
		'a: !t "b\nupdated: N\n  c"\ncreated: x',
		'a: [c,\nupdated: N\n  , b]\ncreated: x',
		'a: [[c]\n  , d,\nupdated: N\n  , b]\ncreated: x',
		'a: ["c]\nupdated: N\n  b"]\ncreated: x',
		'a: [c # ]\nupdated: N\n  , b]\ncreated: x',
		'a:\n  "b\\"c": "\nupdated: N\n  d"\ncreated: x',
		'a:\n  - "\nupdated: N\n  d"\ncreated: x',
		'a:\n  - b: |\n      t\n    c: "\nupdated: N\n  d"\ncreated: x',
		'a:\n  ? "\nupdated: N\n  b"\n  : c\ncreated: x',
		'# c\ra: "\nupdated: N\n  b"\ncreated: x',
		// The daemon leaves such notes as they are.
		'created: x\nupdated: x\nupdated: N',
		// Not all programs want the lines of such a text further in.
		'a: "\nupdated: N\nd: b"\ncreated: x',
		"a: 'b\nupdated: N\nd: c'\ncreated: x",
		'a: "b" "\nupdated: N\nd: c"\ncreated: x',
		'a: [c,\nupdated: N\nd: b]\ncreated: x',
		'a: [[c]\nupdated: N\nd: b]\ncreated: x',
		'a: ["c]\nupdated: N\nd: b"]\ncreated: x',
		'a:\n  - b: |\n      t\n    c: "\nupdated: N\nd: e"\ncreated: x',
		'a:\n  ? "\nupdated: N\nd: b"\n  : c\ncreated: x',
		'# c\ra: "\nupdated: N\nd: b"\ncreated: x',
	])('does not take a line for the date that may be a part of a text, as in %j', (properties) => {
		const of = (time: string) => `---\n${properties.replace('N', time)}\n---\nhere`;
		expect(isSavedAs(of(OLD), as(of(NEW)))).toBe(false);
	});

	it('does not take lines for those of the daemon that it would not have added', () => {
		const added = `created: ${NEW}\nupdated: ${NEW}\n`;
		expect(isSavedAs('---\na: |+\n  b\n---\nc', as(`---\na: |+\n  b\n${added}---\nc`))).toBe(false);
		expect(isSavedAs('---\na: |-\n  b\n---\nc', as(`---\na: |-\n  b\n${added}---\nc`))).toBe(true);
	});

	it('does not take it for a date that the daemon has set if the line has changed in another way', () => {
		for (const [text, file] of [
			['updated: [2024]', `updated: ${NEW}`],
			['updated: |\n  x', `updated: ${NEW}\n  x`],
			['updated:\n  x', `updated: ${NEW}\n  x`],
			["updated: 'x'", `updated: ${NEW}`],
			['updated: x', `updated: '${NEW}'`],
			['updated: x # a', `updated: ${NEW}`],
			['updated: x', `updated:  ${NEW}`],
			['"updated": x', `updated: ${NEW}`]
		]) {
			expect(isSavedAs(`---\ncreated: x\n${text}\n---\nb`, as(`---\ncreated: x\n${file}\n---\nb`)), text).toBe(false);
		}
	});

	it.each([
		"title: don't # it's\nupdated: O\ncreated: x",
		'a: "b: \\"c\\"" # d\nl: [x, "[y"] # z\nm: {a: [1], b: \'}\'}\nupdated: O # e\ncreated: x',
		'a: |\n  "not closed\n\n   [\nupdated: "O"\ncreated: x',
		'l:\n- "a"\n- b: |-\n    \'\n  c: http://x\n-\n  - d\n2024: a:b\nupdated: O\ncreated: x',
		'a: b\n  c\n\n  d\ncreated: x\nupdated: O'
	])('knows its own date in %j', (properties) => {
		const of = (time: string) => `---\n${properties.replace('O', time)}\n---\nhere`;
		expect(isSavedAs(of(OLD), as(of(NEW)))).toBe(true);
	});

	it.each([
		['plain', 'plain\n'],
		['a\nb', 'a\r\nb'],
		['a', '\uFEFFa'],
		['a  \nb', 'a\nb'],
		['---\na: 1\n---\nb', `---\na: 1\nupdated: ${NOW}\n---\nb\n`],
		['---\na: 1\n---\nb', `---\na:  1\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\na: 1\n---\nb', `---\na: 1\nb: ${NOW}\n---\nb`],
		['---\nupdated: x # one\n---\nb', `---\nupdated: ${NOW} # two\ncreated: ${NOW}\n---\nb`],
		['---\n"updated": x\n---\nb', `---\nupdated: ${NOW}\ncreated: ${NOW}\n---\nb`],
		['---\ncreated: x\n---\nb', `---\ncreated: x\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\nupdated: x\n---\nb', `---\nupdated: ${NOW}\ncreated: x\n---\nb`],
		['---\ncreated: x\nupdated: y\n---\nb', `---\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`]
	])('does not take %j for saved if the file is %j', (text, file) => {
		expect(isSavedAs(text, as(file))).toBe(false);
	});
});

it('has the lines of a file as the editor has them', () => {
	expect(linesAsHere('\uFEFFa\r\nb\rc\n\uFEFF')).toBe('a\nb\nc\n\uFEFF');
});

describe('lineBefore', () => {
	const file = `---\na: 1\n${DATES}\n---\none\n\n## Far\n`;

	it.each([
		['one\n\n## Far', 'one\n\n## Far\n', 3, 3],
		['one  \n\n## Far\n\n\n', 'one\n\n## Far\n', 3, 3],
		['---\na: 1\n---\none\n\n## Far', file, 8, 6],
		[file, file, 8, 8],
		['---\n---\nb', `---\n${DATES}\n---\nb\n`, 5, 3]
	])('finds the line of %j', (text, file, line, before) => {
		expect(lineBefore(text, file, line)).toBe(before);
	});

	it('finds none in another text, in the properties or behind the end', () => {
		expect(lineBefore('one\n## Far', 'one\n\n## Far\n', 3)).toBeNull();
		expect(lineBefore(file, file, 2)).toBeNull();
		expect(lineBefore(file, file, 9)).toBeNull();
	});
});

describe('signs that look like spaces or line endings', () => {
	const [OLD, NEW] = ['2025-01-01 10:00', '2026-01-01 10:00'];
	const as = (file: string) => {
		const above = /^---\n(?:[^]*?\n)??---\n/.exec(file)![0];
		return { before_body: above, body: file.slice(above.length) };
	};
	const note = (properties: string) => `---\n${properties}\n---\nhere`;
	const spaces = ['\u00A0', '\uFEFF', '\u2003', '\u3000'];
	const breaks = ['\u0085', '\u2028', '\u2029'];

	it.each([...spaces, ...breaks])('make another name of it: %j', (sign) => {
		for (const name of [`updated${sign}`, `${sign}updated`, `up${sign}dated`, `updated ${sign}`, `updated${sign} `]) {
			// Others have changed a property that is not the one of the daemon.
			for (const other of ['', '\nupdated: x', '\ncreated: x\nupdated: x']) {
				const text = note(`created: x\n${name}: ${OLD}`.replace(/^created: x\n/, other.includes('created') ? '' : '$&') + other);
				expect(isSavedAs(text, as(text.replace(OLD, NEW)))).toBe(false);
				const dated = text.replace('updated: x', `updated: ${NEW}`);
				expect(isSavedAs(text, as(dated.replace(OLD, NEW)))).toBe(false);
			}
		}
	});

	it.each(spaces)('do not hide what the daemon adds: %j', (sign) => {
		for (const own of [`updated${sign}: ${OLD}`, `up${sign}dated: ${OLD}`, `a: ${sign}b${sign}`, `a: b${sign}# c`, `a${sign}# b: c`, `a:${sign}b: c`]) {
			const text = note(own);
			const file = note(`${own}\ncreated: ${NEW}\nupdated: ${NEW}`);
			expect(isSavedAs(text, as(file)), JSON.stringify(own)).toBe(true);
		}
		for (const [value, saved] of [
			[`${sign}x`, NEW],
			[`x${sign}`, NEW],
			[`x${sign}# c`, NEW],
			[`x # ${sign}c${sign}`, `${NEW} # ${sign}c${sign}`],
			[`"${sign}x${sign}"`, `"${NEW}"`]
		]) {
			const [text, file] = [value, saved].map((it) => note(`created: ${sign}\nupdated: ${it}`));
			expect(isSavedAs(text, as(file)), JSON.stringify(value)).toBe(true);
			expect(isSavedAs(text, as(`${file}${sign}`))).toBe(false);
			expect(isSavedAs(text, as(file.replace(`created: ${sign}`, 'created: ')))).toBe(false);
		}
	});

	it.each([...spaces, ...breaks])('do not hide that a text goes on: %j', (sign) => {
		for (const start of [`- ${sign}k: "`, `- &a${sign}b "`, `- [a]${sign}`, `- !t${sign} [b,`, `- k${sign}: "`, `- "a"${sign}"`]) {
			const of = (time: string) => note(`a:\n  ${start}\nupdated: ${time}\n  "\ncreated: x`);
			expect(isSavedAs(of(OLD), as(of(NEW))), JSON.stringify(start)).toBe(false);
		}
	});

	it.each([...spaces, ...breaks])('count for an older daemon as well: %j', (sign) => {
		const body = (text: string) => ({ body: text, raw_frontmatter: undefined });
		expect(isSavedAs(`a${sign}`, body('a\n'))).toBe(false);
		expect(isSavedAs('a', body(`a${sign}\n`))).toBe(false);
		expect(isSavedAs(`a${sign}`, body(`a${sign}\n`))).toBe(true);
		const text = note(`a: b${sign}created: x`);
		const dates = `created: ${NEW}\nupdated: ${NEW}`;
		expect(isSavedAs(text, { body: 'here\n', raw_frontmatter: `a: b${sign}created: x\n${dates}` })).toBe(true);
	});
});

describe('a long text', () => {
	const NOW = '2026-01-01 10:00';
	const two = (number: number) => String(number).padStart(2, '0');
	const times = Array.from({ length: 40_000 }, (_, at) => `${2000 + Math.floor(at / 1440)}-01-01 ${two(Math.floor(at / 60) % 24)}:${two(at % 60)}`);
	const many = (part: string) => part.repeat(40_000);

	it.each([
		['many times', times.map((time) => `# ${time}`).join('\n')],
		['many dates of others', times.map((time, at) => `d${at}: ${time}`).join('\n')],
		['spaces before a name', `a${many('  ')}b: 1`],
		['spaces in a value', `a: b${many('  ')}c # d${many('  ')}`],
		['spaces in brackets', `a: [b${many('  ')}c]`],
		['quotes that are not closed', `a: ["${many('\\"')}`],
		['single quotes', `a: ['${many("''")}`],
		['names on one line', `a: ${many('b: ')}`],
		['dashes', `a:\n${many('- ')}`],
		['marks', `a: ${many('!b &c ')}`],
		['brackets', `a: ${many('[')}`]
	])('with %s is compared at once', (_, lines) => {
		const file = (updated: string, word: string) => ({ before_body: `---\n${lines}\ncreated: x\nupdated: ${updated}\n---\n`, body: word });
		const start = performance.now();
		expect(isSavedAs(noteSource(file(`x${many('  ')}y`, 'here mine')), file(NOW, 'theirs'))).toBe(false);
		isSavedAs(noteSource(file(`x${many('  ')}y`, 'here mine')), file(NOW, 'here mine'));
		expect(performance.now() - start).toBeLessThan(1000);
	});

	it('is known again with many times in it', () => {
		const text = `---\n${times.map((time) => `# ${time}`).join('\n')}\ncreated: x\nupdated: old\n---\nhere`;
		const file = text.replace('updated: old', `updated: ${NOW}`);
		expect(isSavedAs(text, { before_body: file.slice(0, -4), body: 'here' })).toBe(true);
	});
});
