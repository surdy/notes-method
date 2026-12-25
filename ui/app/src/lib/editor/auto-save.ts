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
pendingContent = null;
options.onSaving?.();
try {
const result = await options.save(content);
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
