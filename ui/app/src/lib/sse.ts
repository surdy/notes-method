import { writable } from 'svelte/store';
import { API_BASE, CLIENT_VERSION } from './api/core.ts';
import { readEventStream, type StreamMessage } from './event-stream.ts';

export type VaultEventHandler = (event: VaultEvent) => void;
export type ConnectionState = 'connected' | 'reconnecting' | 'disconnected';

export interface ConfigDetail {
	key: 'sidebar' | 'vault';
	status: 'changed' | 'removed' | 'error';
	error?: string;
}

export interface VaultEvent {
	id?: number;
	vault: string;
	type: string;
	path: string;
	timestamp: string;
	config?: ConfigDetail;
	/**
	 * Blake3 hex hash of the note contents. Present on `note.created`,
	 * `note.updated`, and other content-change events; absent otherwise.
	 * Clients use this to recognise echoes of their own writes and
	 * suppress spurious "file changed on disk" warnings.
	 */
	hash?: string;
	/** Where a note was that moved, if the daemon knows. */
	from?: string;
	/** Of `file.changed`. Without them nobody knows which files. */
	paths?: string[];
}

const EVENT_TYPES: readonly string[] = [
	'message',
	'note.created',
	'note.updated',
	'note.moved',
	'note.deleted',
	'file.changed',
	'task.updated',
	'note.captured',
	'daily.created',
	'cache.rebuilt',
	'search.reindexed',
	'config.changed',
	'config.removed',
	'config.error',
	'vaults.changed',
	'shutting_down'
];

const INITIAL_RETRY_MS = 1000;
const MAX_RETRY_MS = 30000;
const BACKOFF_FACTOR = 2;
/** Nobody has to look at an empty window for long because the events do not come. */
const MOST_WAIT_MS = 500;

export interface SSEConnection {
	/** Whoever loads something after this hears of each change of it, or `onReconnect` is called once it is so. */
	ready: Promise<void>;
	close: () => void;
}

export const connectionState = writable<ConnectionState>('disconnected');
export const daemonShuttingDown = writable(false);

export function connectSSE(
	vault: string,
	onEvent: VaultEventHandler,
	onReconnect?: () => void
): SSEConnection {
	let current: AbortController | null = null;
	let retryMs = INITIAL_RETRY_MS;
	let retryTimer: ReturnType<typeof setTimeout> | null = null;
	let closed = false;
	let lastEventId: string | undefined;
	let isFirstOpen = true;
	let setReady = () => {};
	const ready = new Promise<void>((resolve) => (setReady = resolve));
	const waiting = setTimeout(() => stopWaiting(false), MOST_WAIT_MS);

	function stopWaiting(isOpen: boolean) {
		clearTimeout(waiting);
		// What is loaded before the connection opens may fail, or change without a word.
		if (!isOpen) isFirstOpen = false;
		setReady();
	}

	const handleMessage = (e: StreamMessage) => {
		if (!EVENT_TYPES.includes(e.type)) {
			return;
		}
		try {
			const event: VaultEvent = JSON.parse(e.data);
			if (e.lastEventId) {
				lastEventId = e.lastEventId;
			}
			if (event.type === 'shutting_down') {
				console.info('Notesmith daemon is shutting down');
				daemonShuttingDown.set(true);
			}
			onEvent(event);
		} catch {
			// Ignore keep-alives and other non-JSON payloads.
		}
	};

	function connect() {
		if (closed) {
			return;
		}

		const url = `${API_BASE}/api/v/${encodeURIComponent(vault)}/events`;
		const sourceUrl = lastEventId ? `${url}?last_event_id=${encodeURIComponent(lastEventId)}` : url;
		const connection = new AbortController();
		current = connection;
		const isCurrent = () => current === connection;

		listen(sourceUrl, connection.signal, {
			onOpen() {
				if (isCurrent()) handleOpen();
			},
			onMessage(message) {
				if (isCurrent()) handleMessage(message);
			},
			onLoading() {
				// The daemon is there, so do not wait longer and longer.
				if (isCurrent()) retryMs = INITIAL_RETRY_MS;
			}
		})
			// The daemon ends the stream when it stops.
			.catch(() => {})
			.then(() => {
				if (isCurrent()) handleEnd();
			});
	}

	function handleOpen() {
		retryMs = INITIAL_RETRY_MS;
		connectionState.set('connected');
		daemonShuttingDown.set(false);

		if (isFirstOpen) {
			isFirstOpen = false;
			stopWaiting(true);
		} else if (onReconnect) {
			void Promise.resolve(onReconnect());
		}
	}

	function handleEnd() {
		current?.abort();
		current = null;
		stopWaiting(false);

		if (closed || retryTimer) {
			return;
		}

		connectionState.set('reconnecting');
		retryTimer = setTimeout(() => {
			retryTimer = null;
			retryMs = Math.min(retryMs * BACKOFF_FACTOR, MAX_RETRY_MS);
			connect();
		}, retryMs);
	}

	connect();

	return {
		ready,
		close() {
			closed = true;
			stopWaiting(false);
			if (retryTimer) {
				clearTimeout(retryTimer);
				retryTimer = null;
			}
			const connection = current;
			current = null;
			connection?.abort();
			connectionState.set('disconnected');
		}
	};
}

interface StreamListener {
	onOpen: () => void;
	onMessage: (message: StreamMessage) => void;
	/** The daemon asks to try again soon, as it does while it loads the vault. */
	onLoading: () => void;
}

/** Until the stream ends, or `signal` ends it. */
async function listen(
	url: string,
	signal: AbortSignal,
	{ onOpen, onMessage, onLoading }: StreamListener
): Promise<void> {
	const response = await fetch(url, {
		headers: {
			Accept: 'text/event-stream',
			'X-Notesmith-Client-Version': CLIENT_VERSION
		},
		cache: 'no-store',
		signal
	});
	const isStream = response.headers.get('Content-Type')?.startsWith('text/event-stream');
	if (!response.ok || !isStream || !response.body) {
		if (response.headers.has('Retry-After')) onLoading();
		await response.body?.cancel();
		throw new Error(`no events (${response.status})`);
	}
	onOpen();
	await readEventStream(response.body, onMessage);
}
