<!-- The reading view: the page of `notesmith-ofm` if the hidden setting is on and the daemon has it, or the old one. -->
<script lang="ts">
	import NotePageView from '$lib/components/NotePageView.svelte';
	import NoteViewer from '$lib/components/NoteViewer.svelte';
	import { wantsNewPage } from '$lib/new-page';

	let { path }: { path: string | null } = $props();

	const isNew = wantsNewPage();
	/** The note for which the daemon said that it has no pages. */
	let without = $state<string | null>(null);
</script>

{#if !isNew}
	<NoteViewer {path} />
{:else if path !== null && path === without}
	<NoteViewer {path} isOutdated />
{:else}
	<NotePageView {path} onOldDaemon={(path) => (without = path)} />
{/if}
