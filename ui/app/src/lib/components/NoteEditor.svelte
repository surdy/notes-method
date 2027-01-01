<script lang="ts">
import { Compartment, EditorState, type Text } from '@codemirror/state';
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
createNote,
getLinesBelow,
getNote,
toggleTaskStatus,
type NoteDetail,
type NotePlace,
type TaskMutationStatus
} from '$lib/api';
import { classifyError, isNoteGone } from '$lib/api/error-classify';
import ErrorBanner from '$lib/components/ErrorBanner.svelte';
import { countWords, editorStatus, getCursorPosition } from '$lib/editor-status.svelte';
import { registerOpenEditor } from '$lib/open-editor';
import { DiskChanges, type DiskNotice } from '$lib/editor/disk-changes';
import { fileText, openFile, replaceFile } from '$lib/editor/file-text';
import { followLine, followText, type TextPlace } from '$lib/editor/follow-line';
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
import { createOFMDecorations, refreshTaskBoxes, type UnresolvedWikilink } from '$lib/editor/ofm-decorations';
import { buildTaskGroups, buildTaskHashes } from '$lib/editor/task-hashes';
import { splitWikilinkTarget } from '$lib/editor/wikilink-resolver';
import { daemonHasNewPage, wantsNewPage } from '$lib/new-page';
import { toastStore } from '$lib/toast-store.svelte';
import { createSqlBlockPlugin, refreshSqlBlockResults } from '$lib/editor/sql-blocks';
import { headingHighlightOverride, notesmithTheme } from '$lib/editor/theme';
import { displayTitleFor } from '$lib/display-title';
import TitleHeader from '$lib/components/TitleHeader.svelte';
import WorkspaceStart from '$lib/components/WorkspaceStart.svelte';
import { headingStore } from '$lib/heading-store.svelte';
import { shouldLoadSelectedNote } from '$lib/note-loading';
import { lineBefore, linesAsHere, noteSource } from '$lib/note-source';
import type { KeptText } from '$lib/kept-texts';
import { noteTexts, type NoteText } from '$lib/note-text';
import { isDashboardNote } from '$lib/right-rail';
import { saveQueue } from '$lib/save-queue';
import { gitCheckpoint } from '$lib/git-checkpoint.svelte';
import { settingsStore } from '$lib/settings.svelte';
import { clearApiError, reportApiError } from '$lib/stores/api-errors.svelte';
import { tabStore } from '$lib/tab-store.svelte';
import { vaultStore } from '$lib/stores.svelte';

const WORD_COUNT_DEBOUNCE_MS = 150;
type EditorErrorState = {
cause: unknown;
endpointHint: 'note-detail' | 'note-check' | 'save-note' | 'toggle-task';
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
let currentTaskGroups: ReturnType<typeof buildTaskGroups> = new Map();
const hasNewBoxes = wantsNewPage();
/** How often the settings of the vault have changed, which say what the statuses mean. */
let configChanges = 0;
let loading = $state(false);
let error = $state<EditorErrorState | null>(null);
let diskNotice = $state<DiskNotice | null>(null);
let dirty = $state(false);
let saveError = $state<EditorErrorState | null>(null);
let currentFrontmatter = $state<Record<string, unknown> | null>(null);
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

const diskChanges = new DiskChanges<NoteText>({
	note: () => openNote,
	show: (notice) => {
		diskNotice = notice;
		if (notice?.kind === 'gone') clearSaveError();
	},
	upToDate: (note) => {
		dirty = note.isUnsaved();
		tabStore.markDirty(note.path, dirty);
		if (!dirty) clearSaveError();
	},
	load: (note, discard) => loadNote(note.path, discard),
	stopLoad: () => {
		activeLoadToken = null;
		loadingPath = null;
	},
	lock: applyLock,
	failed: (cause, again) => setSaveError(cause, 'note-check', again),
	currentHash: async (note) => (await getNote(note.vault, note.path)).hash
});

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
	if (openNote && isNoteGone(cause)) {
		diskChanges.gone();
		return;
	}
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

	await openNote.flush(fileText(view.state));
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

function openNoteText(vault: string, path: string, hash: string, from?: KeptText): NoteText {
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
			diskChanges.saved(hash);
		});
	};
	const note: NoteText = noteTexts.openNote(
		vault,
		path,
		hash,
		{
			onSaving: () =>
				ifOpen(() => {
					diskChanges.saving();
					clearSaveError();
				}),
			onSaved: (hash) => {
				gitCheckpoint.notifySaved();
				ifOpen(clearSaveError);
				saved(hash);
			},
			onError: (cause) => ifOpen(() => showFailure(cause)),
			onSentLater: saved,
			onLaterError: () => ifOpen(() => void diskChanges.saveFailed(null)),
			onGivenUp: (cause) => {
				markSaved();
				ifOpen(() => {
					dirty = true;
					showFailure(cause);
				});
			}
		},
		from
	);
	return note;
}

function showFailure(cause: unknown) {
	if (diskChanges.saveFailed(cause)) return;
	setSaveError(cause, 'save-note', () => void retryCurrentSave().catch(() => {}));
	console.error('Auto-save failed', cause);
}

/** Whatever takes the open note from the screen comes through here first. */
function leaveNote() {
	void openNote?.leave();
	openNote = null;
	currentPath = null;
	dirty = false;
	saveError = null;
	diskChanges.reset();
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

function createEditor(note: NoteDetail) {
destroyEditor();

if (!editorContainer) {
return;
}

currentTaskHashes = buildTaskHashes(note);
currentTaskGroups = buildTaskGroups(note);
const file = openFile(noteSource(note));
const state = EditorState.create({
doc: file.doc,
extensions: [
file.extension,
readOnlyCompartment.of(EditorState.readOnly.of(isLocked())),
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
void openNote?.flush(fileText(view.state)).catch(() => {});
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
path: () => currentPath,
taskHashes: () => currentTaskHashes,
taskGroups: hasNewBoxes ? () => currentTaskGroups : undefined,
onNavigate: (path, at, link) => {
	pressed = link;
	tabStore.selectNote(path, at);
},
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
	if (update.docChanged || (!update.startState.selection.eq(update.state.selection) && !isOfPress(update.state))) moved();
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
		openNote?.changed(fileText(update.state));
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
pressed = null;
view.dom.addEventListener('contextmenu', handleContextMenu);
for (const event of ['wheel', 'pointerdown']) view.dom.addEventListener(event, moved, { capture: true, passive: true });
view.dom.addEventListener('keydown', () => (pressed = null), { capture: true });
activeEditorStore.register(view);
syncDuplicateH1Title();
updateEditorWordCount(state);
updateHeadings(state.doc.toString());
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
 * fails. For that one use `diskChanges.reload`, so that a later change is not missed.
 */
async function loadNote(path: string, discard = false) {
const token = Symbol(path);
const vault = vaultStore.currentVault;
const opened = openNote?.path === path && openNote.vault === vault ? openNote : null;
const at = tabStore.takePlace(path);
const openedHash = opened?.hash;
activeLoadToken = token;
loadingPath = path;
clearApiError();
if (opened) {
	saveError = null;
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
const configBefore = configChanges;
const note = await getNote(vault, path);
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
if (opened) {
	if (discard) {
		opened.discard();
	} else if (opened.isUnsaved() || opened.hash !== openedHash) {
		// Typed meanwhile, and maybe saved. So this answer can be the older one.
		void diskChanges.look();
		return;
	}
	leaveNote();
}

currentPath = path;
currentFrontmatter = note.frontmatter ?? null;
currentTaskHashes = buildTaskHashes(note);
currentTaskGroups = buildTaskGroups(note);
loading = false;
await tick();
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
const kept = await noteTexts.takeBack(vault, path, note);
if (activeLoadToken !== token || tabStore.selectedPath !== path || vaultStore.currentVault !== vault) {
return;
}
openNote = openNoteText(vault, path, note.hash, kept ?? undefined);
setDashboardMode(isDashboardNote(note.frontmatter));
createEditor(note);
if (configChanges !== configBefore) void refreshTaskGroups();
tabStore.markDirty(path, false);
tabStore.noteRead(path, note.frontmatter ?? null);
const saved = view?.state.doc;
if (kept && view) {
	// As a change, so that undo leads to what is saved.
	view.dispatch(replaceFile(view.state, kept.text, kept.isExact ?? false));
	openNote.keep();
}
diskChanges.opened();
// Another one can have come while the note was loaded.
const last = tabStore.takePlace(path) ?? at;
if (last !== null && saved) void goToPlace(last, saved);
} catch (cause) {
if (activeLoadToken !== token) {
return;
}
	if (opened && opened === openNote) {
		diskChanges.notLoaded();
		setSaveError(cause, 'note-detail', () => void diskChanges.reload(discard));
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

/**
 * Counts what the reader does: goes to a place, moves the cursor, types or scrolls. A place that the daemon has to find first only
 * counts if nothing of that came since.
 */
let moves = 0;

function moved() {
	moves += 1;
	pressed = null;
}

/**
 * The link that was followed last, until the reader does something else. On a touch screen the browser sets the cursor only after the press
 * that has followed it, whenever that is. That is no new wish.
 */
let pressed: { from: number; to: number } | null = null;

/** Whether the cursor is where that press has put it. Next to a bracket of the link counts too, as a browser can prefer the end of a word. */
function isOfPress({ selection: { ranges } }: EditorState): boolean {
	const link = pressed;
	return !!link && ranges.every(({ from, to }) => from >= link.from - 2 && to <= link.to + 2);
}

/** Goes where a link leads to in the note that was just opened. `file` is its text, and the editor can have a newer one that was kept. */
async function goToPlace(at: NotePlace, file: Text) {
	const [note, editor] = [openNote, view];
	if (!note || !editor) return;
	const { hash } = note;
	const move = ++moves;
	const isLast = () => move === moves && note === openNote && view === editor && editor.scrollDOM.scrollTop === 0;
	await findPlace(note, at, isLast, () => ({ hash, lines: file.lines, mark: markOf(fileText(editor.state)) }), (line, column) => {
		const { doc } = editor.state;
		if (typeof at !== 'string') return followText(file, doc, line, column, at.text);
		const now = followLine(file, doc, line, at);
		return now === null ? null : { line: now, from: null };
	});
}

/** Goes to a place in the note that is open. It is saved for that, as only the daemon knows the places. */
async function goToPlaceHere(path: string) {
	const [note, editor] = [openNote, view];
	const at = tabStore.takePlace(path);
	if (!editor || !note || at === null) return;
	const move = ++moves;
	const isLast = () => move === moves && note === openNote && view === editor;
	try {
		await flushSave();
	} catch {
		// The editor says why.
		return;
	}
	if (!isLast() || note.isUnsaved()) return;
	let file = '';
	const read = async () => {
		// The daemon adds to a text that it saves, so this is not that of the editor.
		const saved = await getNote(note.vault, path);
		file = noteSource(saved);
		return { hash: saved.hash, lines: linesOf(file), mark: markOf(file) };
	};
	await findPlace(note, at, isLast, read, (fileLine, column) => {
		const { doc } = editor.state;
		const line = lineBefore(doc.toString(), linesAsHere(file), fileLine);
		if (line === null) return null;
		if (typeof at === 'string' || column === null) return { line, from: null };
		const from = doc.line(line).from + column;
		return { line, from: doc.sliceString(from, from + at.text.length) === at.text ? from : null };
	});
}

const linesOf = (text: string) => linesAsHere(text).split('\n').length;

/** What the daemon counts in a file. `mark` is the length of its byte order mark, which the editor does not have in the first line. */
type ReadFile = { hash: string; lines: number; mark: number };

const markOf = (file: string) => /^\uFEFF*/.exec(file)![0].length;

/** Asks the daemon, and goes there if that `isLast`. `read` tells of the text of the file, and `follow` where a line of that is now. */
async function findPlace(
	note: NoteText,
	at: NotePlace,
	isLast: () => boolean,
	read: () => Promise<ReadFile> | ReadFile,
	follow: (line: number, column: number | null) => TextPlace | null
) {
	try {
		if (!(await daemonHasNewPage()) || !isLast()) return;
		const file = await read();
		if (!isLast()) return;
		const below = await getLinesBelow(note.vault, note.path, at);
		if (!below || below.hash !== file.hash || !isLast()) return;
		// From the end, as the properties can have fewer lines here than in the file.
		const line = file.lines - below.lines;
		const column = line === 1 && below.column !== null ? below.column - file.mark : below.column;
		const place = follow(line, column);
		if (!place || !view) return;
		if (place.from !== null && typeof at !== 'string') scrollTo(place.from, place.from + at.text.length);
		else scrollTo(view.state.doc.line(place.line).from);
	} catch (cause) {
		console.error('The place of a link could not be found', cause);
	}
}

async function handleTaskToggle(taskHash: string, status: TaskMutationStatus) {
const note = openNote;
if (!note) {
return;
}

// The note is loaded again afterwards, so nobody may type meanwhile.
isTogglingTask = true;
applyLock();
try {
try {
await flushSave();
} catch {
return;
}
if (note !== openNote) {
return;
}
await toggleTaskStatus(note.vault, note.path, taskHash, status);
if (note !== openNote) {
return;
}
await diskChanges.reload(false);
} catch (cause) {
	setSaveError(cause, 'toggle-task', () => void handleTaskToggle(taskHash, status));
console.error('Failed to toggle task', cause);
} finally {
isTogglingTask = false;
applyLock();
}
}

let isTogglingTask = false;

function isLocked(): boolean {
	return isTogglingTask || diskChanges.isLocked(currentPath ?? '');
}

function applyLock() {
	view?.dispatch({
		effects: readOnlyCompartment.reconfigure(EditorState.readOnly.of(isLocked()))
	});
}

export function handleExternalChange(path: string, hash?: string) {
	diskChanges.heard(path, hash);
	if (hash !== undefined) openIfBack((candidate) => candidate === path);
}

/** The list of notes was read again. */
export function handleNotesListed() {
	const paths = new Set(vaultStore.notes.map(({ path }) => path));
	if (!openNote || openNote.vault === vaultStore.currentVault) diskChanges.listed(paths);
	openIfBack((path) => paths.has(path));
}

/** The selected note was not there when it should be opened. */
function openIfBack(isThere: (path: string) => boolean) {
	const path = tabStore.selectedPath;
	if (path && !openNote && error && isNoteGone(error.cause) && isThere(path)) void loadNote(path);
}

export function handleConfigChanged() {
	configChanges += 1;
	void refreshTaskGroups();
}

/** Only the boxes change, not the text, which can have changes that are not saved. */
async function refreshTaskGroups() {
	const [note, asked] = [openNote, configChanges];
	if (!hasNewBoxes || !note) return;
	try {
		const answer = await getNote(note.vault, note.path);
		if (note !== openNote || asked !== configChanges || !view) return;
		currentTaskGroups = buildTaskGroups(answer);
		view.dispatch({ effects: refreshTaskBoxes.of(null) });
	} catch (cause) {
		console.error('The statuses of the tasks could not be read again', cause);
	}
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
await diskChanges.reload(true);
}

async function handleKeepMine() {
	try {
		await diskChanges.keepMine();
	} catch (cause) {
		setSaveError(cause, 'save-note', () => void handleKeepMine());
	}
}

async function copyText() {
	if (!view) return;
	try {
		await navigator.clipboard.writeText(view.state.doc.toString());
		toastStore.add('Copied.');
	} catch {
		toastStore.add('The text could not be copied. Select it in the editor and copy it there.', 'error');
	}
}

function handleScrollTo(event: CustomEvent<{ from: number }>) {
	moved();
	scrollTo(event.detail.from);
}

/** With `to`, it is a text that is selected then. */
function scrollTo(from: number, to = from) {
	view?.dispatch({
		selection: { anchor: from, head: to },
		scrollIntoView: true,
		effects: EditorView.scrollIntoView(from, { y: to > from ? 'center' : 'start' })
	});
}

$effect(() => {
	const { place } = tabStore;
	// `loadNote` takes it for any other note.
	untrack(() => {
		if (place && place.path === currentPath && loadingPath === null && openNote?.path === place.path) void goToPlaceHere(place.path);
	});
});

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

let lastMode = tabStore.activeViewMode;

$effect(() => {
const mode = tabStore.activeViewMode;
untrack(() => {
	if (mode !== lastMode) moved();
	lastMode = mode;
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
	moving: (isMoved) => diskChanges.moving(isMoved),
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
		const at = wikilinkPopup?.at;
		wikilinkPopup = null;
		tabStore.selectNote(path, at);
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
{#if diskNotice?.kind === 'changed'}
<div class="conflict-banner">
<span>⚠️ This file has changed on disk.</span>
<div class="conflict-actions">
<button type="button" onclick={handleReload}>Reload</button>
<button type="button" onclick={handleKeepMine}>Keep mine</button>
</div>
</div>
{:else if diskNotice?.kind === 'gone'}
<div class="conflict-banner" role="alert">
<span>
⚠️ This note is not there any more. It was probably deleted, moved or renamed. Changes are not
saved here. Copy your text if you still need it, or open the note under its new name.
</span>
<div class="conflict-actions">
<button type="button" onclick={() => void copyText()}>Copy text</button>
<button type="button" onclick={() => void diskChanges.look()}>Look again</button>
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
