import {
	capture,
	createNote,
	ensureDaily,
	getNoteCopy,
	instantiateTemplate,
	listTemplates,
	routeApply,
	suggestFieldValues
} from './api';
import { reasonOr } from './api/core';
import { buildPromptSteps } from './template-prompts';
import { goto } from '$app/navigation';
import { base } from '$app/paths';
import { createOrOpenFolderNote, listFolderPickerItems } from './folder-notes';
import { activeEditorStore } from './editor/active-editor.svelte';
import { activeSession } from './agent/active-session.svelte';
import {
	applyModeFor,
	instructionFor,
	INLINE_COMMANDS,
	type InlineCommandId
} from './agent/inline-commands';
import { inputPalette } from './input-palette.svelte';
import { noteTexts } from './note-text';
import { isSavedNow, NotSavedError, renameWhenSaved } from './open-editor';
import { noteDocument } from './safe-html';
import { tabStore } from './tab-store.svelte';
import { toastStore } from './toast-store.svelte';
import { vaultStore } from './stores.svelte';

export interface Command {
id: string;
label: string;
category:
	| 'Notes'
	| 'Tasks'
	| 'Templates'
	| 'Navigation'
	| 'Vault'
	| 'Settings'
	| 'Appearance'
	| 'AI';
shortcut?: string;
execute: () => void | Promise<void>;
}

function notifyError(message: string, cause: unknown) {
console.error(message, cause);
toastStore.add(reasonOr(message, cause), 'error');
}

/**
 * Run an inline editor command (issue #195) against the active note's selection.
 * Reads the selection from the active editor and dispatches it to the shared
 * chat agent session — no chat panel expansion required. Missing editor,
 * selection, or agent degrade to a warning toast rather than throwing.
 *
 * The `custom` command first opens the input palette to collect a free-form
 * instruction. Shared by the command palette and the editor's right-click menu.
 */
export async function runInlineEditorCommand(id: InlineCommandId): Promise<void> {
if (id === 'custom') {
	inputPalette.open({
		steps: [
			{
				mode: 'text',
				label: 'Instruction',
				placeholder: 'e.g. Make this more formal',
				required: true
			}
		],
		onComplete: async ([prompt]) => {
			if (!prompt?.trim()) return;
			await dispatchInlineCommand('custom', prompt.trim());
		}
	});
	return;
}
await dispatchInlineCommand(id);
}

async function dispatchInlineCommand(id: InlineCommandId, customPrompt?: string): Promise<void> {
const view = activeEditorStore.view;
if (!view) {
	toastStore.add('Open a note first.', 'warning');
	return;
}
const sel = view.state.selection.main;
const selection = view.state.sliceDoc(sel.from, sel.to);
if (!selection.trim()) {
	toastStore.add('Select some text first.', 'warning');
	return;
}
const store = activeSession.current;
if (!store || !store.selectedAgent) {
	toastStore.add('Start the agent panel first.', 'warning');
	return;
}
try {
	await store.runInlineCommand({
		instruction: instructionFor(id, customPrompt),
		selection,
		applyMode: applyModeFor(id),
		activeNote: tabStore.selectedPath
	});
} catch (cause) {
	notifyError('Failed to run the AI command.', cause);
}
}

async function reloadAndNavigate(path?: string, onNavigate?: (path: string) => void) {
await vaultStore.loadNotes();
if (path && onNavigate) {
onNavigate(path);
}
}

/** Shows a note that was just created. It is there, also if this fails. */
async function openCreated(path: string, onNavigate: (path: string) => void) {
	try {
		await reloadAndNavigate(path, onNavigate);
	} catch (cause) {
		notifyError('The note was created, but could not be opened.', cause);
	}
}

export function buildCommands(vault: string, onNavigate: (path: string) => void): Command[] {
const requireVault = (): string | null => {
if (!vault) {
toastStore.add('Select a vault first.', 'warning');
return null;
}
return vault;
};

return [
{
id: 'new-note',
label: 'New Note',
category: 'Notes',
shortcut: '⌘N',
execute: () => {
const currentVault = requireVault();
if (!currentVault) return;

inputPalette.open({
steps: [
	{
		mode: 'text',
		label: 'Note title',
		placeholder: 'Enter a title...',
		required: true
	},
	{
		mode: 'text',
		label: 'Folder',
		placeholder: 'Inbox',
		defaultValue: 'Inbox'
	}
],
onComplete: async ([title, folder]) => {
	if (!title?.trim()) return;

	const created = await createNote(
		currentVault,
		title.trim(),
		'',
		folder?.trim() || undefined
	);
	await openCreated(created.path, onNavigate);
},
draft: { key: `new-note:${currentVault}`, failure: 'Failed to create note.' }
});
}
},
{
id: 'capture',
label: 'Quick Capture',
category: 'Notes',
shortcut: '⌘⇧N',
execute: () => {
const currentVault = requireVault();
if (!currentVault) return;

inputPalette.open({
steps: [
	{
		mode: 'text',
		label: 'Capture text',
		placeholder: "What's on your mind?",
		required: true
	},
	{
		mode: 'text',
		label: 'Title (optional)',
		placeholder: 'Auto-generated if empty'
	}
],
onComplete: async ([content, title]) => {
	if (!content?.trim()) return;

	const created = await capture(currentVault, content.trim(), title?.trim() || undefined);
	await openCreated(created.path, onNavigate);
},
draft: { key: `capture:${currentVault}`, failure: 'Failed to capture note.' }
});
}
},
{
id: 'create-folder-note',
label: 'Create Folder Note',
category: 'Notes',
execute: () => {
const currentVault = requireVault();
if (!currentVault) return;

const folders = listFolderPickerItems(vaultStore.tree);
if (folders.length === 0) {
toastStore.add('No folders available.', 'warning');
return;
}

inputPalette.open({
steps: [
	{
		mode: 'list',
		label: 'Choose a folder',
		items: folders,
		placeholder: 'Search folders...'
	}
],
onComplete: async ([folderPath]) => {
	if (!folderPath) return;

	try {
		const result = await createOrOpenFolderNote({
			vault: currentVault,
			folderPath,
			notes: vaultStore.notes,
			createNote
		});
		if (!result.created) {
			toastStore.add('Folder note already exists.', 'success');
		}
		await reloadAndNavigate(result.path, onNavigate);
	} catch (cause) {
		notifyError('Failed to create folder note.', cause);
	}
}
});
}
},
{
id: 'copy-as-html',
label: 'Copy as HTML',
category: 'Notes',
execute: async () => {
	const currentVault = requireVault();
	if (!currentVault) return;
	if (!tabStore.selectedPath) {
		toastStore.add('Select a note first.', 'warning');
		return;
	}

	try {
		const path = tabStore.selectedPath;
		const isSaved = await isSavedNow(path, () => noteTexts.hasUnsaved(currentVault, (it) => it === path));
		const copy = await getNoteCopy(currentVault, path);
		const html = noteDocument(copy.html);
		await navigator.clipboard.write([
			new ClipboardItem({
				'text/html': new Blob([html], { type: 'text/html' }),
				'text/plain': new Blob([copy.markdown], { type: 'text/plain' })
			})
		]);
		if (isSaved) toastStore.add('Copied note as HTML.', 'success');
		else toastStore.add('Copied the last saved text of the note. It has changes that could not be saved.', 'warning');
	} catch (cause) {
		notifyError('Failed to copy as HTML.', cause);
	}
}
},
{
id: 'archive-current',
label: 'Archive Current Note',
category: 'Notes',
shortcut: '⌘⇧A',
execute: async () => {
const currentVault = requireVault();
if (!currentVault) return;
if (!tabStore.selectedPath) {
toastStore.add('Select a note to archive.', 'warning');
return;
}

try {
const path = tabStore.selectedPath;
await renameWhenSaved({
	isMoved: (candidate) => candidate === path,
	hasUnsaved: (isMoved) => noteTexts.hasUnsaved(currentVault, isMoved),
	rename: () => routeApply(currentVault, [path]),
	open: ({ results }) => {
		const to = results[0]?.to;
		if (!to) return;
		// The list may take long, or never come. The editor corrects the title.
		vaultStore.notes = vaultStore.notes.map((note) => (note.path === path ? { ...note, path: to } : note));
		onNavigate(to);
	}
});
await vaultStore.loadNotes();
} catch (cause) {
notifyError(
	cause instanceof NotSavedError ? cause.message : 'Failed to archive the current note.',
	cause
);
}
}
},
{
id: 'open-daily',
label: "Open Today's Daily Note",
category: 'Navigation',
shortcut: '⌘D',
execute: async () => {
const currentVault = requireVault();
if (!currentVault) return;

try {
const daily = await ensureDaily(currentVault);
await reloadAndNavigate(daily.path, onNavigate);
} catch (cause) {
notifyError('Failed to open today\'s daily note.', cause);
}
}
},
{
id: 'new-from-template',
label: 'New Note from Template',
category: 'Templates',
execute: async () => {
const currentVault = requireVault();
if (!currentVault) return;

try {
const templates = await listTemplates(currentVault);
if (templates.length === 0) {
toastStore.add('No templates available.', 'warning');
return;
}

inputPalette.open({
steps: [
{
	mode: 'list',
	label: 'Choose a template',
	items: templates.map((template) => ({
		id: template.name,
		label: template.name,
		description: template.description
	})),
	placeholder: 'Search templates...'
}
],
onComplete: async ([selectedName]) => {
if (!selectedName) return;

const template = templates.find((candidate) => candidate.name === selectedName);
if (!template) return;

if (template.prompts.length > 0) {
	const steps = await buildPromptSteps(template.prompts, (field) =>
		suggestFieldValues(currentVault, field)
	);

	inputPalette.open({
		steps,
		onComplete: async (promptValues) => {
			const values: Record<string, string> = {};
			template.prompts.forEach((prompt, index) => {
				const value = promptValues[index]?.trim();
				if (value) {
					values[prompt.name] = value;
				}
			});

			const created = await instantiateTemplate(currentVault, template.name, values);
			await openCreated(created.path, onNavigate);
		},
		draft: {
			key: `template:${currentVault}:${template.name}`,
			failure: 'Failed to create note from template.'
		}
	});
	return;
}

try {
	const created = await instantiateTemplate(currentVault, template.name, {});
	await reloadAndNavigate(created.path, onNavigate);
} catch (cause) {
	notifyError('Failed to create note from template.', cause);
}
}
});
} catch (cause) {
notifyError('Failed to create note from template.', cause);
}
}
},
{
id: 'focus-search',
label: 'Search Notes',
category: 'Navigation',
shortcut: '⌘O',
execute: () => {
// Handled by hotkey — opens unified palette in file mode
}
},
{
id: 'reload-vault',
label: 'Reload Vault',
category: 'Vault',
execute: async () => {
const currentVault = requireVault();
if (!currentVault) return;

try {
await vaultStore.loadNotes();
} catch (cause) {
notifyError('Failed to reload the vault.', cause);
}
}
},
{
id: 'toggle-view',
label: 'Toggle View Mode',
category: 'Navigation',
shortcut: '⌘E',
execute: () => {
tabStore.toggleViewMode();
}
},
{
id: 'change-theme',
label: 'Change Theme',
category: 'Appearance',
execute: () => {
// Handled by the unified palette theme picker mode.
}
},
{
id: 'open-settings',
label: 'Settings',
category: 'Settings',
shortcut: '⌘,',
execute: () => {
void goto(`${base}/settings?vault=${encodeURIComponent(vault)}`);
}
},
...INLINE_COMMANDS.map(
(cmd): Command => ({
id: `ai-${cmd.id}`,
label: cmd.label,
category: 'AI',
execute: () => runInlineEditorCommand(cmd.id)
})
)
];
}
