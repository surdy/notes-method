<!-- What a click on a link of a note does, in both reading views. -->
<script lang="ts">
	import { createNote } from '$lib/api';
	import WikilinkResolvePopup from '$lib/components/WikilinkResolvePopup.svelte';
	import type { UnresolvedWikilink } from '$lib/editor/ofm-decorations';
	import { anchorOf, resolveWikilink, splitWikilinkTarget } from '$lib/editor/wikilink-resolver';
	import { tabStore } from '$lib/tab-store.svelte';
	import { toastStore } from '$lib/toast-store.svelte';
	import { vaultStore } from '$lib/stores.svelte';

	let popup = $state<(UnresolvedWikilink & { at: string | null }) | null>(null);

	/**
	 * Opens the note with this name, at the heading or block that the target names. If there is none, or more than one, it asks at
	 * the place of the click. `from` is the note that has the link, for a target such as `#Heading`.
	 */
	export function open(target: string, { x, y }: { x: number; y: number }, from: string | null = null) {
		const { path, name, candidates } = resolveWikilink(target, vaultStore.notes);
		const at = anchorOf(target);
		if (path) tabStore.selectNote(path, at);
		else if (!name && at && from) tabStore.selectNote(from, at);
		else popup = { target: name, candidates, x, y, at };
	}

	/** Goes to a path as in an address, or to a place in `note`. */
	export function openPath(href: string, note: Element | null) {
		let target: string;
		try {
			target = decodeURIComponent(href);
		} catch {
			target = href;
		}
		if (target.startsWith('#')) {
			const id = CSS.escape(target.slice(1));
			// `<a name="…">` is the old way to write a place.
			if (id) (note?.querySelector(`#${id}`) ?? note?.querySelector(`a[name="${id}"]`))?.scrollIntoView();
			return;
		}
		const name = target.replace(/^\.?\//, '').replace(/\.md(?=#|$)/i, '');
		const { path } = resolveWikilink(name, vaultStore.notes);
		if (path) tabStore.selectNote(path, anchorOf(name));
		else toastStore.add(`“${target}” is not a note of this vault.`, 'warning');
	}

	async function create(target: string) {
		popup = null;
		const vault = vaultStore.currentVault;
		if (!vault) return;
		const { folder, title } = splitWikilinkTarget(target);
		if (!title) return;
		try {
			const created = await createNote(vault, title, '', folder ?? 'Inbox');
			await vaultStore.loadNotes();
			tabStore.selectNote(created.path);
			toastStore.add(`Created “${title}”.`);
		} catch (err) {
			toastStore.add(err instanceof Error ? err.message : 'Failed to create note.', 'error');
		}
	}
</script>

{#if popup}
	<WikilinkResolvePopup
		target={popup.target}
		candidates={popup.candidates}
		x={popup.x}
		y={popup.y}
		onNavigate={(path) => {
			const at = popup?.at;
			popup = null;
			tabStore.selectNote(path, at);
		}}
		onCreate={() => create(popup?.target ?? '')}
		onClose={() => (popup = null)}
	/>
{/if}
