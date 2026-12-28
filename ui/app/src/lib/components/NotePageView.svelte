<!-- A note as the page that `notesmith-ofm` writes, in parts. `note.css` has its look. -->
<script lang="ts">
	import { getNote, getNotePage, togglePlacedTask } from '$lib/api';
	import { ApiError, reasonOr } from '$lib/api/core';
	import '$lib/note.css';
	import NoteLinks from '$lib/components/NoteLinks.svelte';
	import TitleHeader from '$lib/components/TitleHeader.svelte';
	import { displayTitleFor } from '$lib/display-title';
	import { applySyntaxHighlighting } from '$lib/editor/code-highlighting';
	import { daemonHasNewPage, forgetDaemon } from '$lib/new-page';
	import { dressNote, foldCallout, keepFolds, startsWithTitle } from '$lib/note-dress';
	import { focusIn, keepReader, type Kept } from '$lib/note-keep';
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
	let page: (ShownPage & { path: string; hash: string; answer: PageAnswer }) | null = null;
	/** Which files the embeds show. */
	let files: ShownPage['files'] = new WeakMap();
	let loading = new AbortController();
	/** A click on a task that is on its way. */
	let toggling: Promise<void> = Promise.resolve();
	let changes: VaultChange[] = [];
	const isInFullscreen = () => !!document.fullscreenElement && !!noteElement?.contains(document.fullscreenElement);
	const reloads = new Reloads(reload, () => !document.hidden && !isInFullscreen());

	$effect(() => {
		const [element, notePath] = [noteElement, path];
		if (!element || !notePath) return;
		stage = 'loading';
		page = null;
		element.replaceChildren();
		void load(element, notePath);
		return () => {
			loading.abort();
			reloads.forget();
			changes = [];
		};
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

	async function reload() {
		const [element, notePath] = [noteElement, path];
		await toggling;
		if (!element || !notePath || element !== noteElement || notePath !== path) return;
		// The page can have it by now.
		const isNew = changes.splice(0).some(isOnPage);
		if (isNew) await load(element, notePath, { isByItself: true });
	}

	/** Shows the note, or shows it again. What is there stays until the new page is ready. */
	async function load(element: HTMLElement, notePath: string, { isByItself = false, focus = focusIn(element) } = {}) {
		loading.abort();
		loading = new AbortController();
		const { signal } = loading;
		const vault = vaultStore.currentVault;
		let kept: Kept | null = null;
		try {
			await noteTexts.settled(vault, (candidate) => candidate === notePath);
			if (!(await daemonHasNewPage())) {
				if (!signal.aborted) onOldDaemon(notePath);
				return;
			}
			// The new page has them.
			changes = [];
			const [answer, note] = await Promise.all([
				getNotePage(vault, notePath, signal).then((response) => readPage(response)),
				getNote(vault, notePath)
			]);
			signal.throwIfAborted();
			const isSame = page && samePage(page.answer, answer) && ('hash' in answer || page.hash === note.hash);
			if (isSame && stage === 'shown') return;
			frontmatter = note.frontmatter ?? {};
			stage = 'shown';
			const groups = new Map('tasks' in answer ? answer.tasks.map((task) => [task.status_char, task.group]) : []);
			const hidesTitle = settingsStore.draftConfig?.editor.hide_duplicate_h1 ?? true;
			const title = displayTitleFor({ path: notePath, frontmatter });
			let isStart = true;
			if (element.firstChild) kept = keepReader(element, scroller, focus);
			const again = kept && {
				swap: kept.swap,
				async ready(nodes: DocumentFragment) {
					await applySyntaxHighlighting(nodes, signal);
					keepFolds(element)(nodes);
				}
			};
			const shown = await showPage(element, answer, {
				...{ vault, source: note.body, signal, again },
				dress(nodes, filesOfPage) {
					files = filesOfPage;
					if (isStart && hidesTitle) startsWithTitle(nodes, title)?.remove();
					if (nodes.firstElementChild) isStart = false;
					dressNote(nodes, { files, groups });
					if (!kept) keepFolds(element)(nodes);
				}
			});
			page = { ...shown, path: notePath, hash: 'hash' in answer ? answer.hash : note.hash, answer };
			kept?.end();
			if (!kept) await applySyntaxHighlighting(element, signal);
		} catch (cause) {
			const isChanged = kept?.isBegun();
			kept?.end();
			if (signal.aborted) return;
			console.error('Failed to show a note', cause);
			// Another daemon can answer now than the one that was asked before.
			const isGone = cause instanceof ApiError && cause.status === 404;
			if (isGone) forgetDaemon();
			// The page is as good as it was. When the daemon is there again, it is loaded once more.
			if (isByItself && page && !isGone && !isChanged) return;
			stage = 'failed';
			error = cause instanceof Error ? cause.message : 'Failed to load note';
		}
	}

	function handleClick(event: MouseEvent) {
		const target = event.target as Element;
		if (target instanceof HTMLInputElement && target.type === 'checkbox') {
			event.preventDefault();
			const task = page?.tasks.get(target);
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
			links.open(name.replace(/\.md(?=#|$)/i, ''), placeOf(event, link));
		} else if (name || href?.startsWith('#')) {
			event.preventDefault();
			links.openPath(name ?? href!, noteElement ?? null);
		} else if (!link) {
			const missing = target.closest('.mod-empty');
			const callout = target.closest('.callout-title')?.closest('.callout.is-collapsible');
			// As with a link to no note: it asks first.
			if (missing) links.open(missing.getAttribute('src') ?? '', placeOf(event, missing));
			else if (callout) foldCallout(callout);
		}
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
		// The page has the places of before the click, so no other one counts until it is loaded again.
		page = null;
		loading.abort();
		const focus = focusIn(element);
		const boxes = [...element.querySelectorAll('input')].filter((box) => shown.tasks.has(box));
		for (const box of boxes) box.disabled = true;
		try {
			const status = taskBox(task.status_char, task.group).next;
			const placed = { ...task, note_hash: shown.hash };
			await togglePlacedTask(vaultStore.currentVault, shown.path, placed, status);
		} catch (cause) {
			const isChanged = cause instanceof ApiError && cause.code === 'note_changed';
			const why = isChanged ? 'The note has changed, try again.' : reasonOr('Failed to toggle task.', cause);
			toastStore.add(why, 'error');
			console.error('Failed to toggle task', cause);
		}
		if (path === shown.path && noteElement === element) await load(element, shown.path, { focus });
	}
</script>

<svelte:document onvisibilitychange={() => reloads.wake()} onfullscreenchange={() => reloads.wake()} />

<div class="note-viewer" bind:this={scroller}>
	{#if !path}
		<div class="message">Select a note from the sidebar to view it</div>
	{:else}
		{#if stage === 'loading'}
			<div class="message">Loading...</div>
		{:else if stage === 'failed'}
			<div class="message error">{error}</div>
		{/if}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="content" hidden={stage !== 'shown'} onclick={handleClick} onkeydown={handleKeydown}>
			<TitleHeader {path} {frontmatter} variant="viewer" />
			<div class="{NOTE_CLASS} note-page" bind:this={noteElement}></div>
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
