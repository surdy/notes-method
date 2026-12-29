import { writable } from 'svelte/store';

export const API_BASE = resolveApiBase();
export const CLIENT_VERSION = '0.1.0';
export const CLIENT_SCHEMA_VERSION = '1';
const MAX_SILENT_RETRIES = 3;
const RETRY_DELAYS = [500, 1000, 2000] as const;

export type VersionMismatchDirection = 'service-outdated' | 'app-outdated';

export interface VersionInfo {
	serverVersion: string;
	schemaVersion: string;
	clientVersion: string;
	compatible: boolean;
	direction?: VersionMismatchDirection;
}

export const versionMismatch = writable<VersionInfo | null>(null);

/** The daemon refused this page or its host name; `message` names the setting to change. */
export interface AccessRefusal {
	code: 'host_not_allowed' | 'origin_not_allowed';
	message: string;
	/** Reads may still work, so only a write shows that the refusal is over. */
	onlyWrites: boolean;
}

export const accessRefusal = writable<AccessRefusal | null>(null);

/** What the daemon says while requests wait for a vault that it is still loading. */
export const vaultLoading = writable<string | null>(null);
let waitingForVault = 0;

type AppLocation = Pick<Location, 'search' | 'protocol' | 'hostname'>;

/**
 * The daemon named by `?apiBase=`. Only the frontend embedded in the desktop shell, and the
 * dev server, use it. A page served by a daemon talks to that daemon: otherwise a link could
 * make it show notes of any other server, with the rights of the app.
 */
export function resolveApiBase(
	source: AppLocation | null = currentLocation(),
	devServer: boolean = import.meta.env?.DEV ?? false
): string {
	if (!source) return '';
	const embedded =
		source.protocol === 'notesmith-app:' || source.hostname === 'notesmith-app.localhost';
	if (!embedded && !devServer) return '';
	const raw = new URLSearchParams(source.search).get('apiBase')?.trim();
	if (!raw) return '';
	try {
		const url = new URL(raw);
		if (url.protocol !== 'http:' && url.protocol !== 'https:') {
			return '';
		}
		const path = url.pathname === '/' ? '' : url.pathname.replace(/\/+$/, '');
		return `${url.origin}${path}`;
	} catch {
		return '';
	}
}

function currentLocation(): AppLocation | null {
	return typeof globalThis.location === 'undefined' ? null : globalThis.location;
}

export class ApiError extends Error {
	readonly status: number;
	/**
	 * Optional machine-readable error code parsed from the daemon's JSON
	 * response body (the `error` field). Lets the UI distinguish, for
	 * example, a 404 caused by a vault that no longer exists from a 404
	 * caused by a missing endpoint (version mismatch).
	 */
	readonly code?: string;

	constructor(message: string, status: number, code?: string) {
		super(message);
		this.name = 'ApiError';
		this.status = status;
		this.code = code;
	}
}

/**
 * Try to parse `{ "error": "...", "message": "..." }` from a fetch Response
 * body. Returns undefined if the body is not JSON or has no recognisable
 * error fields. Consumes the response body.
 */
export async function readErrorBody(res: Response): Promise<{ code?: string; message?: string }> {
	try {
		const data = await res.clone().json();
		if (data && typeof data === 'object') {
			return { code: textOf(data.error), message: textOf(data.message) };
		}
	} catch {
		// Body wasn't JSON — fall through.
	}
	return {};
}

function textOf(value: unknown): string | undefined {
	return typeof value === 'string' && value.trim() ? value : undefined;
}

/** `error` is a sentence in some answers, and in others a word for programs, such as `vault_not_found`. */
const BARE_CODE_RE = /^[a-z0-9]+(_[a-z0-9]+)*$/;

/** The reason of the daemon, if there is one that people can read. */
export function reasonIn({ code, message }: { code?: string; message?: string }): string | undefined {
	return message ?? (code && !BARE_CODE_RE.test(code) ? code : undefined);
}

/** The error for an answer that is not OK, with the reason of the daemon if there is one. */
export async function refusal(res: Response, what: string): Promise<ApiError> {
	const body = await readErrorBody(res);
	return new ApiError(reasonIn(body) ?? `${what}: ${res.status}`, res.status, body.code);
}

/** The daemon may have done what it was asked to do. Nobody can tell from here. */
export const NO_ANSWER =
	'Notesmith did not answer, and may have done it even so. Look first before you do it again.';

/** Requests that failed without an answer, though they may have changed something. */
const unanswered = new WeakSet<object>();

export function isNoAnswer(cause: unknown): boolean {
	return typeof cause === 'object' && cause !== null && unanswered.has(cause);
}

/** What to tell the user: the reason of the daemon, that it did not answer, or `general`. */
export function reasonOr(general: string, cause: unknown): string {
	if (isNoAnswer(cause)) return NO_ANSWER;
	return cause instanceof ApiError ? cause.message : general;
}

const NETWORK_ERROR_RE =
	/aborted|connection refused|connection reset|econnrefused|econnreset|failed to fetch|fetch failed|load failed|network(?:error| connection was lost| request failed)?/i;

export function encodePath(path: string): string {
	return path
		.split('/')
		.map((segment) => encodeURIComponent(segment))
		.join('/');
}

export function classifyVersionCompatibility(
	serverVersion: string,
	schemaVersion: string
): VersionInfo {
	const serverSchema = parseIntegerVersion(schemaVersion);
	const clientSchema = parseIntegerVersion(CLIENT_SCHEMA_VERSION);

	if (serverSchema !== null && clientSchema !== null && serverSchema !== clientSchema) {
		return {
			serverVersion,
			schemaVersion,
			clientVersion: CLIENT_VERSION,
			compatible: false,
			direction: serverSchema < clientSchema ? 'service-outdated' : 'app-outdated'
		};
	}

	const serverMajor = parseMajorVersion(serverVersion);
	const clientMajor = parseMajorVersion(CLIENT_VERSION);
	if (serverMajor !== null && clientMajor !== null) {
		if (serverMajor === clientMajor) {
			return {
				serverVersion,
				schemaVersion,
				clientVersion: CLIENT_VERSION,
				compatible: true
			};
		}

		return {
			serverVersion,
			schemaVersion,
			clientVersion: CLIENT_VERSION,
			compatible: false,
			direction: serverMajor < clientMajor ? 'service-outdated' : 'app-outdated'
		};
	}

	return {
		serverVersion,
		schemaVersion,
		clientVersion: CLIENT_VERSION,
		compatible: serverVersion === CLIENT_VERSION && schemaVersion === CLIENT_SCHEMA_VERSION
	};
}

export function checkVersionHeaders(response: Response): void {
	const serverVersion = response.headers.get('X-Notesmith-Server-Version');
	const schemaVersion = response.headers.get('X-Notesmith-Schema-Version');

	if (!serverVersion || !schemaVersion) {
		return;
	}

	const info = classifyVersionCompatibility(serverVersion, schemaVersion);
	versionMismatch.set(info.compatible ? null : info);
}

async function checkAccess(response: Response, method: string): Promise<void> {
	const isRead = method === 'GET' || method === 'HEAD';
	if (response.ok) {
		accessRefusal.update((refusal) => (refusal?.onlyWrites && isRead ? refusal : null));
		return;
	}
	if (response.status !== 403) return;

	const { code, message } = await readErrorBody(response);
	if (message && (code === 'host_not_allowed' || code === 'origin_not_allowed')) {
		accessRefusal.set({ code, message, onlyWrites: code === 'origin_not_allowed' && !isRead });
	}
}

/**
 * A daemon that has just started may still load the vault. It does nothing with such a request,
 * so any can be sent again until the vault is there. If the caller stops waiting, it gets the
 * answer of the daemon, which says more than that the time was over.
 */
async function fetchLoaded(input: RequestInfo | URL, init: RequestInit): Promise<Response> {
	let isWaiting = false;
	try {
		for (;;) {
			// `fetch` uses up the body of a Request.
			const response = await fetch(input instanceof Request ? input.clone() : input, init);
			if (response.status !== 503) return response;
			// Read now, because a signal takes the rest of the answer away.
			const answer = new Response(await response.text(), response);
			const { code, message } = await readErrorBody(answer);
			if (code !== 'vault_loading') return answer;
			if (!isWaiting) {
				isWaiting = true;
				waitingForVault += 1;
			}
			vaultLoading.set(message ?? 'The vault is still being loaded.');
			const seconds = Number(response.headers.get('Retry-After')) || 2;
			const signal = init.signal ?? (input instanceof Request ? input.signal : null);
			if (!(await waited(seconds * 1000, signal))) return answer;
		}
	} finally {
		if (isWaiting) waitingForVault -= 1;
		if (waitingForVault === 0) vaultLoading.set(null);
	}
}

/** Whether the time went by before `signal` ended it. */
function waited(ms: number, signal: AbortSignal | null): Promise<boolean> {
	if (signal?.aborted) return Promise.resolve(false);
	return new Promise((resolve) => {
		const end = () => {
			clearTimeout(timer);
			signal?.removeEventListener('abort', end);
			resolve(!signal?.aborted);
		};
		const timer = setTimeout(end, ms);
		signal?.addEventListener('abort', end);
	});
}

/**
 * Without an answer nobody knows whether the daemon got the request. So it is sent again only if
 * it reads, or if the caller says that a `repeat` changes nothing more than the first one did.
 */
export async function apiFetch(
	input: RequestInfo | URL,
	init?: RequestInit,
	{ repeat = false } = {}
): Promise<Response> {
	const headers = new Headers(input instanceof Request ? input.headers : undefined);
	if (init?.headers) {
		for (const [key, value] of new Headers(init.headers).entries()) {
			headers.set(key, value);
		}
	}
	headers.set('X-Notesmith-Client-Version', CLIENT_VERSION);

	const method = (
		init?.method ?? (input instanceof Request ? input.method : 'GET')
	).toUpperCase();
	const isHarmless = repeat || method === 'GET' || method === 'HEAD';
	const retries = isHarmless ? MAX_SILENT_RETRIES : 0;
	let lastError: unknown;
	for (let attempt = 0; attempt <= retries; attempt += 1) {
		try {
			const response = await fetchLoaded(input, { ...init, headers });
			checkVersionHeaders(response);
			await checkAccess(response, method);
			return response;
		} catch (error) {
			lastError = annotateRetryCount(error, attempt);
			if (!isHarmless && error instanceof Error) unanswered.add(error);
			if (!isNetworkError(error) || attempt === retries) {
				throw lastError;
			}
			await delay(RETRY_DELAYS[attempt] ?? RETRY_DELAYS.at(-1) ?? 2000);
		}
	}

	throw lastError;
}

export function isNetworkError(error: unknown): boolean {
	return error instanceof TypeError && NETWORK_ERROR_RE.test(error.message);
}

function annotateRetryCount(error: unknown, retryCount: number): unknown {
	if (!error || (typeof error !== 'object' && typeof error !== 'function')) {
		return error;
	}

	try {
		Reflect.set(error, 'retryCount', retryCount);
	} catch {
		// Ignore metadata failures and rethrow the original error.
	}

	return error;
}

function delay(ms: number): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve, ms));
}

function parseMajorVersion(version: string): number | null {
	const match = /^(\d+)/.exec(version.trim());
	if (!match) {
		return null;
	}

	const major = Number.parseInt(match[1], 10);
	return Number.isNaN(major) ? null : major;
}

function parseIntegerVersion(version: string): number | null {
	const parsed = Number.parseInt(version, 10);
	return Number.isNaN(parsed) ? null : parsed;
}
