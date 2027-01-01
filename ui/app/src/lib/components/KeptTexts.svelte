<script lang="ts">
	import { keptTexts, type KeptText } from '$lib/kept-texts';
	import { noteTexts } from '$lib/note-text';
	import { openEditor } from '$lib/open-editor';
	import { vaultStore } from '$lib/stores.svelte';
	import { tabStore } from '$lib/tab-store.svelte';
	import { toastStore } from '$lib/toast-store.svelte';

	const { failed } = keptTexts;
	let saving = $state<string | null>(null);

	function nameOf({ vault, path }: KeptText): string {
		return vault === vaultStore.currentVault ? path : `${path} (vault ${vault})`;
	}

	function isOpen({ vault, path }: KeptText): boolean {
		return vault === vaultStore.currentVault && openEditor()?.path() === path;
	}

	function markGone(kept: KeptText) {
		if (kept.vault === vaultStore.currentVault && !isOpen(kept)) {
			tabStore.markDirty(kept.path, false);
		}
	}

	async function save(kept: KeptText) {
		const replace = kept.failed?.kind === 'changed';
		if (
			replace &&
			!window.confirm(
				`${nameOf(kept)} has another text now.\n\nPress OK to replace that with yours, or Cancel to leave it. You can copy your text and add it by hand.`
			)
		) {
			return;
		}
		saving = kept.id;
		try {
			if (!(await noteTexts.saveKept(kept, replace))) return;
			toastStore.add(`Saved ${nameOf(kept)}.`);
			markGone(kept);
			openEditor()?.changedElsewhere?.(kept.vault, kept.path);
		} finally {
			saving = null;
		}
	}

	async function copy(kept: KeptText) {
		try {
			await navigator.clipboard.writeText(kept.text);
			toastStore.add('Copied.');
		} catch {
			toastStore.add('The text could not be copied. Open “Show text” and copy it there.', 'error');
		}
	}

	async function discard(kept: KeptText) {
		if (!window.confirm(`Discard your unsaved changes to ${nameOf(kept)}?`)) return;
		if (await noteTexts.discardKept(kept)) markGone(kept);
	}
</script>

{#if $failed.length > 0}
	<section class="kept-texts" aria-label="Changes that are not saved">
		{#each $failed as kept (kept.id)}
			<div class="kept">
				<p role="alert">
					Your changes to <strong>{nameOf(kept)}</strong> are not saved. {kept.failed?.message}
				</p>
				<div class="actions">
					<button type="button" disabled={saving !== null} onclick={() => void save(kept)}>
						Save again
					</button>
					<button type="button" onclick={() => void copy(kept)}>Copy</button>
					<button type="button" disabled={saving !== null} onclick={() => void discard(kept)}>
						Discard
					</button>
				</div>
				<details>
					<summary>Show text</summary>
					<textarea readonly rows="8" aria-label={`Your text of ${nameOf(kept)}`} value={kept.text}
					></textarea>
				</details>
			</div>
		{/each}
	</section>
{/if}

<style>
	.kept-texts {
		position: fixed;
		left: 16px;
		bottom: 40px;
		z-index: 65;
		width: min(420px, calc(100vw - 32px));
		max-height: 50vh;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.kept {
		padding: 12px 14px;
		border: 1px solid var(--border-overlay);
		border-left: 4px solid var(--color-danger);
		border-radius: 12px;
		background: var(--bg-panel);
		box-shadow: var(--shadow);
		color: var(--text-default);
		font-size: 14px;
		line-height: 1.4;
	}

	p {
		margin: 0 0 10px;
		overflow-wrap: anywhere;
	}

	.actions {
		display: flex;
		gap: 8px;
	}

	button {
		padding: 4px 10px;
		border: 1px solid var(--border-overlay);
		border-radius: 6px;
		background: transparent;
		color: var(--text-default);
		cursor: pointer;
		font: inherit;
	}

	button:disabled {
		cursor: default;
		opacity: 0.6;
	}

	details {
		margin-top: 10px;
	}

	summary {
		cursor: pointer;
	}

	textarea {
		box-sizing: border-box;
		width: 100%;
		margin-top: 6px;
		background: transparent;
		color: var(--text-default);
		border: 1px solid var(--border-overlay);
		font-family: var(--font-mono, monospace);
	}
</style>
