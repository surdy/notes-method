<!-- A note as the page that `notesmith-ofm` writes, in parts. `note.css` has its look. -->
<script lang="ts">
	import { getNote, getNotePage, togglePlacedTask, type NotePlace } from '$lib/api';
	import { ApiError, reasonOr } from '$lib/api/core';
	import '$lib/note.css';
	import NoteLinks from '$lib/components/NoteLinks.svelte';
	import TitleHeader from '$lib/components/TitleHeader.svelte';
	import { displayTitleFor } from '$lib/display-title';
	import { headingStore } from '$lib/heading-store.svelte';
	import { findText, markText, scrollToText } from '$lib/note-find';
	import { untrack } from 'svelte';
	import { applySyntaxHighlighting, MOST_CODE } from '$lib/editor/code-highlighting';
	import { daemonHasNewPage, forgetDaemon } from '$lib/new-page';
	import { dressNote, foldCallout, startsWithTitle, unfoldAround } from '$lib/note-dress';
	import { copyWhole } from '$lib/long-lines';
	import { haveSameNames } from '$lib/editor/wikilink-resolver';
	import { focusIn, keepReader, type Click, type Kept } from '$lib/note-keep';
	import { readPage, samePage, showPage, type PageAnswer, type PageTask, type ShownPage } from '$lib/note-page';
	import { isAffected, Reloads, type VaultChange } from '$lib/note-reload';
	import { noteTexts } from '$lib/note-text';
	import { NOTE_CLASS } from '$lib/safe-html';
	import { settingsStore } from '$lib/settings.svelte';
	import { vaultStore } from '$lib/stores.svelte';
	import { tabStore } from '$lib/tab-store.svelte';
	import { taskBox } from '$lib/task-box';
	import { toastStore } from '$lib/toast-store.svelte';

	interface Props {
		path: string | null;
		/** The daemon has no such page of this note. */
		onOldDaemon: (path: string) => void;
	}

	let { path, onOldDaemon }: Props = $props();

	let frontmatter = $state<Record<string, unknown>>({});
	/** What the element has: nothing yet, the start of the page or all of it, or the reason why there is none. */
	let stage = $state<'loading' | 'shown' | 'failed'>('loading');
	let error = $state('');
	let scroller: HTMLElement;
	let noteElement = $state<HTMLElement>();
	let links: NoteLinks;
	/** Once a task was clicked, the page has the places of before. No other task counts until it is loaded again. */
	type Shown = ShownPage & { path: string; hash: string; answer: PageAnswer; isUsed: boolean };
	let page: Shown | null = null;
	/** Which files the embeds show. */
	let files: ShownPage['files'] = new WeakMap();
	let loading = new AbortController();
	/** Where the reader wants to be, until the page is there or they go on to something else. */
	let wanted: NotePlace | null = null;
	/** A page of which only the start is there. */
	let started: ShownPage | null = null;
	/** The heading that was chosen in the outline, until the page has it, and until the reader goes on to something else. */
	let goal: number | null = null;
	let chosen: number | null = null;
	/** A click on a task that is on its way. */
	let toggling: Promise<void> = Promise.resolve();
	let changes: VaultChange[] = [];
	/** The notes that there were when the page was asked for. */
	let listed: typeof vaultStore.notes | null = null;
	const isInFullscreen = () => !!document.fullscreenElement && !!noteElement?.contains(document.fullscreenElement);
	const reloads = new Reloads(reload, () => !document.hidden && !isInFullscreen());

	$effect(() => {
		const [element, notePath] = [noteElement, path];
		if (!element || !notePath) return;
		stage = 'loading';
		page = null;
		wanted = null;
		started = null;
		headingStore.clear();
		goal = chosen = null;
		changed += 1;
		element.replaceChildren();
		void untrack(() => load(element, notePath));
		return () => {
			loading.abort();
			reloads.forget();
			changes = [];
			headingStore.clear();
			markText(null);
		};
	});

	/** A link to another place of the note that is shown. */
	$effect(() => {
		const { place } = tabStore;
		// `load` takes it.
		if (!place || !noteElement || place.path !== path) return;
		goal = chosen = null;
		void untrack(() => load(noteElement!, path!));
	});

	/** From the outline. */
	$effect(() => {
		window.addEventListener('notesmith:scroll-to', handleScrollTo);
		return () => window.removeEventListener('notesmith:scroll-to', handleScrollTo);
	});

	export function handleVaultChange(change: VaultChange) {
		if (!path) return;
		// Not only the note can have changed, but also the daemon.
		if (change === 'any') forgetDaemon();
		if (!isOnPage(change)) return;
		changes.push(change);
		reloads.ask();
	}

	function isOnPage(change: VaultChange): boolean {
		const parts = page && 'parts' in page.answer ? page.answer.parts : [];
		const files = new Set([path!, ...parts.map(({ file }) => file)]);
		const isMissingSome = !!noteElement?.querySelector('.internal-embed.mod-empty');
		return isAffected({ path: path!, hash: page?.hash ?? '', files, isMissingSome }, change);
	}

	/**
	 * Whether a file with the name of an embedded one has come or gone. The daemon tells of a picture only by a note that is called like it, and
	 * that one can be gone as well, or have another title. So this looks at the lists of before and after, whatever comes first.
	 */
	function hasOtherNames(): boolean {
		const { notes } = vaultStore;
		if (!noteElement || !listed || listed === notes) return false;
		const embeds = Array.from(noteElement.querySelectorAll('.internal-embed'), (it) => it.getAttribute('src') ?? '');
		return embeds.length > 0 && !haveSameNames(embeds, listed, notes);
	}

	function followNames() {
		if (hasOtherNames()) reloads.ask();
	}

	$effect(() => {
		void vaultStore.notes;
		untrack(followNames);
	});

	async function reload() {
		const [element, notePath] = [noteElement, path];
		await toggling;
		if (!element || !notePath || element !== noteElement || notePath !== path) return;
		// The page can have it by now.
		const isNew = changes.splice(0).some(isOnPage) || hasOtherNames();
		if (isNew) await load(element, notePath, { isByItself: true });
	}

	/** Shows the note, or shows it again. What is there stays until the new page is ready. */
	async function load(element: HTMLElement, notePath: string, { isByItself = false, click = null as Click | null } = {}) {
		loading.abort();
		loading = new AbortController();
		const { signal } = loading;
		const vault = vaultStore.currentVault;
		let kept: Kept | null = null;
		const at = (wanted = tabStore.takePlace(notePath) ?? wanted);
		try {
			await noteTexts.settled(vault, (candidate) => candidate === notePath);
			if (!(await daemonHasNewPage())) {
				if (!signal.aborted) onOldDaemon(notePath);
				return;
			}
			// The new page has them.
			changes = [];
			listed = vaultStore.notes;
			const [answer, note] = await Promise.all([
				getNotePage(vault, notePath, signal, at).then((response) => readPage(response)),
				getNote(vault, notePath)
			]);
			signal.throwIfAborted();
			const isSame = at === null && page && !page.isUsed && samePage(page.answer, answer) && ('hash' in answer || page.hash === note.hash);
			if (isSame && stage === 'shown') return followNames();
			frontmatter = note.frontmatter ?? {};
			stage = 'shown';
			const groups = new Map('tasks' in answer ? answer.tasks.map((task) => [task.status_char, task.group]) : []);
			const hidesTitle = settingsStore.draftConfig?.editor.hide_duplicate_h1 ?? true;
			const title = displayTitleFor({ path: notePath, frontmatter });
			let isStart = true;
			const headings = 'headings' in answer ? (answer.headings ?? []) : [];
			const outline = headings.filter(({ text }) => text).map(({ mark, level, text }) => ({ from: mark, level, text }));
			if (element.firstChild) kept = keepReader(element, scroller, page, click);
			else headingStore.update(outline);
			const again = kept && {
				swap(change: () => void) {
					changed += 1;
					kept!.swap(change);
				},
				async ready(nodes: DocumentFragment, { tasks }: ShownPage, pause: () => Promise<void>) {
					await applySyntaxHighlighting(nodes, { signal, most: MOST_CODE });
					await kept!.ready(nodes, { answer, tasks }, pause);
				}
			};
			const shown = await showPage(element, answer, {
				...{ vault, source: note.body, signal, again },
				poured: () => void goToGoal(),
				async dress(nodes, shown, pause) {
					files = shown.files;
					if (!kept) started = shown;
					if (isStart && hidesTitle) startsWithTitle(nodes, title)?.remove();
					if (nodes.firstElementChild) isStart = false;
					await dressNote(nodes, { shown, groups }, pause);
				}
			});
			page = { ...shown, path: notePath, hash: 'hash' in answer ? answer.hash : note.hash, answer, isUsed: false };
			kept?.end();
			// The list can have changed before its embeds were there.
			followNames();
			if (!kept) await applySyntaxHighlighting(element, { signal, most: MOST_CODE });
			const isWanted = wanted !== null;
			wanted = null;
			started = null;
			// Some are not on the page, such as one in a `select`.
			headingStore.update(outline.filter(({ from }) => shown.headings.has(from)));
			markText(null);
			// Whoever has scrolled while the note was loaded wants to be there.
			if (at !== null && isWanted && (kept || scroller.scrollTop === 0)) goTo(shown.place, at, answer);
			goToGoal();
			goal = null;
			// In another page the outline can have other entries.
			if (kept) chosen = null;
			followOutline();
		} catch (cause) {
			const isChanged = kept?.isBegun();
			kept?.end();
			if (signal.aborted) return;
			wanted = null;
			console.error('Failed to show a note', cause);
			// Another daemon can answer now than the one that was asked before.
			const isGone = cause instanceof ApiError && cause.status === 404;
			if (isGone) forgetDaemon();
			// The page is as good as it was. When the daemon is there again, it is loaded once more.
			if (isByItself && page && !page.isUsed && !isGone && !isChanged) return;
			started = null;
			headingStore.clear();
			stage = 'failed';
			error = cause instanceof Error ? cause.message : 'Failed to load note';
		}
	}

	function goTo(place: Element | null, at: NotePlace, answer: PageAnswer) {
		const before = 'hit' in answer ? answer.hit?.before : null;
		if (typeof at !== 'string' && noteElement && typeof before === 'number') {
			// The name of a PDF file is of the app.
			const isOther = (element: Element) => files.has(element) || element.classList.contains('pdf-embed');
			// In a table that the note has as HTML there can be no place. Then it has to be the only one of the note.
			const text = place
				? noteElement.contains(place) && findText(noteElement, place, at.text, before, isOther)
				: findText(noteElement, noteElement, at.text, null, isOther);
			if (text) {
				unfoldAround(text.startContainer);
				markText(text);
				scrollToText(scroller, text);
				return;
			}
		}
		if (place) goToElement(place);
	}

	function goToElement(place: Element) {
		unfoldAround(place);
		// The title of the note can be hidden on the page, as it is above it.
		if (place.isConnected) place.scrollIntoView({ block: 'start' });
		else scroller.scrollTop = 0;
	}

	/** Goes to the heading that was chosen, if it is there. */
	function goToGoal() {
		if (goal === null) return;
		const element = (started ?? page)?.headings.get(goal);
		// Until all is there, one that is not on the page can still come.
		if (element && (element.isConnected || !started)) goToElement(element);
	}

	function handleScrollTo(event: Event) {
		const { from } = (event as CustomEvent<{ from: number }>).detail;
		if (!path || stage !== 'shown') return;
		wanted = null;
		goal = chosen = from;
		headingStore.setActive(headingStore.headings.findIndex((heading) => heading.from === from));
		goToGoal();
		if (!started) goal = null;
	}

	/** The reader goes on by hand. */
	function forgetGoal() {
		wanted = goal = chosen = null;
	}

	let following = 0;

	/** The outline shows where the reader is: at the last heading that is above the start of the window. */
	function followOutline() {
		cancelAnimationFrame(following);
		following = requestAnimationFrame(() => {
			const shown = started ?? page;
			if (chosen !== null || !shown || !scroller) return;
			const start = scroller.getBoundingClientRect().top + 48;
			let [active, last] = [-1, -Infinity];
			for (const [index, { from }] of headingStore.headings.entries()) {
				const element = shown.headings.get(from);
				// Not one that is folded away.
				if (!element?.getClientRects().length) continue;
				const { top } = element.getBoundingClientRect();
				// The headings of footnotes are at the end, wherever they stand in the note.
				if (top <= start && top >= last) [active, last] = [index, top];
			}
			headingStore.setActive(active);
		});
	}

	/** How often the page was changed, and how often it was when the key or button that is held now was pressed. */
	let changed = 0;
	let pressed: number | null = null;
	let release: ReturnType<typeof setTimeout> | undefined;

	/** The box that was clicked, until the reader goes on to something else. */
	let focused: Element | null = null;

	function handlePress(event: Event) {
		// Such as the key that is held to follow a link, or `Control` for the wheel.
		const isHeld = event instanceof KeyboardEvent && (event.key === 'Enter' ? event.repeat : /^(?:Control|Shift|Alt|Meta)$/.test(event.key));
		if (!isHeld && scroller?.contains(event.target as Node)) forgetGoal();
		clearTimeout(release);
		if (!(event instanceof KeyboardEvent) || event.key === 'Tab') focused = null;
		if (!(event instanceof KeyboardEvent && event.repeat)) pressed = changed;
		else if (noteElement?.contains(event.target as Node)) dropOld(event);
	}

	/** What was begun on the page before does not count for the one that is there now. */
	function dropOld(event: Event) {
		if (pressed === null || pressed === changed) return;
		event.preventDefault();
		event.stopPropagation();
	}

	/** The click comes after this. */
	function handleRelease() {
		clearTimeout(release);
		release = setTimeout(() => (pressed = null), 300);
	}

	function handleClick(event: MouseEvent) {
		const target = event.target as Element;
		if (target instanceof HTMLInputElement && target.type === 'checkbox') {
			event.preventDefault();
			const task = page?.isUsed ? undefined : page?.tasks.get(target);
			if (task) toggle(task);
			return;
		}
		if (target.closest('.copy-code-button')) {
			void copyCode(target.closest('.code-box')?.querySelector('code')?.textContent ?? '');
			return;
		}
		const embed = target.closest('.markdown-embed-title, .embed-open, .file-embed-title')?.closest('.internal-embed');
		const file = embed && files.get(embed);
		if (file?.endsWith('.md')) {
			tabStore.selectNote(file);
			return;
		}
		const link = target.closest('a');
		if (link?.classList.contains('tag')) {
			event.preventDefault();
			return;
		}
		const name = link?.getAttribute('data-href');
		const href = link?.getAttribute('href');
		if (name && link?.classList.contains('internal-link')) {
			event.preventDefault();
			links.open(name, placeOf(event, link), fileOf(link));
		} else if (name || href?.startsWith('#')) {
			event.preventDefault();
			links.openPath(name ?? href!, noteElement ?? null, fileOf(link!));
		} else if (!link) {
			const missing = target.closest('.mod-empty');
			const callout = target.closest('.callout-title')?.closest('.callout.is-collapsible');
			// As with a link to no note: it asks first.
			if (missing) links.open(missing.getAttribute('src') ?? '', placeOf(event, missing), fileOf(missing));
			else if (callout) foldCallout(callout);
		}
	}

	/** The note that an element of the page is from. */
	function fileOf(element: Element): string | null {
		const embed = element.closest('.markdown-embed');
		return (embed && files.get(embed)) ?? path;
	}

	/** A click with the keyboard has no place. */
	function placeOf({ detail, clientX: x, clientY: y }: MouseEvent, element: Element) {
		if (detail > 0) return { x, y };
		const { left, bottom } = element.getBoundingClientRect();
		return { x: left, y: bottom };
	}

	/** What is no link or button for the browser, but has the role of one. */
	function handleKeydown(event: KeyboardEvent) {
		const target = event.target as HTMLElement;
		const role = target.getAttribute('role');
		const isPressed = event.key === 'Enter' || (event.key === ' ' && role === 'button');
		if (!isPressed || !(role === 'button' || role === 'link')) return;
		event.preventDefault();
		target.click();
	}

	async function copyCode(code: string) {
		try {
			await navigator.clipboard.writeText(code);
			toastStore.add('Copied.');
		} catch (cause) {
			toastStore.add('Failed to copy.', 'error');
			console.error('Failed to copy code', cause);
		}
	}

	function toggle(task: PageTask) {
		toggling = sendToggle(task);
	}

	async function sendToggle(task: PageTask) {
		const [element, shown] = [noteElement, page];
		if (!element || !shown) return;
		shown.isUsed = true;
		loading.abort();
		focused = focusIn(element);
		const boxes = [...element.querySelectorAll('input')].filter((box) => shown.tasks.has(box));
		for (const box of boxes) box.disabled = true;
		let isChanged = false;
		try {
			const status = taskBox(task.status_char, task.group).next;
			const placed = { ...task, note_hash: shown.hash };
			await togglePlacedTask(vaultStore.currentVault, shown.path, placed, status);
			isChanged = true;
		} catch (cause) {
			const isOld = cause instanceof ApiError && cause.code === 'note_changed';
			const why = isOld ? 'The note has changed, try again.' : reasonOr('Failed to toggle task.', cause);
			toastStore.add(why, 'error');
			console.error('Failed to toggle task', cause);
		}
		if (path === shown.path && noteElement === element) {
			await load(element, shown.path, { click: { task: isChanged ? task : null, focus: () => focused } });
		}
	}
</script>

<svelte:window onkeydowncapture={handlePress} onpointerdowncapture={handlePress} onkeyupcapture={handleRelease} onpointerupcapture={handleRelease} onpointercancelcapture={handleRelease} />
<svelte:document oncopy={(event) => copyWhole(event, noteElement)} onvisibilitychange={() => reloads.wake()} onfullscreenchange={() => reloads.wake()} />

<div class="note-viewer" bind:this={scroller} onscroll={followOutline} onwheel={forgetGoal}>
	{#if !path}
		<div class="message">Select a note from the sidebar to view it</div>
	{:else}
		{#if stage === 'loading'}
			<div class="message">Loading...</div>
		{:else if stage === 'failed'}
			<div class="message error">{error}</div>
		{/if}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="content" hidden={stage !== 'shown'} onclickcapture={dropOld} onclick={handleClick} onkeydown={handleKeydown}>
			<TitleHeader {path} {frontmatter} variant="viewer" />
			<div class="{NOTE_CLASS} note-page" tabindex="-1" bind:this={noteElement}></div>
		</div>
	{/if}
</div>

<NoteLinks bind:this={links} />

<style>
	.note-viewer {
		flex: 1;
		overflow-y: auto;
		/* Styles of a note cannot lay anything over the rest of the app. */
		contain: layout paint;
		padding: 40px 32px 72px;
		background: var(--editor-bg);
		color: var(--editor-text);
		line-height: var(--reading-line-height);
	}

	.message {
		color: var(--editor-text-muted);
		text-align: center;
	}

	.message.error {
		color: var(--color-danger);
	}

	.content {
		max-width: var(--reading-measure);
		margin: 0 auto;
		font-family: var(--font-reading);
		font-size: var(--reading-font-size);
	}
</style>
