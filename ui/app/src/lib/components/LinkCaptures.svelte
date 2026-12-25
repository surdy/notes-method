<script lang="ts">
	import { onMount } from 'svelte';
	import { inputPalette } from '$lib/input-palette.svelte';
	import { linkCaptures } from '$lib/link-captures.svelte';
	import LinkCaptureForm from './LinkCaptureForm.svelte';

	onMount(() => linkCaptures.listen(window));

	let current = $derived(linkCaptures.waiting.at(0));
</script>

{#if current}
	{#if inputPalette.request}
		<!-- The user is writing something of their own, which has to stay. -->
		<p class="waiting" role="status">
			A link wants to add a note. You can look at it when you are done here.
		</p>
	{:else if linkCaptures.aside}
		<p class="waiting" role="status">
			The text of a link still waits.
			<button type="button" onclick={() => (linkCaptures.aside = false)}>Show it</button>
		</p>
	{:else}
		{#key current.id}
			<LinkCaptureForm />
		{/key}
	{/if}
{/if}

<style>
	.waiting {
		position: fixed;
		left: 50%;
		bottom: 40px;
		transform: translateX(-50%);
		z-index: 60;
		margin: 0;
		padding: 10px 16px;
		background: var(--bg-panel);
		color: var(--text-default);
		border: 1px solid var(--border-overlay);
		border-radius: 8px;
		box-shadow: var(--shadow);
		font-size: 13px;
	}

	button {
		padding: 0;
		border: none;
		background: transparent;
		color: inherit;
		cursor: pointer;
		font: inherit;
		text-decoration: underline;
	}
</style>
