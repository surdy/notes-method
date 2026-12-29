<script lang="ts">
	import favicon from '$lib/assets/favicon.svg';
	import '../app.css';
	import { onMount } from 'svelte';
	import AccessBanner from '$lib/components/AccessBanner.svelte';
	import VaultLoadingBanner from '$lib/components/VaultLoadingBanner.svelte';
	import KeptTexts from '$lib/components/KeptTexts.svelte';
	import LinkCaptures from '$lib/components/LinkCaptures.svelte';
	import { attachPageLeave } from '$lib/page-leave';
	import { themeStore } from '$lib/theme.svelte';

	let { children } = $props();

	themeStore;

	// Before anything reads a note that the last page may have left unsaved.
	const detachPageLeave = typeof window === 'undefined' ? undefined : attachPageLeave();
	onMount(() => detachPageLeave);
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<title>Notesmith</title>
</svelte:head>

{@render children()}
<KeptTexts />
<LinkCaptures />
<AccessBanner />
<VaultLoadingBanner />
