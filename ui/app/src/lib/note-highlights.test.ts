import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const read = (path: string) => readFileSync(join(import.meta.dirname, path), 'utf8');
const css = read('note.css');
const NAMES = ['red', 'orange', 'yellow', 'green', 'blue', 'purple'];

type Colour = [number, number, number];
/** The colours of one block of a theme. In Split, the note is on the light surface. */
function colours(theme: string, selector: string) {
	const file = read(`../styles/themes/${theme}.css`);
	const start = file.indexOf(`${selector} {`);
	expect(start, theme).toBeGreaterThan(-1);
	const block = file.slice(start, file.indexOf('}', start));
	const found = block.matchAll(/--([a-z]+-\d+): #([0-9a-f]{6});/g);
	return new Map([...found].map(([, name, hex]) => [name, [0, 2, 4].map((at) => parseInt(hex.slice(at, at + 2), 16)) as Colour]));
}
const THEMES = [
	['dark', '[data-theme="dark"][data-tone="dark"]'],
	['light', '[data-theme="light"][data-tone="light"]'],
	['split', '[data-theme="split"] .editor-surface']
];

/** By WCAG 2. */
function contrast(one: Colour, other: Colour): number {
	const light = (colour: Colour) => {
		const [r, g, b] = colour.map((it) => (it / 255 <= 0.04045 ? it / 255 / 12.92 : ((it / 255 + 0.055) / 1.055) ** 2.4));
		return 0.2126 * r + 0.7152 * g + 0.0722 * b;
	};
	const [low, high] = [light(one), light(other)].sort((a, b) => a - b);
	return (high + 0.05) / (low + 0.05);
}

describe('highlights with a colour', () => {
	it.each(THEMES)('can be read, and are not the same, in %s', (theme, selector) => {
		const tokens = colours(theme, selector);
		const seen = NAMES.map((name) => {
			const value = new RegExp(`mark\\[data-highlight='${name}'\\] \\{\\s*--highlight: ([^;]+);`).exec(css)?.[1] ?? '';
			const used = [...value.matchAll(/var\(--([a-z]+-\d+)\)/g)].map(([, token]) => tokens.get(token)!);
			expect(used.length, name).toBeGreaterThan(0);
			const colour = [0, 1, 2].map((at) => used.reduce((sum, it) => sum + it[at], 0) / used.length) as Colour;
			// `--editor-text` is the first one, and the second one with high contrast.
			for (const text of ['neutral-10', 'neutral-11']) {
				expect(contrast(tokens.get(text)!, colour), `${name} ${text}`).toBeGreaterThanOrEqual(4.5);
			}
			return colour.map(Math.round).join();
		});
		expect(new Set(seen).size).toBe(NAMES.length);
	});

	it('have all six names in the rules that use them, and an ordinary one is left as it is', () => {
		const lists = [...css.matchAll(/mark:is\(([^)]*)\)/g)].map(([, list]) => [...list.matchAll(/'(\w+)'/g)].map(([, name]) => name));
		expect(lists).toEqual([NAMES, NAMES]);
		expect(css).not.toMatch(/\.note-page mark(\s*\{|\[data-highlight=''\])/);
	});
});
