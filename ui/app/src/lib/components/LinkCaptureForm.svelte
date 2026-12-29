<script lang="ts">
	import { onMount } from 'svelte';
	import { capture as saveCapture } from '$lib/api';
	import { appId } from '$lib/app-id';
	import { isNoAnswer, reasonOr } from '$lib/api/core';
	import { linkCaptures, startsWithFrontmatter } from '$lib/link-captures.svelte';
	import { toastStore } from '$lib/toast-store.svelte';

	// The first one for as long as this form is shown: each gets a form of its own.
	const capture = linkCaptures.waiting[0];

	/** A click or key press meant for what was here before must not save this text. */
	const READY_AFTER_MS = 700;

	let textArea = $state<HTMLTextAreaElement | undefined>();
	let ready = $state(false);
	let saving = $state(false);
	let error = $state('');
	let mayBeSaved = $state(false);
	let others = $derived(linkCaptures.waiting.length - 1);
	let lines = $derived(capture.text.split('\n').length);
	let canSave = $derived(ready && !saving && capture.text.trim() !== '');

	onMount(() => {
		textArea?.focus();
		textArea?.setSelectionRange(0, 0);
		const timer = setTimeout(() => (ready = true), READY_AFTER_MS);
		return () => clearTimeout(timer);
	});

	async function save() {
		if (!canSave) return;
		saving = true;
		error = '';
		mayBeSaved = false;
		try {
			const created = await saveCapture(
				capture.vault,
				capture.text,
				capture.title.trim() || undefined
			);
			toastStore.add(`Saved as ${created.path}`);
			linkCaptures.remove(capture.id);
		} catch (cause) {
			console.error('Failed to save the text of a link', cause);
			error = `${reasonOr('The note could not be saved.', cause).replace(/[.\s]*$/, '.')} Your text is still here.`;
			mayBeSaved = isNoAnswer(cause);
			saving = false;
		}
	}

	function handleKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
			event.preventDefault();
			if (!event.repeat) void save();
		} else if (event.key === 'Escape' && !saving) {
			event.preventDefault();
			// Not after an edit: one key should not lose what the user wrote.
			if (capture.text === capture.original && !capture.title) linkCaptures.remove(capture.id);
		}
	}
</script>

<div
	aria-labelledby={appId('link-capture-title')}
	aria-modal="true"
	class="backdrop"
	onkeydown={handleKeydown}
	role="dialog"
	tabindex="-1"
>
	<div class="sheet">
		<h2 id={appId('link-capture-title')}>Quick capture</h2>
		<p class="origin">
			This text comes from a link that a website or a program opened. It is saved only if you
			choose Save.
		</p>

		<p class="vault">Vault: <strong>{capture.vault}</strong></p>

		<label class="field">
			<span class="label">Text of the note</span>
			<textarea
				bind:this={textArea}
				bind:value={capture.text}
				oninput={() => linkCaptures.keep()}
				autocapitalize="off"
				readonly={saving}
				rows="12"
				spellcheck="false"
			></textarea>
		</label>
		<p class="size">
			{lines}
			{lines === 1 ? 'line' : 'lines'}, {capture.text.length} characters. This is the whole note.
		</p>
		{#each capture.changes as change (change)}
			<p class="notice">{change}</p>
		{/each}
		{#if startsWithFrontmatter(capture.text)}
			<p class="notice" role="status">
				The text starts with frontmatter, which sets the properties of the note.
			</p>
		{/if}

		<label class="field">
			<span class="label">Title (optional)</span>
			<input
				bind:value={capture.title}
				oninput={() => linkCaptures.keep()}
				autocapitalize="off"
				placeholder="From the text if empty"
				readonly={saving}
				type="text"
			/>
		</label>

		{#if error}<p class="error" role="alert">{error}</p>{/if}

		<div class="actions">
			{#if others > 0}
				<span class="others">
					{others} more waiting{linkCaptures.dropped > 0 ? `, ${linkCaptures.dropped} dropped` : ''}
				</span>
				<button disabled={saving} onclick={() => linkCaptures.clear()} type="button">
					Discard all
				</button>
			{/if}
			{#if mayBeSaved}
				<button onclick={() => (linkCaptures.aside = true)} type="button">Look first</button>
			{/if}
			<button disabled={saving} onclick={() => linkCaptures.remove(capture.id)} type="button">
				Discard
			</button>
			<button class="primary" disabled={!canSave} onclick={() => void save()} type="button">
				{saving ? 'Saving…' : 'Save'}
			</button>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 210;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 16px;
		background: var(--overlay);
	}

	.sheet {
		display: flex;
		flex-direction: column;
		width: min(640px, 100%);
		max-height: 100%;
		overflow-y: auto;
		padding: 20px;
		background: var(--bg-panel);
		color: var(--text-default);
		border: 1px solid var(--border-overlay);
		border-radius: 12px;
		box-shadow: var(--shadow);
		font-size: 13px;
	}

	h2 {
		margin: 0 0 8px;
		font-size: 16px;
		font-weight: 600;
	}

	p {
		margin: 0 0 12px;
		overflow-wrap: anywhere;
	}

	.origin,
	.size,
	.label,
	.others {
		color: var(--text-secondary);
	}

	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin-bottom: 8px;
	}

	.label,
	.size,
	.others {
		font-size: 12px;
	}

	textarea,
	input {
		padding: 8px 10px;
		border: 1px solid var(--border-input);
		border-radius: 4px;
		background: var(--bg-input);
		color: var(--text-default);
		font-size: 13px;
	}

	textarea {
		min-height: 120px;
		resize: vertical;
		font-family: var(--font-mono);
		line-height: 1.5;
	}

	textarea:focus,
	input:focus {
		outline: none;
		border-color: var(--accent);
	}

	.notice {
		padding: 8px 10px;
		border-left: 3px solid var(--accent);
		background: var(--bg-secondary);
	}

	.error {
		color: var(--color-danger);
	}

	.actions {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 8px;
	}

	.others {
		margin-right: auto;
	}

	button {
		padding: 6px 14px;
		border: 1px solid var(--border-strong);
		border-radius: 4px;
		background: transparent;
		color: var(--text-default);
		font-size: 13px;
		cursor: pointer;
	}

	button:hover:not(:disabled) {
		background: var(--bg-hover);
	}

	button.primary {
		border-color: var(--accent-bg);
		background: var(--accent-bg);
		color: var(--text-inverse);
	}

	button.primary:hover:not(:disabled) {
		background: var(--accent-hover);
	}

	button:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
