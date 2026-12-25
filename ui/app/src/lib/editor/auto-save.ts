/**
 * `note` is the note that is open when a save begins. Another one can be open when the save ends,
 * so all callbacks are told which note it was for.
 */
export function createAutoSave<Note>(options: {
delay?: number;
note: () => Note;
save: (content: string, note: Note) => Promise<{ hash: string }>;
onSaving?: (note: Note) => void;
onSaved?: (hash: string, note: Note) => void;
onError?: (error: unknown, note: Note) => void;
}) {
const delay = options.delay ?? 1000;
let timer: ReturnType<typeof setTimeout> | null = null;
let running: Promise<void> | null = null;
let pendingContent: string | null = null;
let cancelled = 0;

function runSave(): Promise<void> {
if (running) {
return running;
}
if (pendingContent === null) {
return Promise.resolve();
}
running = saveAll().finally(() => {
running = null;
});
return running;
}

/** Saves until nothing is left. A text that fails stays, for the next change or flush. */
async function saveAll() {
while (pendingContent !== null) {
const content: string = pendingContent;
const cancelledBefore = cancelled;
const note = options.note();
pendingContent = null;
options.onSaving?.(note);
try {
const result = await options.save(content, note);
options.onSaved?.(result.hash, note);
} catch (error) {
if (cancelled === cancelledBefore) {
pendingContent ??= content;
}
options.onError?.(error, note);
throw error;
}
}
}

function runInBackground() {
// `onError` tells about a failure.
runSave().catch(() => {});
}

function schedule(content: string) {
pendingContent = content;
if (timer) {
clearTimeout(timer);
}
timer = setTimeout(() => {
timer = null;
runInBackground();
}, delay);
}

async function flush(content?: string) {
if (content !== undefined) {
pendingContent = content;
}
if (timer) {
clearTimeout(timer);
timer = null;
}
// What runs already can have failed with an older text.
await running?.catch(() => {});
await runSave();
}

function cancel() {
cancelled += 1;
if (timer) {
clearTimeout(timer);
timer = null;
}
pendingContent = null;
}

return { schedule, flush, cancel };
}
