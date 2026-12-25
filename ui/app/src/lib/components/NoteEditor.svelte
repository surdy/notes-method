<script lang="ts">
import { Compartment, EditorState } from '@codemirror/state';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
import {
EditorView,
drawSelection,
dropCursor,
highlightActiveLine,
keymap
} from '@codemirror/view';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete';
import { bracketMatching, defaultHighlightStyle, indentOnInput, syntaxHighlighting } from '@codemirror/language';
import { languages } from '@codemirror/language-data';
import { highlightSelectionMatches, searchKeymap } from '@codemirror/search';
import { onMount, tick, untrack } from 'svelte';
import {
ApiError,
createNote,
getNote,
toggleTaskStatus,
type NoteDetail,
type TaskMutationStatus
} from '$lib/api';
import { classifyError } from '$lib/api/error-classify';
import ErrorBanner from '$lib/components/ErrorBanner.svelte';
import { countWords, editorStatus, getCursorPosition } from '$lib/editor-status.svelte';
import { registerOpenEditor } from '$lib/open-editor';
import { createExternalChangeDedup } from '$lib/editor/external-change-dedup';
import { findActiveHeadingIndex, parseHeadings } from '$lib/editor/headings';
import { createLineNumberExtensions } from '$lib/editor/line-numbers';
import { createLivePreviewExtension } from '$lib/editor/live-preview';
import { createPasteUrlExtension } from '$lib/editor/paste-url';
import { createTableEditorExtension } from '$lib/editor/table-editor';
import {
	duplicateH1HideExtension,
	setDuplicateH1TitleEffect
} from '$lib/editor/duplicate-h1-extension';
import { activeEditorStore } from '$lib/editor/active-editor.svelte';
import EditorContextMenu from '$lib/components/agent/EditorContextMenu.svelte';
import WikilinkResolvePopup from '$lib/components/WikilinkResolvePopup.svelte';
import { createOFMDecorations, type UnresolvedWikilink } from '$lib/editor/ofm-decorations';
import { splitWikilinkTarget } from '$lib/editor/wikilink-resolver';
import { toastStore } from '$lib/toast-store.svelte';
import { createSqlBlockPlugin, refreshSqlBlockResults } from '$lib/editor/sql-blocks';
import { headingHighlightOverride, notesmithTheme } from '$lib/editor/theme';
import { displayTitleFor } from '$lib/display-title';
import TitleHeader from '$lib/components/TitleHeader.svelte';
import WorkspaceStart from '$lib/components/WorkspaceStart.svelte';
import { headingStore } from '$lib/heading-store.svelte';
import { shouldLoadSelectedNote } from '$lib/note-loading';
import { noteSource } from '$lib/note-source';
import { noteTexts, type NoteText } from '$lib/note-text';
import { isDashboardNote } from '$lib/right-rail';
import { saveQueue } from '$lib/save-queue';
import { gitCheckpoint } from '$lib/git-checkpoint.svelte';
import { settingsStore } from '$lib/settings.svelte';
import { clearApiError, reportApiError } from '$lib/stores/api-errors.svelte';
import { tabStore } from '$lib/tab-store.svelte';
import { vaultStore } from '$lib/stores.svelte';

const TASK_LINE_RE = /^\s*[-*+]\s+\[[ xX/\-bwhBWH]\]/;
const WORD_COUNT_DEBOUNCE_MS = 150;
type EditorErrorState = {
cause: unknown;
endpointHint: 'note-detail' | 'save-note' | 'toggle-task';
onAction?: () => void;
};

let { onOpenQuickSwitcher }: { onOpenQuickSwitcher?: () => void } = $props();

let editorContainer = $state<HTMLDivElement | undefined>();
let contextMenu = $state<{ x: number; y: number } | null>(null);
let wikilinkPopup = $state<UnresolvedWikilink | null>(null);
let view: EditorView | null = null;
let currentPath: string | null = null;
let loadingPath = $state<string | null>(null);
let activeLoadToken: symbol | null = null;
let currentTaskHashes = new Map<string, string>();
let loading = $state(false);
let error = $state<EditorErrorState | null>(null);
// `hash` is the version on the disk, if it is known.
let conflictBanner = $state<{ show: boolean; path: string; hash?: string } | null>(null);
let dirty = $state(false);
let saveError = $state<EditorErrorState | null>(null);
let currentFrontmatter = $state<Record<string, unknown> | null>(null);
const externalChangeDedup = createExternalChangeDedup(() => openNote?.hash ?? null);
let headingTimer: number | null = null;
let wordCountTimer: number | null = null;
let loadBanner = $derived(error ? classifyError(error.cause, error.endpointHint) : null);
let saveBanner = $derived(saveError ? classifyError(saveError.cause, saveError.endpointHint) : null);

const livePreviewCompartment = new Compartment();
const lineNumbersCompartment = new Compartment();
const readOnlyCompartment = new Compartment();

function showLineNumbers(): boolean {
	return settingsStore.draftConfig?.editor.show_line_numbers ?? true;
}

function isOfOthers({ kind }: ReturnType<typeof externalChangeDedup.handle>): boolean {
	return kind === 'reload' || kind === 'conflict';
}

function drainOutcomes(outcomes: ReturnType<typeof externalChangeDedup.recordSavedHash>) {
	// Once for all of them: the first look can already replace the open note.
	if (outcomes.some(isOfOthers)) void lookAtDisk();
}

let looks = 0;

/**
 * After a change that may be of others. `hash` is its version, if known. Only the disk can tell
 * whether it is a text of our own, or not there any more.
 */
async function lookAtDisk(hash?: string) {
	const note = openNote;
	if (!note) return;
	const look = (looks += 1);
	const isOver = () => note !== openNote || look !== looks;
	let theirs: string | null;
	try {
		theirs = await note.changeByOthers();
	} catch (cause) {
		if (isOver()) return;
		if (note.isUnsaved()) conflictBanner = { show: true, path: note.path, hash };
		else setSaveError(cause, 'note-detail', () => void lookAtDisk(hash));
		return;
	}
	if (isOver()) return;
	if (theirs === null) {
		externalChangeDedup.rememberHash(note.hash);
		conflictBanner = null;
		dirty = note.isUnsaved();
		tabStore.markDirty(note.path, dirty);
		// `onError` tells about a failure.
		if (dirty) flushSave().catch(() => {});
		else clearSaveError();
	} else if (note.isUnsaved()) {
		conflictBanner = { show: true, path: note.path, hash: theirs };
	} else {
		void loadNote(note.path);
	}
}

function setEditorError(
	cause: unknown,
	endpointHint: EditorErrorState['endpointHint'],
	onAction?: () => void
) {
	error = { cause, endpointHint, onAction };
	reportApiError(cause, endpointHint);
}

function setSaveError(
	cause: unknown,
	endpointHint: EditorErrorState['endpointHint'],
	onAction?: () => void
) {
	saveError = { cause, endpointHint, onAction };
	reportApiError(cause, endpointHint);
}

function clearEditorError() {
	error = null;
	clearApiError();
}

function clearSaveError() {
	saveError = null;
	clearApiError();
}

async function retryCurrentSave() {
	if (!view || !openNote) {
		await saveQueue.retryAll();
		return;
	}

	await openNote.flush(view.state.doc.toString());
}

function handleLoadErrorAction() {
	if (loadBanner?.action?.type === 'update') {
		window.location.reload();
		return;
	}

	void error?.onAction?.();
}

function handleSaveErrorAction() {
	if (saveBanner?.action?.type === 'update') {
		window.location.reload();
		return;
	}

	void saveError?.onAction?.();
}

// What is open since the last load. A save can end when it is no longer that, and then its hash
// and its failure belong to a note that is closed.
let openNote: NoteText | null = null;

function openNoteText(vault: string, path: string, hash: string, id?: string): NoteText {
	const ifOpen = (tell: () => void) => {
		if (note === openNote) tell();
	};
	const markSaved = () => {
		if (vault === vaultStore.currentVault && (note === openNote || currentPath !== path)) {
			tabStore.markDirty(path, note.isUnsaved());
		}
	};
	const saved = (hash: string) => {
		markSaved();
		ifOpen(() => {
			dirty = note.isUnsaved();
			drainOutcomes(externalChangeDedup.recordSavedHash(hash, dirty));
			// It can be about our own text, or over. But a later change by others stays.
			if (conflictBanner) void lookAtDisk(conflictBanner.hash);
		});
	};
	const note: NoteText = noteTexts.openNote(
		vault,
		path,
		hash,
		{
			onSaving: () =>
				ifOpen(() => {
					externalChangeDedup.beginSave();
					clearSaveError();
				}),
			onSaved: (hash) => {
				gitCheckpoint.notifySaved();
				ifOpen(clearSaveError);
				saved(hash);
			},
			onError: (cause) => ifOpen(() => showFailure(cause, path)),
			onSentLater: saved,
			onLaterError: () => ifOpen(() => drainOutcomes(externalChangeDedup.cancelSave())),
			onGivenUp: (cause) => {
				markSaved();
				ifOpen(() => {
					dirty = true;
					showFailure(cause, path);
				});
			}
		},
		id
	);
	return note;
}

function showFailure(cause: unknown, path: string) {
	const outcomes = externalChangeDedup.cancelSave();
	if (cause instanceof ApiError && cause.status === 409) {
		conflictBanner = { show: true, path, hash: conflictBanner?.hash };
		return;
	}
	drainOutcomes(outcomes);
	setSaveError(cause, 'save-note', () => void retryCurrentSave().catch(() => {}));
	console.error('Auto-save failed', cause);
}

/** Whatever takes the open note from the screen comes through here first. */
function leaveNote() {
	void openNote?.leave();
	openNote = null;
	currentPath = null;
	dirty = false;
	conflictBanner = null;
	saveError = null;
	externalChangeDedup.reset();
	destroyEditor();
}

gitCheckpoint.registerFlush(async () => {
	await flushSave();
});

function destroyEditor() {
clearHeadingTimer();
clearWordCountTimer();
headingStore.clear();
editorStatus.clear();
if (view) {
activeEditorStore.unregister(view);
view.dom.removeEventListener('contextmenu', handleContextMenu);
view.destroy();
view = null;
}
}

function clearHeadingTimer() {
if (headingTimer) {
	clearTimeout(headingTimer);
	headingTimer = null;
}
}

function clearWordCountTimer() {
if (wordCountTimer) {
	clearTimeout(wordCountTimer);
	wordCountTimer = null;
}
}

function updateEditorCursorStatus(state: EditorState, wordCount = editorStatus.wordCount): void {
const { line, col } = getCursorPosition(state.doc, state.selection.main.head);
editorStatus.update(line, col, wordCount);
}

function updateEditorWordCount(state: EditorState): void {
updateEditorCursorStatus(state, countWords(state.doc.toString()));
}

function scheduleWordCountUpdate(): void {
clearWordCountTimer();
wordCountTimer = window.setTimeout(() => {
	wordCountTimer = null;
	if (!view) {
		return;
	}

	updateEditorWordCount(view.state);
}, WORD_COUNT_DEBOUNCE_MS);
}

function updateHeadings(doc: string): void {
const headings = parseHeadings(doc);
headingStore.update(headings);
}

function updateActiveHeading(cursorPos: number): void {
headingStore.setActive(findActiveHeadingIndex(headingStore.headings, cursorPos));
}

function setDashboardMode(enabled: boolean) {
editorContainer?.classList.toggle('dashboard-mode', enabled);
}

function buildTaskHashes(note: NoteDetail): Map<string, string> {
const hashes = new Map<string, string>();
const tasks = note.tasks ?? [];
let taskIndex = 0;
for (const line of note.body.split(/\r?\n/)) {
if (!TASK_LINE_RE.test(line)) {
continue;
}
const hash = tasks[taskIndex]?.content_hash;
if (hash) {
hashes.set(line, hash);
}
taskIndex += 1;
}
return hashes;
}

function createEditor(note: NoteDetail) {
destroyEditor();

if (!editorContainer) {
return;
}

currentTaskHashes = buildTaskHashes(note);
const documentText = noteSource(note);
const state = EditorState.create({
doc: documentText,
extensions: [
readOnlyCompartment.of([]),
lineNumbersCompartment.of(createLineNumberExtensions(showLineNumbers())),
highlightActiveLine(),
drawSelection(),
dropCursor(),
indentOnInput(),
bracketMatching(),
closeBrackets(),
highlightSelectionMatches(),
history(),
EditorView.lineWrapping,
EditorView.contentAttributes.of({ spellcheck: 'false' }),
createTableEditorExtension(() => tabStore.activeViewMode === 'source'),
createPasteUrlExtension(
	() => settingsStore.draftConfig?.editor.paste_url_image_whitelist ?? ''
),
keymap.of([
...closeBracketsKeymap,
...defaultKeymap,
...searchKeymap,
...historyKeymap,
indentWithTab,
{
key: 'Mod-s',
run: () => {
if (view) {
void openNote?.flush(view.state.doc.toString()).catch(() => {});
}
return true;
}
}
]),
markdown({ base: markdownLanguage, codeLanguages: languages }),
syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
headingHighlightOverride,
notesmithTheme,
createSqlBlockPlugin(() => vaultStore.currentVault),
createOFMDecorations({
notes: () => vaultStore.notes,
taskHashes: () => currentTaskHashes,
onNavigate: (path) => tabStore.selectNote(path),
onTaskToggle: handleTaskToggle,
onUnresolvedWikilink: (info) => {
	wikilinkPopup = info;
}
}),
duplicateH1HideExtension(),
livePreviewCompartment.of(
	tabStore.activeViewMode === 'live-preview' ? createLivePreviewExtension() : []
),
EditorView.updateListener.of((update) => {
	if (update.selectionSet || update.docChanged) {
		updateEditorCursorStatus(update.state);
		updateActiveHeading(update.state.selection.main.head);
	}
	if (update.docChanged) {
		dirty = true;
		saveError = null;
		if (currentPath) {
			tabStore.markDirty(currentPath, true);
		}
		gitCheckpoint.activity();
		openNote?.changed(update.state.doc.toString());
		scheduleWordCountUpdate();
		clearHeadingTimer();
		headingTimer = window.setTimeout(() => {
			updateHeadings(update.state.doc.toString());
			updateActiveHeading(update.state.selection.main.head);
			headingTimer = null;
		}, 300);
	}
})
]
});

view = new EditorView({ state, parent: editorContainer });
view.dom.addEventListener('contextmenu', handleContextMenu);
activeEditorStore.register(view);
syncDuplicateH1Title();
updateEditorWordCount(state);
updateHeadings(documentText);
updateActiveHeading(state.selection.main.head);
}

function syncDuplicateH1Title() {
	if (!view) return;
	const enabled = settingsStore.draftConfig?.editor.hide_duplicate_h1 ?? true;
	const path = tabStore.selectedPath ?? currentPath ?? '';
	const title =
		enabled && path
			? displayTitleFor({ path, frontmatter: currentFrontmatter })
			: null;
	view.dispatch({ effects: setDuplicateH1TitleEffect.of(title) });
}

/**
 * Shows a note. One that is open stays on the screen until it is read again, and also if that
 * fails. `discard` is for changes that the user does not want any more.
 */
async function loadNote(path: string, discard = false) {
const token = Symbol(path);
const vault = vaultStore.currentVault;
const opened = openNote?.path === path && openNote.vault === vault ? openNote : null;
activeLoadToken = token;
loadingPath = path;
clearApiError();
if (opened) {
	saveError = null;
	if (discard) setReadOnly(true);
} else {
	leaveNote();
	loading = true;
	error = null;
	currentFrontmatter = null;
	currentTaskHashes = new Map();
	setDashboardMode(false);
}

try {
if (!opened) await noteTexts.settled(vault, (candidate) => candidate === path);
const note = await getNote(vault, path);
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
if (opened) {
	if (discard) {
		opened.discard();
	} else if (opened.isUnsaved()) {
		// Typed meanwhile.
		void lookAtDisk(note.hash);
		return;
	}
	leaveNote();
}

currentPath = path;
currentFrontmatter = note.frontmatter ?? null;
currentTaskHashes = buildTaskHashes(note);
loading = false;
await tick();
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
const kept = await noteTexts.takeBack(vault, path, note);
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
openNote = openNoteText(vault, path, note.hash, kept?.id);
setDashboardMode(isDashboardNote(note.frontmatter));
createEditor(note);
tabStore.markDirty(path, false);
if (kept && view) {
	// As a change, so that undo leads to what is saved.
	view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: kept.text } });
	openNote.keep();
}
} catch (cause) {
if (activeLoadToken !== token) {
return;
}
	if (opened && opened === openNote) {
		setReadOnly(false);
		setSaveError(cause, 'note-detail', () => void loadNote(path, discard));
	} else {
		setEditorError(cause, 'note-detail', () => void loadNote(path));
	}
loading = false;
} finally {
if (activeLoadToken === token) {
loadingPath = null;
activeLoadToken = null;
}
}
}

async function handleTaskToggle(taskHash: string, status: TaskMutationStatus) {
const note = openNote;
if (!note) {
return;
}

// The note is loaded again afterwards, so nobody may type meanwhile.
setReadOnly(true);
try {
try {
await flushSave();
} catch {
return;
}
if (note !== openNote) {
return;
}
const response = await toggleTaskStatus(note.vault, note.path, taskHash, status);
if (note !== openNote) {
return;
}
// Remember the hash the server just wrote so the watcher's NoteUpdated
// echo for this toggle is suppressed when it arrives.
// The open text is still that of before, so it must not count as made from this version.
externalChangeDedup.rememberHash(response.hash);
await loadNote(note.path);
} catch (cause) {
	setSaveError(cause, 'toggle-task', () => void handleTaskToggle(taskHash, status));
console.error('Failed to toggle task', cause);
} finally {
setReadOnly(false);
}
}

function setReadOnly(readOnly: boolean) {
	view?.dispatch({
		effects: readOnlyCompartment.reconfigure(EditorState.readOnly.of(readOnly))
	});
}

export function handleExternalChange(changedPath: string, changedHash?: string) {
if (changedPath !== currentPath) {
return;
}
const outcome = externalChangeDedup.handle({ path: changedPath, hash: changedHash }, dirty);
if (isOfOthers(outcome)) void lookAtDisk(changedHash);
}

export function refreshSqlBlocks() {
if (!view) {
	return;
}

view.dispatch({ effects: refreshSqlBlockResults.of(Date.now()) });
}

export async function flushSave() {
if (openNote?.isUnsaved()) {
	await openNote.flush();
}
}

async function handleReload() {
const path = currentPath;
if (!path) {
return;
}
await loadNote(path, true);
}

async function handleKeepMine() {
const note = openNote;
if (!note) {
return;
}
try {
	// Replaces the version that the user was told about, and not what comes after it.
	const hash = conflictBanner?.hash ?? (await getNote(note.vault, note.path)).hash;
	if (note !== openNote) {
		return;
	}
	note.replace(hash);
	conflictBanner = null;
	// `onError` tells about a failure.
	flushSave().catch(() => {});
} catch (cause) {
	setSaveError(cause, 'save-note', () => void handleKeepMine());
}
}

function handleScrollTo(event: CustomEvent<{ from: number }>) {
	if (!view) {
		return;
	}

	const { from } = event.detail;
	view.dispatch({
		selection: { anchor: from },
		scrollIntoView: true,
		effects: EditorView.scrollIntoView(from, { y: 'start' })
	});
}

$effect(() => {
const path = tabStore.selectedPath;
const vault = vaultStore.currentVault;
untrack(() => {
	if (
	path &&
	((openNote && vault && openNote.vault !== vault) ||
	shouldLoadSelectedNote({
		selectedPath: path,
		currentPath,
		loadingPath
	}))
	) {
	void loadNote(path);
	return;
	}

	if (!path) {
	leaveNote();
	currentTaskHashes = new Map();
	loading = false;
	loadingPath = null;
	activeLoadToken = null;
	error = null;
	setDashboardMode(false);
	}
});
});

$effect(() => {
const mode = tabStore.activeViewMode;
untrack(() => {
	if (!view) return;
	view.dispatch({
		effects: livePreviewCompartment.reconfigure(
			mode === 'live-preview' ? createLivePreviewExtension() : []
		)
	});
});
});

$effect(() => {
const enabled = showLineNumbers();
untrack(() => {
	if (!view) return;
	view.dispatch({
		effects: lineNumbersCompartment.reconfigure(createLineNumberExtensions(enabled))
	});
});
});

$effect(() => {
	// Re-dispatch the duplicate-H1 hide title when the toggle or
	// frontmatter `title:` changes for the active note.
	void settingsStore.draftConfig?.editor.hide_duplicate_h1;
	void currentFrontmatter;
	void tabStore.selectedPath;
	untrack(() => {
		syncDuplicateH1Title();
	});
});

onMount(() => {
	const scrollListener: EventListener = (event) =>
		handleScrollTo(event as CustomEvent<{ from: number }>);
	window.addEventListener('notesmith:scroll-to', scrollListener);

const unregister = registerOpenEditor({
	path: () => currentPath,
	save: flushSave,
	setReadOnly,
	changedElsewhere: (vault, path) => {
		if (vault === openNote?.vault) handleExternalChange(path);
	}
});

return () => {
	unregister();
	window.removeEventListener('notesmith:scroll-to', scrollListener);
activeLoadToken = null;
gitCheckpoint.registerFlush(null);
leaveNote();
};
});

// Right-click on a non-empty selection opens the inline AI command menu
// (issue 195). With no selection we let the native context menu through.
function handleContextMenu(event: MouseEvent) {
	const sel = view?.state.selection.main;
	if (!view || !sel || sel.empty) {
		contextMenu = null;
		return;
	}
	event.preventDefault();
	contextMenu = { x: event.clientX, y: event.clientY };
}

// Create a note for a clicked dead wikilink, then open it (UX review:
// "Link navigation should help create and disambiguate").
async function createNoteFromWikilink(target: string) {
	wikilinkPopup = null;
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

{#if contextMenu}
<EditorContextMenu x={contextMenu.x} y={contextMenu.y} onClose={() => (contextMenu = null)} />
{/if}

{#if wikilinkPopup}
<WikilinkResolvePopup
	target={wikilinkPopup.target}
	candidates={wikilinkPopup.candidates}
	x={wikilinkPopup.x}
	y={wikilinkPopup.y}
	onNavigate={(path) => {
		wikilinkPopup = null;
		tabStore.selectNote(path);
	}}
	onCreate={() => createNoteFromWikilink(wikilinkPopup?.target ?? '')}
	onClose={() => (wikilinkPopup = null)}
/>
{/if}

<div class="note-editor">
{#if !tabStore.selectedPath}
<WorkspaceStart {onOpenQuickSwitcher} />
{:else if loading}
<div class="loading">Loading...</div>
{:else if error}
<ErrorBanner
error={loadBanner}
onAction={handleLoadErrorAction}
onDismiss={clearEditorError}
/>
{:else}
{#if conflictBanner?.show}
<div class="conflict-banner">
<span>⚠️ This file has changed on disk.</span>
<div class="conflict-actions">
<button type="button" onclick={handleReload}>Reload</button>
<button type="button" onclick={handleKeepMine}>Keep mine</button>
</div>
</div>
{/if}
{#if saveError}
<ErrorBanner
error={saveBanner}
onAction={handleSaveErrorAction}
onDismiss={clearSaveError}
/>
{/if}
<TitleHeader path={tabStore.selectedPath ?? ''} frontmatter={currentFrontmatter} variant="editor" />
<div class="editor-container" bind:this={editorContainer}></div>
{/if}
</div>

<style>
.note-editor {
flex: 1;
min-height: 0;
display: flex;
flex-direction: column;
background: var(--editor-bg);
color: var(--text-default);
}

.editor-container {
flex: 1;
min-height: 0;
}

:global(.editor-container.dashboard-mode .cm-content) {
padding-top: 10px;
padding-bottom: 10px;
}

:global(.editor-container.dashboard-mode .cm-line) {
padding-left: 12px;
padding-right: 12px;
}

:global(.editor-container.dashboard-mode .cm-sql-result) {
margin-top: 6px;
margin-bottom: 10px;
}

.loading {
flex: 1;
display: flex;
align-items: center;
justify-content: center;
padding: 24px 32px;
}

.conflict-banner {
display: flex;
align-items: center;
justify-content: space-between;
gap: 12px;
padding: 10px 16px;
border-bottom: 1px solid var(--border-default);
background: var(--warning-bg-soft);
}

.conflict-actions {
display: flex;
gap: 8px;
}

button {
padding: 6px 10px;
border: 1px solid var(--border-strong);
border-radius: 6px;
background: var(--bg-panel);
color: inherit;
cursor: pointer;
}

button:hover {
background: var(--bg-active);
}
</style>
