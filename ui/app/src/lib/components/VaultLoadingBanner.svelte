<script lang="ts">
	import { vaultLoading } from '$lib/api/core';
</script>

{#if $vaultLoading}
	<div class="loading-banner" role="status">{$vaultLoading}</div>
{/if}

<style>
	.loading-banner {
		position: fixed;
		left: 50%;
		bottom: 40px;
		transform: translateX(-50%);
		z-index: 1000;
		box-sizing: border-box;
		width: min(760px, calc(100vw - 32px));
		padding: 12px 16px;
		background: var(--info-banner);
		color: var(--info-banner-text);
		border: 1px solid var(--border-translucent-strong);
		border-radius: var(--radius-sm);
		font-size: 13px;
		line-height: 1.5;
	}
</style>
