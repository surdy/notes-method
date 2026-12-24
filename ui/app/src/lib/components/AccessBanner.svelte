<script lang="ts">
	import { accessRefusal } from '$lib/api/core';
</script>

{#if $accessRefusal}
	<div class="access-banner" role="alert">
		<div class="copy">
			<strong>The Notesmith server refuses this app.</strong>
			<span>{$accessRefusal.message}</span>
		</div>
		<button type="button" onclick={() => window.location.reload()}>Try again</button>
	</div>
{/if}

<style>
	.access-banner {
		position: fixed;
		left: 50%;
		bottom: 40px;
		transform: translateX(-50%);
		z-index: 1000;
		display: flex;
		align-items: center;
		gap: 16px;
		width: min(760px, calc(100vw - 32px));
		padding: 12px 16px;
		background: var(--info-banner);
		color: var(--info-banner-text);
		border: 1px solid var(--border-translucent-strong);
		border-radius: var(--radius-sm);
		font-size: 13px;
		line-height: 1.5;
	}

	.copy {
		display: flex;
		flex-direction: column;
		gap: 4px;
		overflow-wrap: anywhere;
		user-select: text;
	}

	button {
		border: 1px solid var(--border-translucent-strong);
		border-radius: 999px;
		background: var(--surface-translucent-strong);
		color: inherit;
		padding: 4px 10px;
		font-size: 12px;
		cursor: pointer;
		white-space: nowrap;
	}

	button:hover {
		background: var(--surface-translucent-emphasis);
	}
</style>
