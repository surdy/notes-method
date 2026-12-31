import { type Extension, type Range, RangeSet, StateEffect, StateField, type Text } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView, GutterMarker, ViewPlugin, type ViewUpdate, WidgetType, gutterLineClass } from '@codemirror/view';
import type { NoteSummary, TaskMutationStatus } from '$lib/api';
import { taskBox, type TaskGroup } from '../task-box';
import { uniqueTaskHashes } from './task-hashes';
import { nextTaskStatus, TASK_MARKER_PATTERN, taskMarkerToStatus, taskStatusClass } from './task-markers';
import { anchorOf, resolveWikilink } from './wikilink-resolver';

const WIKILINK_RE = /\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g;
const TAG_RE = /(^|[\s([{])#([A-Za-z0-9/_-]+)/g;
const INLINE_FIELD_RE = /(^|\s)([A-Za-z][\w-]*)::(?=\s|\S)/g;
const CALLOUT_RE = /^>\s+\[!([A-Za-z0-9_-]+)\]/;
const TASK_RE = new RegExp(`^(\\s*[-*+]\\s+)\\[([${TASK_MARKER_PATTERN}])\\]`);
/**
 * Any character, as in the reading view. Most emoji are two for JavaScript, and with those it is no task there either, see
 * `docs/obsidian-differences.md`. After the box there is a space, or it is a link such as `[1](a)`.
 */
const ANY_TASK_RE = /^(\s*[-*+]\s+)\[(.)\](?=\s|$)/;
const FENCE_RE = /^(```|~~~)/;

export interface UnresolvedWikilink {
	/** The link target with any `#anchor` stripped. */
	target: string;
	/** The heading or `^block` after the `#`. */
	at: string | null;
	/** Existing notes that fuzzily match, for a "did you mean" list. */
	candidates: NoteSummary[];
	/** Viewport coordinates of the click, for positioning a popup. */
	x: number;
	y: number;
}

export interface OFMDecorationOptions {
notes: () => NoteSummary[];
/** Of the open note. Links lead to notes near it first. */
path?: () => string | null;
taskHashes: () => Map<string, string>;
/** The boxes are as in the reading view (#325). What the vault says about the statuses of the note as it was saved, by their character. */
taskGroups?: () => Map<string, TaskGroup>;
/** With where the link is in the text. */
onNavigate: (path: string, at: string | null, link: { from: number; to: number }) => void;
onTaskToggle: (taskHash: string, status: TaskMutationStatus) => Promise<void> | void;
onUnresolvedWikilink?: (info: UnresolvedWikilink) => void;
}

/** What `taskGroups` gives is new. */
export const refreshTaskBoxes = StateEffect.define<null>();

class FrontmatterGutterMarker extends GutterMarker {
	elementClass = 'cm-frontmatter-gutter';
}
const frontmatterGutterMarker = new FrontmatterGutterMarker();

/** What a box looks like, and what a click on it asks for. */
interface TaskLook {
box: 'empty' | 'tick' | 'dash';
next: TaskMutationStatus;
label: string;
className: string;
/** The character, for styles. Only with the boxes of the reading view. */
character?: string;
}

function lookOf(character: string, groups: Map<string, TaskGroup> | undefined): TaskLook | null {
const status = taskMarkerToStatus(character);
const label = status ? taskStatusLabel(status) : `Status “${character}”`;
const className = status ? taskStatusClass(status) : '';
if (groups) return { ...taskBox(character, groups.get(character)), label, className, character };
if (!status) return null;
const box = status === 'done' ? 'tick' : status === 'todo' || status === 'cancelled' ? 'empty' : 'dash';
return { box, next: nextTaskStatus(status), label, className };
}

class TaskCheckboxWidget extends WidgetType {
constructor(
private readonly look: TaskLook,
private readonly taskHash: string | null,
private readonly whyDisabled: string,
private readonly onToggle: OFMDecorationOptions['onTaskToggle']
) {
super();
}

eq(other: TaskCheckboxWidget): boolean {
return (
JSON.stringify(this.look) === JSON.stringify(other.look) &&
this.taskHash === other.taskHash &&
(this.taskHash !== null || this.whyDisabled === other.whyDisabled)
);
}

toDOM(): HTMLElement {
const checkbox = document.createElement('input');
checkbox.type = 'checkbox';
checkbox.className = 'cm-ofm-task-toggle';
checkbox.checked = this.look.box === 'tick';
checkbox.indeterminate = this.look.box === 'dash';
checkbox.disabled = !this.taskHash;
checkbox.title = this.taskHash ? `${this.look.label} — toggle task status` : this.whyDisabled;
checkbox.setAttribute('aria-label', `${this.look.label} task`);
if (this.look.className) checkbox.classList.add(this.look.className);
if (this.look.character) checkbox.dataset.task = this.look.character.trim();
checkbox.addEventListener('mousedown', (event) => {
event.preventDefault();
});
checkbox.addEventListener('click', (event) => {
event.preventDefault();
event.stopPropagation();
if (!this.taskHash) return;
void this.onToggle(this.taskHash, this.look.next);
});
return checkbox;
}
}

export function createOFMDecorations(options: OFMDecorationOptions): Extension {
const plugin = ViewPlugin.fromClass(
class {
decorations: DecorationSet;
/** Where the mouse was pressed on a link. */
pressed: { target: string; x: number; y: number } | null = null;

constructor(view: EditorView) {
this.decorations = buildDecorations(view, options);
}

update(update: ViewUpdate) {
const isRefresh = update.transactions.some(({ effects }) => effects.some((it) => it.is(refreshTaskBoxes)));
if (update.docChanged || update.viewportChanged || isRefresh) {
this.decorations = buildDecorations(update.view, options);
}
}
},
{
decorations: (value) => value.decorations,
eventHandlers: {
mousedown(event) {
const link = event.button === 0 ? linkAt(event) : null;
this.pressed = link ? { target: targetOf(link), x: event.clientX, y: event.clientY } : null;
},
// Not `click`: WebKit has none for the first one on a link at the start of a note, as the editor draws the line again meanwhile.
mouseup(event, view) {
const { pressed } = this;
this.pressed = null;
const isMoved = !pressed || Math.hypot(event.clientX - pressed.x, event.clientY - pressed.y) > 4;
const link = isMoved ? null : linkAt(event);
if (link && targetOf(link) === pressed?.target) follow(event, view, link);
},
// Without a mouse, as from a screen reader.
click(event, view) {
const link = event.detail === 0 ? linkAt(event) : null;
if (link) follow(event, view, link);
}
}
}
);

function linkAt({ target }: MouseEvent): HTMLElement | null {
const link = target instanceof HTMLElement ? target.closest<HTMLElement>('[data-wikilink-target]') : null;
return link && targetOf(link) ? link : null;
}

function targetOf(link: HTMLElement): string {
return link.dataset.wikilinkTarget ?? '';
}

function follow(event: MouseEvent, view: EditorView, link: HTMLElement) {
const rawTarget = targetOf(link);
const resolution = resolveWikilink(rawTarget, options.notes(), options.path?.());
event.preventDefault();
if (resolution.path) {
options.onNavigate(resolution.path, anchorOf(rawTarget), { from: view.posAtDOM(link, 0), to: view.posAtDOM(link, link.childNodes.length) });
return;
}
options.onUnresolvedWikilink?.({
target: resolution.name,
at: anchorOf(rawTarget),
candidates: resolution.candidates,
x: event.clientX,
y: event.clientY
});
}

const frontmatterGutterField = StateField.define<RangeSet<GutterMarker>>({
	create(state) {
		return buildFrontmatterGutterMarkers(state.doc);
	},
	update(value, tr) {
		if (tr.docChanged) {
			return buildFrontmatterGutterMarkers(tr.newDoc);
		}
		return value;
	}
});

return [plugin, frontmatterGutterField, gutterLineClass.from(frontmatterGutterField)];
}

function buildDecorations(view: EditorView, options: OFMDecorationOptions): DecorationSet {
const decorations: Range<Decoration>[] = [];
const allTaskHashes = options.taskHashes();
const taskGroups = options.taskGroups?.();
const taskHashes = uniqueTaskHashes(allTaskHashes, view.state.doc.iterLines());
let inFrontmatter = false;
let inCodeFence = false;

for (let lineNumber = 1; lineNumber <= view.state.doc.lines; lineNumber += 1) {
const line = view.state.doc.line(lineNumber);
const text = line.text;
const trimmed = text.trimStart();

if (lineNumber === 1 && text === '---') {
inFrontmatter = true;
addLineClass(decorations, line.from, 'cm-frontmatter-line');
addMark(decorations, line.from, line.to, 'cm-frontmatter-delimiter');
continue;
}

if (inFrontmatter) {
addLineClass(decorations, line.from, 'cm-frontmatter-line');
if (text === '---') {
addMark(decorations, line.from, line.to, 'cm-frontmatter-delimiter');
inFrontmatter = false;
}
continue;
}

if (FENCE_RE.test(trimmed)) {
inCodeFence = !inCodeFence;
}
if (inCodeFence) {
continue;
}

const taskMatch = text.match(taskGroups ? ANY_TASK_RE : TASK_RE);
if (taskMatch) {
const markerStart = line.from + taskMatch[1].length;
const markerEnd = markerStart + 2 + taskMatch[2].length;
const taskHash = taskHashes.get(text) ?? null;
const look = lookOf(taskMatch[2], taskGroups);
if (look) {
decorations.push(
Decoration.replace({
widget: new TaskCheckboxWidget(
look,
taskHash,
allTaskHashes.has(text) ? 'Another line is the same as this task' : 'Save note to refresh task anchor',
options.onTaskToggle
)
}).range(
markerStart,
markerEnd
)
);
}
}

const calloutMatch = text.match(CALLOUT_RE);
if (calloutMatch?.index !== undefined) {
const prefix = text.indexOf('[!');
if (prefix >= 0) {
const calloutText = `[!${calloutMatch[1]}]`;
const from = line.from + prefix;
addMark(decorations, from, from + calloutText.length, 'cm-ofm-callout');
}
}

const notesForLinks = options.notes();
const notePath = options.path?.() ?? null;
for (const match of text.matchAll(WIKILINK_RE)) {
const raw = match[0];
const target = match[1]?.trim();
if (!target || match.index === undefined) continue;
const unresolved = resolveWikilink(target, notesForLinks, notePath).path === null;
const className = unresolved
? 'cm-ofm-wikilink cm-ofm-wikilink-unresolved'
: 'cm-ofm-wikilink';
addMark(
decorations,
line.from + match.index,
line.from + match.index + raw.length,
className,
{ 'data-wikilink-target': target }
);
}

for (const match of text.matchAll(TAG_RE)) {
if (match.index === undefined) continue;
const prefixLength = match[1]?.length ?? 0;
const tagText = `#${match[2]}`;
const from = line.from + match.index + prefixLength;
addMark(decorations, from, from + tagText.length, 'cm-ofm-tag');
}

for (const match of text.matchAll(INLINE_FIELD_RE)) {
if (match.index === undefined) continue;
const leading = match[1]?.length ?? 0;
const key = match[2];
const keyFrom = line.from + match.index + leading;
addMark(decorations, keyFrom, keyFrom + key.length, 'cm-ofm-inline-field-key');
addMark(
decorations,
keyFrom + key.length,
keyFrom + key.length + 2,
'cm-ofm-inline-field-delimiter'
);
}
}

return Decoration.set(decorations, true);
}

function addLineClass(decorations: Range<Decoration>[], at: number, className: string) {
decorations.push(Decoration.line({ class: className }).range(at));
}

function addMark(
decorations: Range<Decoration>[],
from: number,
to: number,
className: string,
attributes?: Record<string, string>
) {
decorations.push(
Decoration.mark({
class: className,
attributes
}).range(
from,
to
)
);
}

function taskStatusLabel(status: TaskMutationStatus): string {
switch (status) {
case 'todo':
return 'To do';
case 'in_progress':
return 'In progress';
case 'blocked':
return 'Blocked';
case 'waiting':
return 'Waiting';
case 'on_hold':
return 'On hold';
case 'done':
return 'Done';
case 'cancelled':
return 'Cancelled';
}
}

function buildFrontmatterGutterMarkers(doc: Text): RangeSet<GutterMarker> {
	const markers: Range<GutterMarker>[] = [];
	if (doc.lines < 1) return RangeSet.empty;
	const firstLine = doc.line(1);
	if (firstLine.text !== '---') return RangeSet.empty;

	markers.push(frontmatterGutterMarker.range(firstLine.from));
	for (let n = 2; n <= doc.lines; n++) {
		const line = doc.line(n);
		markers.push(frontmatterGutterMarker.range(line.from));
		if (line.text === '---') break;
	}
	return RangeSet.of(markers, true);
}
