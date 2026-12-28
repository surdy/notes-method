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
	import { readPage, showPage, type PageTask, type ShownPage } from '$lib/note-page';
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
	let page: (ShownPage & { path: string; hash: string }) | null = null;
	/** Which files the embeds show. */
	let files: ShownPage['files'] = new WeakMap();
	let loading = new AbortController();

	$effect(() => {
		const [element, notePath] = [noteElement, path];
		if (!element || !notePath) return;
		stage = 'loading';
		page = null;
		element.replaceChildren();
		void load(element, notePath);
		return () => loading.abort();
	});

	/** Shows the note, or shows it again. What is there stays until the new page is ready. */
	async function load(element: HTMLElement, notePath: string) {
		loading.abort();
		loading = new AbortController();
		const { signal } = loading;
		const vault = vaultStore.currentVault;
		try {
			await noteTexts.settled(vault, (candidate) => candidate === notePath);
			if (!(await daemonHasNewPage())) {
				if (!signal.aborted) onOldDaemon(notePath);
				return;
			}
			const [answer, note] = await Promise.all([
				getNotePage(vault, notePath, signal).then((response) => readPage(response)),
				getNote(vault, notePath)
			]);
			signal.throwIfAborted();
			frontmatter = note.frontmatter ?? {};
			stage = 'shown';
			// The reader stays at the same place, also while the page is shorter than it was.
			const top = scroller.scrollTop;
			if (top > 0) element.style.minHeight = `${element.offsetHeight}px`;
			const groups = new Map('tasks' in answer ? answer.tasks.map((task) => [task.status_char, task.group]) : []);
			const hidesTitle = settingsStore.draftConfig?.editor.hide_duplicate_h1 ?? true;
			const title = displayTitleFor({ path: notePath, frontmatter });
			const fold = keepFolds(element);
			let isStart = true;
			const shown = await showPage(element, answer, {
				...{ vault, source: note.body, signal },
				dress(nodes, filesOfPage) {
					files = filesOfPage;
					if (isStart && hidesTitle) startsWithTitle(nodes, title)?.remove();
					if (nodes.firstElementChild) isStart = false;
					dressNote(nodes, { files, groups });
					fold(nodes);
				}
			});
			element.style.minHeight = '';
			if (top > 0) scroller.scrollTop = top;
			page = { ...shown, path: notePath, hash: 'hash' in answer ? answer.hash : '' };
			await applySyntaxHighlighting(element, signal);
		} catch (cause) {
			if (signal.aborted) return;
			console.error('Failed to show a note', cause);
			// Another daemon can answer now than the one that was asked before.
			if (cause instanceof ApiError && cause.status === 404) forgetDaemon();
			stage = 'failed';
			error = cause instanceof Error ? cause.message : 'Failed to load note';
		}
	}

	function handleClick(event: MouseEvent) {
		const target = event.target as Element;
		if (target instanceof HTMLInputElement && target.type === 'checkbox') {
			event.preventDefault();
			const task = page?.tasks.get(target);
			if (task) void toggle(task);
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

	async function toggle(task: PageTask) {
		const [element, shown] = [noteElement, page];
		if (!element || !shown) return;
		// The page has the places of before the click, so no other one counts until it is loaded again.
		page = null;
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
		if (path === shown.path && noteElement === element) await load(element, shown.path);
	}
</script>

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
