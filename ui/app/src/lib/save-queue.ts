import { get, writable, type Readable } from 'svelte/store';

import { ApiError } from './api/core.ts';
import { getNote, putNote, SAVE_LIMIT_MS, type NoteDetail, type WriteNoteResponse } from './api/notes.ts';
import { failureOf } from './kept-failure.ts';
import { keptTexts } from './kept-texts.ts';
import { isSavedAs } from './note-source.ts';
import * as offlineQueue from './offline-queue.ts';
import type { QueuedSaveRecord } from './offline-queue.ts';

export type SaveState = 'idle' | 'saving' | 'saved' | 'failed-retrying' | 'failed';

export interface QueuedSave {
	vault: string;
	path: string;
	content: string;
	/** As in `KeptText`. */
	isExact?: boolean;
	timestamp: number;
	retryCount: number;
	/**
	 * The version that the text was made from, as the daemon refuses to replace another one.
	 * `null` means any. Saves that an earlier version of the app queued do not say it.
	 */
	expectedHash?: string | null;
}

type TimerHandle = ReturnType<typeof setTimeout> | number;
type ScheduledCallback = () => void | Promise<void>;

interface SaveQueueAdapter {
	enqueue(save: QueuedSave): Promise<number>;
	dequeue(id: number): Promise<void>;
	getAll(): Promise<QueuedSaveRecord[]>;
	getCount(): Promise<number>;
	clear(): Promise<void>;
	get(id: number): Promise<QueuedSaveRecord | undefined>;
	update(id: number, changes: Partial<QueuedSave>): Promise<void>;
	removeByPath(vault: string, path: string): Promise<void>;
}

export interface SaveQueueDependencies {
	putNote: (
		vault: string,
		path: string,
		content: string,
		expectedHash?: string | null,
		keepalive?: boolean
	) => Promise<WriteNoteResponse>;
	getNote: (vault: string, path: string) => Promise<NoteDetail>;
	queue: SaveQueueAdapter;
	/** Gets the text of a refused save if nobody else in this page has it. */
	keepRefused: (save: QueuedSaveRecord, error: unknown) => void;
	/** Runs `work` while no other window does the same. */
	alone: (work: () => Promise<void>) => Promise<void>;
	/** Reaches the queues of the other windows. */
	channel: Pick<BroadcastChannel, 'postMessage' | 'onmessage'> | null;
	schedule: (callback: ScheduledCallback, delay: number) => TimerHandle;
	cancel: (handle: TimerHandle) => void;
	autoInit?: boolean;
}

/** Told about a save that could not be sent at once, when it is sent later. */
export interface SentLater {
	onSending: () => void;
	onSent: (hash: string) => void;
	onError: () => void;
	/**
	 * After the last try. The queue sends it again only if it is asked to, and not at all if
	 * the daemon refused it.
	 */
	onGivenUp?: (error: unknown) => void;
}

export interface SaveOptions {
	later?: SentLater;
	expectedHash?: string | null;
	/** As in `KeptText`. */
	isExact?: boolean;
	fallbackHash?: string | null;
	/** Send it also if the page goes away meanwhile. */
	keepalive?: boolean;
	/** Asked before a save that failed is queued. It can take the place of a newer one there. */
	isWanted?: () => boolean;
}

export interface SaveResult extends WriteNoteResponse {
	/** The text could not be sent yet, and waits in the queue. */
	queued?: boolean;
}

const MAX_RETRIES = 3;
const SAVE_CLEAR_MS = 2_000;
const BASE_RETRY_MS = 1_000;

/** What became of a queued text, for the window that it is from. */
interface News {
	vault: string;
	path: string;
	content: string;
	/** The version that the note has now. */
	hash?: string;
	/** Why the text was not saved. */
	error?: { message: string; status?: number };
	/** It is still in the queue, though nobody sends it by itself any more. */
	waits?: boolean;
}

interface WaitingText extends SentLater {
	vault: string;
	path: string;
	content: string;
}

const NAME = 'notesmith:save-queue';

function alone(work: () => Promise<void>): Promise<void> {
	const locks = typeof navigator === 'undefined' ? undefined : navigator.locks;
	return locks ? locks.request(NAME, work) : work();
}

function toOtherWindows(): BroadcastChannel | null {
	const isPage = typeof window !== 'undefined' && typeof BroadcastChannel !== 'undefined';
	return isPage ? new BroadcastChannel(NAME) : null;
}

/** For a save of a page that is gone, or that the storage did not take there. */
function keepRefused({ vault, path, content, isExact, expectedHash }: QueuedSaveRecord, error: unknown) {
	const same = keptTexts
		.of(vault, (candidate) => candidate === path)
		.find(({ text }) => text === content);
	const id = same?.id ?? keptTexts.newId();
	// Without a version nobody knows what it would replace.
	const hash = expectedHash ?? '';
	if (!same) keptTexts.put({ id, vault, path, text: content, isExact, hash });
	keptTexts.fail(id, content, failureOf(error));
}

/** Whether the same save can succeed later. All others would only hold up those behind them. */
function isRetryable(error: unknown): boolean {
	if (error instanceof ApiError) {
		if (error.status === 408 || error.status === 429) {
			return true;
		}
		return error.status >= 500;
	}
	return true;
}

const REPLACED = { message: 'Another text of the note was saved.', status: 409 };

function plain(error: unknown): News['error'] {
	const message = error instanceof Error ? error.message : String(error);
	return { message, status: error instanceof ApiError ? error.status : undefined };
}

function asError(error: News['error']): Error {
	const { message, status } = error ?? REPLACED;
	return status === undefined ? new Error(message) : new ApiError(message, status);
}

function isConflict(error: unknown): boolean {
	return error instanceof ApiError && error.status === 409;
}

export class SaveQueue {
	readonly saveState = writable<SaveState>('idle');
	readonly queuedCount = writable(0);

	private readonly dependencies: SaveQueueDependencies;
	private readonly retryTimers = new Map<number, TimerHandle>();
	/** The texts of this window that wait. The queue has one text of a note for all windows. */
	private readonly sentLater = new Map<number, WaitingText>();
	private readonly lastErrors = new Map<number, unknown>();
	private clearStateTimer: TimerHandle | null = null;
	private flushing = false;

	constructor(dependencies?: Partial<SaveQueueDependencies>) {
		this.dependencies = {
			putNote,
			getNote: (vault, path) => getNote(vault, path, SAVE_LIMIT_MS),
			queue: offlineQueue,
			keepRefused,
			alone,
			channel: dependencies?.queue ? null : toOtherWindows(),
			schedule: (callback, delay) => setTimeout(callback, delay),
			cancel: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
			autoInit: true,
			...dependencies
		};

		const { channel } = this.dependencies;
		if (channel) channel.onmessage = ({ data }) => void this.heard(data);
		if (this.dependencies.autoInit) {
			void this.refreshQueuedCount();
		}
	}

	async refreshQueuedCount(): Promise<number> {
		const count = await this.dependencies.queue.getCount();
		this.queuedCount.set(count);
		return count;
	}

	async save(
		vault: string,
		path: string,
		content: string,
		options: SaveOptions = {}
	): Promise<SaveResult> {
		this.setState('saving');

		try {
			const result = await this.put(
				vault,
				path,
				content,
				options.expectedHash,
				options.keepalive
			);
			await this.forget(vault, path);
			this.setState('saved');
			return result;
		} catch (error) {
			if (!isRetryable(error)) {
				// Whoever asked for it tells the user. There is nothing here to try again.
				this.setState('idle');
				throw error;
			}
			if (options.isWanted && !options.isWanted()) {
				this.setState('idle');
				throw error;
			}

			const id = await this.dependencies.queue.enqueue({
				vault,
				path,
				content,
				isExact: options.isExact ?? false,
				timestamp: Date.now(),
				retryCount: 0,
				expectedHash: options.expectedHash ?? null
			});
			// The queue keeps only the last text of a note, and so only who sent that one.
			this.sentLater.delete(id);
			if (options.later) this.sentLater.set(id, { ...options.later, vault, path, content });
			await this.refreshQueuedCount();
			this.setState('failed-retrying');
			this.scheduleRetry(id, 0);

			return {
				path,
				hash: options.fallbackHash ?? options.expectedHash ?? '',
				queued: true
			};
		}
	}

	/**
	 * Drops what waits for this note, unless it is one of `others`. Someone else has a newer text
	 * of it, or the same, or the user does not want it.
	 */
	async forget(vault: string, path: string, others: string[] = []): Promise<void> {
		const saves = await this.dependencies.queue.getAll();
		const waiting = saves.filter((save) => save.vault === vault && save.path === path);
		if (waiting.some(({ content }) => others.includes(content))) return;
		await this.cancelRetryTimerForPath(vault, path);
		await this.dependencies.queue.removeByPath(vault, path);
		for (const { content } of waiting) this.tell({ vault, path, content, error: REPLACED });
		if (waiting.length > 0) await this.nothingLeft();
	}

	/** Without a save that waits, a click on "retry" could not send anything. */
	private async nothingLeft(): Promise<void> {
		const count = await this.refreshQueuedCount();
		if (count === 0 && get(this.saveState).startsWith('failed')) this.setState('idle');
	}

	private tell(news: News) {
		this.dependencies.channel?.postMessage(news);
	}

	/** Another window did something with a text of the queue. */
	private async heard({ vault, path, content, hash, error, waits }: News): Promise<void> {
		for (const [id, mine] of this.sentLater) {
			if (mine.vault !== vault || mine.path !== path) continue;
			if (mine.content !== content) {
				await this.tellIfReplaced(id);
				continue;
			}
			if (!waits) this.stopWaiting(id);
			if (hash) mine.onSent(hash);
			else mine.onGivenUp?.(asError(error));
		}
		if (waits) this.setState('failed');
		await this.nothingLeft();
	}

	private stopWaiting(id: number) {
		this.cancelRetryTimer(id);
		this.sentLater.delete(id);
		this.lastErrors.delete(id);
	}

	/** Another window can put its text of the same note in the place of ours. */
	private async tellIfReplaced(id: number): Promise<void> {
		const mine = this.sentLater.get(id);
		if (!mine) return;
		const now = await this.dependencies.queue.get(id);
		if (now?.content === mine.content || this.sentLater.get(id) !== mine) return;
		this.stopWaiting(id);
		mine.onGivenUp?.(asError(REPLACED));
	}

	/** Whether saves of such notes still wait to be sent. */
	async hasQueued(vault: string, isAsked: (path: string) => boolean): Promise<boolean> {
		const saves = await this.dependencies.queue.getAll();
		return saves.some((save) => save.vault === vault && isAsked(save.path));
	}

	async retryAll(): Promise<void> {
		await this.flushQueuedRecords();
	}

	async flushOnReconnect(): Promise<void> {
		await this.flushQueuedRecords();
	}

	private setState(nextState: SaveState) {
		if (this.clearStateTimer) {
			this.dependencies.cancel(this.clearStateTimer);
			this.clearStateTimer = null;
		}

		this.saveState.set(nextState);
		if (nextState === 'saved') {
			this.clearStateTimer = this.dependencies.schedule(() => {
				this.clearStateTimer = null;
				if (get(this.saveState) === 'saved') {
					this.saveState.set('idle');
				}
			}, SAVE_CLEAR_MS);
		}
	}

	private scheduleRetry(id: number, retryCount: number) {
		this.cancelRetryTimer(id);
		const delay = BASE_RETRY_MS * 2 ** retryCount;
		const handle = this.dependencies.schedule(() => {
			this.retryTimers.delete(id);
			return this.retryQueuedSave(id);
		}, delay);
		this.retryTimers.set(id, handle);
	}

	private cancelRetryTimer(id: number) {
		const handle = this.retryTimers.get(id);
		if (!handle) {
			return;
		}
		this.dependencies.cancel(handle);
		this.retryTimers.delete(id);
	}

	private async cancelRetryTimerForPath(vault: string, path: string) {
		const records = await this.dependencies.queue.getAll();
		for (const record of records) {
			if (record.vault === vault && record.path === path) {
				this.cancelRetryTimer(record.id);
				this.sentLater.delete(record.id);
			}
		}
	}

	/** An answer can get lost. Then the note has the text already, which is no conflict. */
	private async put(
		vault: string,
		path: string,
		content: string,
		expectedHash?: string | null,
		keepalive?: boolean
	): Promise<WriteNoteResponse> {
		try {
			return await this.dependencies.putNote(vault, path, content, expectedHash, keepalive);
		} catch (error) {
			if (!isConflict(error)) throw error;
			const note = await this.dependencies.getNote(vault, path).catch((cause: unknown) => {
				// The version is not there any more, because the note is not.
				if (cause instanceof ApiError && cause.status === 404) throw cause;
				return null;
			});
			if (!note || !isSavedAs(content, note)) throw error;
			return { path, hash: note.hash };
		}
	}

	/** Sends a queued save, and tells what became of it. Only `failed` ones stay queued. */
	private async send(save: QueuedSaveRecord): Promise<'sent' | 'refused' | 'failed'> {
		const { id, vault, path, content, expectedHash } = save;
		const mine = this.sentLater.get(id);
		const later = mine?.content === content ? mine : undefined;
		later?.onSending();
		try {
			// Without a version it could replace the text of someone else.
			const { hash } =
				expectedHash === undefined
					? await this.findSaved(save)
					: await this.put(vault, path, content, expectedHash);
			await this.dequeue(save, hash);
			later?.onSent(hash);
			this.tell({ vault, path, content, hash });
			return 'sent';
		} catch (error) {
			later?.onError();
			if (isRetryable(error)) {
				this.lastErrors.set(id, error);
				return 'failed';
			}
			// First kept, then taken out: it must be in one of the two places at any time.
			if (later?.onGivenUp) later.onGivenUp(error);
			else this.dependencies.keepRefused(save, error);
			await this.dequeue(save);
			this.tell({ vault, path, content, error: plain(error) });
			this.setState('idle');
			return 'refused';
		}
	}

	private async findSaved({ vault, path, content }: QueuedSaveRecord) {
		const note = await this.dependencies.getNote(vault, path);
		if (!isSavedAs(content, note)) throw new ApiError('The note may have changed.', 409);
		return note;
	}

	private async dequeue({ id, content }: QueuedSaveRecord, hash?: string): Promise<void> {
		const now = await this.dependencies.queue.get(id);
		if (now && now.content !== content) {
			// A newer text took its place meanwhile. It was made from the one that is sent now.
			if (hash) await this.dependencies.queue.update(id, { expectedHash: hash });
			return;
		}
		await this.dependencies.queue.dequeue(id);
		if (this.sentLater.get(id)?.content === content) this.stopWaiting(id);
		else await this.tellIfReplaced(id);
	}

	private retryQueuedSave(id: number): Promise<void> {
		return this.dependencies.alone(() => this.retryAlone(id));
	}

	private async retryAlone(id: number): Promise<void> {
		// Read only now: another window may have sent it meanwhile.
		const save = await this.dependencies.queue.get(id);
		if (!save) {
			await this.refreshQueuedCount();
			return;
		}

		this.setState('failed-retrying');
		const outcome = await this.send(save);
		if (outcome !== 'failed') {
			await this.refreshQueuedCount();
			if (outcome === 'sent') this.setState('saved');
			return;
		}

		const nextRetryCount = save.retryCount + 1;
		await this.dependencies.queue.update(id, { retryCount: nextRetryCount });
		if (nextRetryCount >= MAX_RETRIES) {
			this.setState('failed');
			const error = this.lastErrors.get(id);
			const { vault, path, content } = save;
			const mine = this.sentLater.get(id);
			if (mine?.content === content) mine.onGivenUp?.(error);
			this.tell({ vault, path, content, error: plain(error), waits: true });
			return;
		}

		this.scheduleRetry(id, nextRetryCount);
	}

	private async flushQueuedRecords(): Promise<void> {
		if (this.flushing) {
			return;
		}
		this.flushing = true;
		try {
			await this.dependencies.alone(() => this.flushAlone());
		} finally {
			this.flushing = false;
		}
	}

	private async flushAlone(): Promise<void> {
		this.setState('saving');
		let sent = false;
		const saves = await this.dependencies.queue.getAll();
		for (const { id } of saves) {
			this.cancelRetryTimer(id);
			await this.dependencies.queue.update(id, { retryCount: 0 });
		}
		for (const { id } of saves) {
			// It can be saved, or have a newer text, since the first one was sent.
			const save = await this.dependencies.queue.get(id);
			if (!save) continue;
			const outcome = await this.send(save);
			if (outcome === 'failed') {
				// The daemon does not answer, or not well. The others can wait too.
				await this.refreshQueuedCount();
				this.setState('failed-retrying');
				this.scheduleRetry(save.id, 0);
				return;
			}
			sent ||= outcome === 'sent';
		}

		const remaining = await this.refreshQueuedCount();
		if (remaining > 0) {
			this.setState('failed-retrying');
		} else {
			this.setState(sent ? 'saved' : 'idle');
		}
	}
}

export const saveQueue = new SaveQueue();
export const saveState: Readable<SaveState> = saveQueue.saveState;
export const queuedCount: Readable<number> = saveQueue.queuedCount;
