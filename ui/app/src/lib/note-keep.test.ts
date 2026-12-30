// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { dressNote, foldBox, isFolded } from './note-dress';
import { focusIn, keepReader } from './note-keep';
import type { PageTask } from './note-page';

const callout = (title: string) =>
	`<div class="callout is-collapsible"><div class="callout-title"><div class="callout-title-inner">${title}</div><div class="callout-fold"></div></div><div class="callout-content"><p>text</p></div></div>`;
const details = (title: string) => `<details><summary>${title}</summary><p>text</p></details>`;
/** As the library writes it. */
const box = (text: string, mark: number, status = '') =>
	`<li class="task-list-item${status && ' is-checked'}" data-task="${status}" dir="auto"><input class="task-list-item-checkbox" type="checkbox"${status && ' checked=""'} data-ns-mark="KEY ${mark}"> ${text}</li>`;
const noPause = async () => {};

/** A page, as it comes from `showPage`. */
async function pageOf(html: string, embedded = '', key = 'abc1') {
	html = html.replaceAll('KEY', key);
	const element = document.createElement('div');
	element.tabIndex = -1;
	element.innerHTML = html;
	await dressNote(element, { shown: { files: new WeakMap(), place: null }, groups: new Map() }, noPause);
	const tasks = new WeakMap<Element, PageTask>();
	for (const it of element.querySelectorAll<HTMLElement>('[data-ns-mark]')) {
		tasks.set(it, { mark: Number(it.dataset.nsMark!.split(' ')[1]), hash: 'the same', alike: 1, status_char: ' ', group: 'open' });
	}
	const parts = [html, embedded].map((html, at) => ({ file: `${at}.md`, frame: '', html }));
	return { element, tasks, answer: { parts, key, hash: '', tasks: [] } };
}

/** Shows `after` instead of `before`, once the reader has done something there. */
async function change(before: string, after: string, act: (page: HTMLElement) => void, { clicked = -1, embedded = ['', ''], meanwhile = act } = {}) {
	const old = await pageOf(before, embedded[0]);
	const { element, tasks } = old;
	document.body.replaceChildren(element);
	act(element);
	const box = inputs(element)[clicked];
	const focus = focusIn(element);
	if (box) box.blur();
	const click = box ? { task: tasks.get(box)!, focus: () => focus } : null;
	const kept = keepReader(element, document.createElement('div'), old, click);
	const next = await pageOf(after, embedded[1], 'abc2');
	const nodes = document.createDocumentFragment();
	nodes.append(...next.element.childNodes);
	await kept.ready(nodes, next, noPause);
	if (meanwhile !== act) meanwhile(element);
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

	it('goes to a task only if all of the page up to it is as it was', async () => {
		const page = `<h2>Home</h2><ul>${box('one', 1)}${box('two', 2)}</ul><p>end</p>`;
		expect(await change(page, page, focus(1)).then(focused)).toBe(1);
		expect(await change(page, page.replace('end', 'other').replace('</ul>', `${box('new', 3)}</ul>`), focus(1)).then(focused)).toBe(1);
		// The properties are longer now, which nobody sees.
		expect(await change(page, page.replace('KEY 1', 'KEY 8').replace('KEY 2', 'KEY 9'), focus(1)).then(focused)).toBe(1);
		for (const [from, to] of [
			['Home', 'Work'],
			['<ul>', `<ul>${box('new', 0)}`],
			['> two', '> two more'],
			[box('two', 2), ''],
			[box('two', 2), box('two', 2, 'x')],
			[box('one', 1), box('one', 1, 'x')]
		]) {
			expect(await change(page, page.replace(from, to), focus(1)).then(focused), to).toBe('page');
		}
	});

	it('does not go to a task with the same text in another section', async () => {
		const section = (name: string, mark: number) => `<h2>${name}</h2><ul>${box('Review', mark)}</ul>`;
		const act = focus(0);
		expect(await change(section('Home', 1) + section('Work', 2), section('Work', 1) + section('Home', 2), act).then(focused)).toBe('page');
	});

	it('stays on the task that was clicked', async () => {
		const page = box('one', 1) + box('two', 2) + box('three', 3);
		const done = box('one', 1) + box('two', 2, 'x') + box('three', 3);
		expect(await change(page, done, focus(1), { clicked: 1 }).then(focused)).toBe(1);
		expect(await change(done, page, focus(1), { clicked: 1 }).then(focused)).toBe(1);
		// Also on one that the reader went to since.
		expect(await change(page, done, focus(1), { clicked: 1, meanwhile: focus(2) }).then(focused)).toBe(2);
		expect(await change(page, box('new', 0) + done, focus(1), { clicked: 1 }).then(focused)).toBe('page');
		expect(await change(page, done.replace('one', 'other'), focus(1), { clicked: 1 }).then(focused)).toBe('page');
		expect(await change(page, box('one', 1, 'x') + box('two', 2, 'x'), focus(1), { clicked: 1 }).then(focused)).toBe('page');
	});

	it('looks at what is embedded above the task', async () => {
		const embed = '<p><span data-ns-part="KEY 1"></span></p>';
		const [above, below] = [embed + box('one', 1), box('one', 1) + embed];
		expect(await change(above, above, focus(0), { embedded: ['a', 'a'] }).then(focused)).toBe(0);
		expect(await change(above, above, focus(0), { embedded: ['a', 'b'] }).then(focused)).toBe('page');
		expect(await change(below, below, focus(0), { embedded: ['a', 'b'] }).then(focused)).toBe(0);
	});

	it('is where the reader is when the page changes, and not where they were when it was asked for', async () => {
		const page = box('one', 1) + box('two', 2);
		expect(await change(page, page + '<p>new</p>', focus(0), { meanwhile: focus(1) }).then(focused)).toBe(1);
		const away = document.createElement('button');
		const leave = () => {
			document.body.append(away);
			away.focus();
		};
		await change(page, page + '<p>new</p>', focus(0), { meanwhile: leave });
		expect(document.activeElement).toBe(away);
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
