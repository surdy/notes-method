import type { Text } from '@codemirror/state';

/**
 * Where a line of the saved text is in the text that the editor has now, which can have changes that are not saved. Null if it is
 * where the texts differ, or if nobody can say which line is meant: `name`, the heading or `^block` that led to the line, is also in
 * what is new above it.
 */
export function followLine(saved: Text, now: Text, line: number, name: string): number | null {
	if (line < 1 || line > saved.lines) return null;
	if (saved.eq(now)) return line;
	const [old, current] = [saved.toJSON(), now.toJSON()];
	const most = Math.min(old.length, current.length);
	let above = 0;
	while (above < most && old[above] === current[above]) above += 1;
	if (line <= above) return line;
	let below = 0;
	while (below < most - above && old[old.length - 1 - below] === current[current.length - 1 - below]) below += 1;
	if (old.length - line >= below) return null;
	// Only letters and digits, as a link does not have to write a heading with all its signs.
	const plain = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
	const isNamed = plain(current.slice(above, current.length - below).join('\n')).includes(plain(name.slice(name.lastIndexOf('#') + 1)));
	return isNamed ? null : current.length - old.length + line;
}
