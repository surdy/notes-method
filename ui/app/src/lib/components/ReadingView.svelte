<!-- The reading view: the page of `notesmith-ofm`, or the old one if the daemon does not have it or the setting says so. -->
<script lang="ts">
	import NotePageView from '$lib/components/NotePageView.svelte';
	import NoteViewer from '$lib/components/NoteViewer.svelte';
	import { daemonHasNewPage, wantsNewPage } from '$lib/new-page';
	import type { VaultChange } from '$lib/note-reload';

	let { path }: { path: string | null } = $props();

	let isNew = $state(wantsNewPage());
	/** The settings can be in a window of their own. */
	const lookAgain = () => (isNew = wantsNewPage());
	/** The note for which the daemon said that it has no pages. */
	let without = $state<string | null>(null);
	let newPage = $state<NotePageView>();

	export function handleVaultChange(change: VaultChange) {
		newPage?.handleVaultChange(change);
		// Another daemon can answer now.
		if (without === null || change !== 'any') return;
		void daemonHasNewPage().then(
			(isThere) => isThere && (without = null),
			() => {}
		);
	}
</script>

<svelte:window onstorage={lookAgain} onfocus={lookAgain} />

{#if !isNew}
	<NoteViewer {path} />
{:else if path !== null && path === without}
	<NoteViewer {path} isOutdated />
{:else}
	<NotePageView bind:this={newPage} {path} onOldDaemon={(path) => (without = path)} />
{/if}
