<!-- A note as the page that `notesmith-ofm` writes, in parts. Its look and the rest of what `NoteViewer` does are not here yet. -->
<script lang="ts">
	import { getNote, getNotePage, togglePlacedTask } from '$lib/api';
	import { ApiError, reasonOr } from '$lib/api/core';
	import NoteLinks from '$lib/components/NoteLinks.svelte';
	import TitleHeader from '$lib/components/TitleHeader.svelte';
	import { applySyntaxHighlighting } from '$lib/editor/code-highlighting';
	import { daemonHasNewPage, forgetDaemon } from '$lib/new-page';
	import { readPage, showPage, type PageTask, type ShownPage } from '$lib/note-page';
	import { noteTexts } from '$lib/note-text';
	import { NOTE_CLASS } from '$lib/safe-html';
	import { vaultStore } from '$lib/stores.svelte';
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
			const shown = await showPage(element, answer, { vault, source: note.body, signal });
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
		const link = target.closest('a');
		const name = link?.getAttribute('data-href');
		const href = link?.getAttribute('href');
		if (name && link?.classList.contains('internal-link')) {
			event.preventDefault();
			links.open(name.replace(/\.md(?=#|$)/i, ''), event);
		} else if (name || href?.startsWith('#')) {
			event.preventDefault();
			links.openPath(name ?? href!, noteElement ?? null);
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
			const status = task.group === 'done' ? 'todo' : 'done';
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
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="content" hidden={stage !== 'shown'} onclick={handleClick}>
			<TitleHeader {path} {frontmatter} variant="viewer" />
			<div class={NOTE_CLASS} bind:this={noteElement}></div>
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
