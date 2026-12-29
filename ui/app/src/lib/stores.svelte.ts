import { listNotes, type NoteSummary } from './api';
import { clearApiError, reportApiError } from './stores/api-errors.svelte.ts';
import { buildTree, type FolderNode } from './tree-builder';

class VaultStore {
currentVault = $state('');
notes = $state<NoteSummary[]>([]);
loading = $state(false);
error = $state<unknown | null>(null);

get tree(): FolderNode {
return buildTree(this.notes);
}

async loadNotes() {
const vault = this.currentVault;
if (!vault) return;

this.loading = true;
this.error = null;
clearApiError();
try {
const notes = await listNotes(vault);
// The answer can take minutes while the daemon loads the vault.
if (this.currentVault === vault) this.notes = notes;
} catch (error) {
if (this.currentVault !== vault) return;
this.error = error;
reportApiError(error, 'list-notes');
} finally {
if (this.currentVault === vault) this.loading = false;
}
}

clearError() {
this.error = null;
clearApiError();
}
}

export const vaultStore = new VaultStore();
export type { FolderNode, NoteNode } from './tree-builder';
