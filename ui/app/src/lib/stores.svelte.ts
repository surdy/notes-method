import { listNotes, type NoteSummary } from './api';
import { clearApiError, reportApiError } from './stores/api-errors.svelte.ts';
import { buildTree, type FolderNode } from './tree-builder';

class VaultStore {
/** Of the lists that were asked for, and of those the newest that is there. */
private asked = 0;
private newest = 0;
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

const load = (this.asked += 1);
this.loading = true;
this.error = null;
clearApiError();
try {
const notes = await listNotes(vault);
// The answer can take minutes while the daemon loads the vault.
// Nor do the answers have to come in the order of the questions.
if (this.currentVault !== vault || load < this.newest) return;
this.newest = load;
this.notes = notes;
} catch (error) {
if (this.currentVault !== vault || load < this.newest) return;
this.error = error;
reportApiError(error, 'list-notes');
} finally {
if (load === this.asked) this.loading = false;
}
}

clearError() {
this.error = null;
clearApiError();
}
}

export const vaultStore = new VaultStore();
export type { FolderNode, NoteNode } from './tree-builder';
