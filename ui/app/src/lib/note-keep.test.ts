// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { dressNote, foldBox, isFolded } from './note-dress';
import { focusIn, keepReader } from './note-keep';
import type { PageTask } from './note-page';

const callout = (title: string) =>
	`<div class="callout is-collapsible"><div class="callout-title"><div class="callout-title-inner">${title}</div><div class="callout-fold"></div></div><div class="callout-content"><p>text</p></div></div>`;
const details = (title: string) => `<details><summary>${title}</summary><p>text</p></details>`;
const box = (text: string, mark: number, hash = text) => `<li><input type="checkbox" data-mark="${mark}" data-hash="${hash}"> ${text}</li>`;
const noPause = async () => {};

/** A page, as it comes from `showPage`. */
async function pageOf(html: string) {
	const element = document.createElement('div');
	element.tabIndex = -1;
	element.innerHTML = html;
	await dressNote(element, { files: new WeakMap(), groups: new Map() }, noPause);
	const tasks = new WeakMap<Element, PageTask>();
	for (const it of element.querySelectorAll<HTMLElement>('[data-mark]')) {
		tasks.set(it, { mark: Number(it.dataset.mark), hash: it.dataset.hash!, alike: 1, status_char: ' ', group: 'open' });
	}
	return { element, tasks };
}

/** Shows `after` instead of `before`, once the reader has done something there. */
async function change(before: string, after: string, act: (page: HTMLElement) => void, isClicked = false) {
	const { element, tasks } = await pageOf(before);
	document.body.replaceChildren(element);
	act(element);
	const kept = keepReader(element, document.createElement('div'), { tasks, focus: focusIn(element), isClicked });
	const next = await pageOf(after);
	const nodes = document.createDocumentFragment();
	nodes.append(...next.element.childNodes);
	await kept.ready(nodes, next.tasks, noPause);
	kept.swap(() => element.replaceChildren(nodes));
	kept.end();
	return element;
}

const at = (page: HTMLElement, selector: string, number: number) => page.querySelectorAll<HTMLElement>(selector)[number];
const inputs = (page: HTMLElement) => [...page.querySelectorAll('input')];
afterEach(() => document.body.replaceChildren());

describe('what is folded', () => {
	const folds = (page: HTMLElement) => [...page.querySelectorAll('.callout, details')].map(isFolded);

	it('stays so, also with something new above', async () => {
		const fold = (page: HTMLElement) => [at(page, '.callout', 1), at(page, 'details', 0)].forEach(foldBox);
		const page = callout('a') + callout('b') + details('b');
		expect(await change(page, page, fold).then(folds)).toEqual([false, true, false]);
		expect(await change(page, callout('new') + details('new') + page, fold).then(folds)).toEqual([false, true, false, true, false]);
	});

	it('is as the note says if there are more or less of the same name', async () => {
		const fold = (page: HTMLElement) => foldBox(at(page, '.callout', 0));
		const same = callout('a') + callout('a');
		expect(await change(same, same, fold).then(folds)).toEqual([true, false]);
		expect(await change(same, callout('a') + same, fold).then(folds)).toEqual([false, false, false]);
		expect(await change(same, callout('a'), fold).then(folds)).toEqual([false]);
	});
});

describe('the focus', () => {
	const focus = (number: number) => (page: HTMLElement) => inputs(page)[number].focus();
	const focused = (page: HTMLElement) => (document.activeElement === page ? 'page' : inputs(page).indexOf(document.activeElement as HTMLInputElement));

	it('goes to the same task, or to the page if that is not sure', async () => {
		const page = box('one', 1) + box('two', 2);
		expect(await change(page, box('new', 1) + box('one', 2) + box('two', 3), focus(1)).then(focused)).toBe(2);
		expect(await change(page, box('two', 1) + box('one', 2) + box('two', 3), focus(1)).then(focused)).toBe('page');
		expect(await change(page, box('one', 1), focus(1)).then(focused)).toBe('page');
		// Another status is another line.
		expect(await change(page, box('one', 1) + box('two', 2, 'two done'), focus(1)).then(focused)).toBe('page');
	});

	it('stays on the task that was clicked if all before it is as it was', async () => {
		const page = box('one', 1) + box('two', 2) + box('two', 3);
		const done = box('one', 1) + box('two', 2, 'two done') + box('two', 3);
		expect(await change(page, done, focus(1), true).then(focused)).toBe(1);
		// The first one is new, and is at the place of the one before.
		const moved = box('new', 1) + box('two', 2, 'two done') + box('two', 3);
		expect(await change(page, moved, focus(1), true).then(focused)).toBe('page');
		expect(await change(page, box('one', 1) + box('other', 2) + box('two', 3), focus(1), true).then(focused)).toBe('page');
		expect(await change(page, box('one', 1) + box('two', 9, 'two done'), focus(1), true).then(focused)).toBe('page');
	});

	it('knows links by where they go, and not only by their text', async () => {
		const link = (href: string) => `<a class="internal-link" data-href="${href}" href="${href}">here</a>`;
		const act = (page: HTMLElement) => at(page, 'a', 1).focus();
		const to = (page: HTMLElement) => (document.activeElement === page ? 'page' : document.activeElement?.getAttribute('href'));
		expect(await change(link('a') + link('b'), link('c') + link('a') + link('b'), act).then(to)).toBe('b');
		expect(await change(link('a') + link('b'), link('a') + link('c'), act).then(to)).toBe('page');
	});
});

describe('a player', () => {
	it('goes on in the same place, and stops if it is not sure which one it was', async () => {
		const sound = (name: string) => `<p>${name}</p><audio src="/${name}.wav"></audio>`;
		const pause = vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
		let player: HTMLAudioElement | undefined;
		const act = (page: HTMLElement) => {
			player = at(page, 'audio', 1) as HTMLAudioElement;
			player.currentTime = 5;
		};
		const page = sound('a') + sound('b');
		expect(at(await change(page, sound('new') + page, act), 'audio', 2)).toBe(player);
		expect(pause).not.toHaveBeenCalled();
		expect([...(await change(page, sound('b') + page, act)).querySelectorAll('audio')]).not.toContain(player);
		expect(pause).toHaveBeenCalledOnce();
	});
});
