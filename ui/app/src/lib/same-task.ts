/**
 * Whether a task is surely the same after the note was loaded again. A key that is pressed then must not change another one.
 *
 * Texts and counts do not tell: two sections can both have `- [ ] Review`, and change places. So the rule is that nothing has
 * changed from the start of the page up to the end of the line of the task.
 */
import type { PageAnswer } from './note-page';

type Page = Extract<PageAnswer, { parts: unknown }>;

/**
 * The mark of the task in the new page, or `null` if that is not sure. `clicked` is the mark of the task that the reader has
 * changed: its box is another one now.
 */
export function sameTask(old: PageAnswer, next: PageAnswer, mark: number, clicked: number | null = null): number | null {
	if ('refused' in old || 'refused' in next) return null;
	const marks = marksOf(old);
	const at = marks.findIndex((it) => it.mark === mark);
	const other = marksOf(next)[at];
	if (at < 0 || !other) return null;
	const changed = clicked === null ? -1 : marks.findIndex((it) => it.mark === clicked);
	const [one, two] = [upTo(old, at, changed), upTo(next, at, changed)];
	return one.text === two.text && one.parts.length === two.parts.length && one.parts.every((part, i) => part === two.parts[i])
		? other.mark
		: null;
}

const attribute = ({ key }: Page, name: string) => new RegExp(` data-ns-${name}="${key} (\\d+)"`, 'g');

/** The boxes of the note, with where their tags end. */
function marksOf(page: Page): { mark: number; start: number; end: number }[] {
	const { html } = page.parts[0];
	return [...html.matchAll(attribute(page, 'mark'))].map((match) => ({
		mark: Number(match[1]),
		start: match.index,
		end: html.indexOf('>', match.index) + 1
	}));
}

/** The page up to the end of the line of a task, without what is another one each time, and all that is embedded there. */
function upTo(page: Page, at: number, clicked: number): { text: string; parts: string[] } {
	const { html } = page.parts[0];
	const marks = marksOf(page);
	const rest = html.slice(marks[at].end).search(/<\/?(?:li|ol|ul)\b/);
	const end = rest < 0 ? html.length : marks[at].end + rest;
	let text = '';
	let from = 0;
	for (const [i, { start, end }] of marks.slice(0, at + 1).entries()) {
		// The place in the file is another one if only the properties have changed.
		const piece = html.slice(from, start) + html.slice(html.indexOf('"', html.indexOf('"', start) + 1) + 1, end);
		text += i === clicked ? withoutStatus(piece) : piece;
		from = end;
	}
	text += html.slice(from, end);

	const parts: string[] = [];
	const seen = new Set<number>();
	const add = (html: string) => {
		for (const [, number] of html.matchAll(attribute(page, 'part'))) {
			const part = page.parts[Number(number)];
			if (!part || seen.has(Number(number))) continue;
			seen.add(Number(number));
			parts.push([number, part.file, part.frame, part.html].join('\n').replaceAll(page.key, ''));
			add(part.html);
		}
	};
	add(text);
	return { text: text.replaceAll(page.key, ''), parts };
}

/** `piece` ends with the box. */
function withoutStatus(piece: string): string {
	const item = piece.lastIndexOf('<li');
	const box = piece.lastIndexOf('<input');
	const tag = piece.slice(item, piece.indexOf('>', item) + 1);
	const plain = tag.replace(' is-checked', '').replace(/ data-task="[^"]*"/, '');
	return piece.slice(0, item) + plain + piece.slice(item + tag.length, box) + piece.slice(box).replace(' checked=""', '');
}
