/** Saves the text of one note a while after its last change. */
export function createAutoSave(options: {
delay?: number;
save: (content: string) => Promise<{ hash: string }>;
onSaving?: () => void;
onSaved?: (hash: string) => void;
onError?: (error: unknown) => void;
}) {
const delay = options.delay ?? 1000;
let timer: ReturnType<typeof setTimeout> | null = null;
let running: Promise<void> | null = null;
let pendingContent: string | null = null;
let cancelled = 0;
// Counted, because a text can change while an older one is being saved.
let changes = 0;
let savedChanges = 0;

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
const sentChanges = changes;
pendingContent = null;
options.onSaving?.();
try {
const result = await options.save(content);
savedChanges = Math.max(savedChanges, sentChanges);
options.onSaved?.(result.hash);
} catch (error) {
if (cancelled === cancelledBefore) {
pendingContent ??= content;
}
options.onError?.(error);
throw error;
}
}
}

function runInBackground() {
// `onError` tells about a failure.
runSave().catch(() => {});
}

function schedule(content: string) {
changes += 1;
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
savedChanges = changes;
if (timer) {
clearTimeout(timer);
timer = null;
}
pendingContent = null;
}

/** Whether there are changes that no finished save contained. */
function isUnsaved(): boolean {
return savedChanges !== changes;
}

return { schedule, flush, cancel, isUnsaved };
}
