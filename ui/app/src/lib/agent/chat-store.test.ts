import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
	ChatStore,
	type TranscriptApi,
	type PermissionApi,
	type CustomizationsApi
} from './chat-store.svelte.ts';
import type { AgentClient, PermissionEvent } from './agent-client.ts';
import type {
	AgentEvent,
	AgentInfo,
	AgentsConfigData,
	DiagEntry,
	DiagnosticsReport,
	McpConfigData,
	PermissionDecision,
	ModeChangeResult,
	StartSessionResult
} from './types.ts';
import type { Thread } from '../api/transcripts.ts';
import type { Customizations, CustomAgent, Instruction } from '../api/customizations.ts';

/** In-memory agent client that records calls and lets tests push events. */
class MockAgentClient implements AgentClient {
	startCalls: unknown[] = [];
	prompts: Array<{ sessionId: string; text: string; editor?: unknown }> = [];
	modelCalls: Array<{ sessionId: string; value: string }> = [];
	readOnlyCalls: Array<{ sessionId: string; readOnly: boolean }> = [];
	answered: Array<{ requestId: string; decision: PermissionDecision }> = [];
	stopped: string[] = [];
	private eventCb: ((sessionId: string, event: AgentEvent) => void) | null = null;
	private permCb: ((event: PermissionEvent) => void) | null = null;
	models: StartSessionResult['models'] = null;
	/** The agent-side ACP sessionId returned from startSession (#262). */
	acpSessionId: string | null = null;
	folderCommands: string[] | undefined = [];
	folderCommandsIncomplete: boolean | undefined;
	/** The (rebuilt) ACP sessionId returned from setReadOnly (#262). */
	readOnlyAcpSessionId: string | null = null;

	available(): boolean {
		return true;
	}
	async listAgents(): Promise<AgentInfo[]> {
		return [
			{ id: 'copilot', name: 'Copilot', available: true },
			{ id: 'claude', name: 'Claude', available: false }
		];
	}
	async startSession(opts: unknown): Promise<StartSessionResult> {
		this.startCalls.push(opts);
		return {
			sessionId: `sess-${this.startCalls.length}`,
			models: this.models,
			acpSessionId: this.acpSessionId,
			folderCommands: this.folderCommands,
			folderCommandsIncomplete: this.folderCommandsIncomplete
		};
	}
	async sendPrompt(sessionId: string, text: string, editor?: unknown): Promise<void> {
		this.prompts.push({ sessionId, text, editor });
	}
	async selectModel(sessionId: string, value: string): Promise<void> {
		this.modelCalls.push({ sessionId, value });
	}
	async setReadOnly(sessionId: string, readOnly: boolean): Promise<ModeChangeResult> {
		this.readOnlyCalls.push({ sessionId, readOnly });
		return {
			acpSessionId: this.readOnlyAcpSessionId,
			folderCommands: this.folderCommands,
			folderCommandsIncomplete: this.folderCommandsIncomplete
		};
	}
	/** Whether requests are still open when they are answered. */
	permissionOpen = true;
	async answerPermission(requestId: string, decision: PermissionDecision): Promise<boolean> {
		this.answered.push({ requestId, decision });
		return this.permissionOpen;
	}
	async stop(sessionId: string): Promise<void> {
		this.stopped.push(sessionId);
	}
	async agentDiagnostics(): Promise<DiagnosticsReport> {
		return { resolvedPath: [], agents: [] };
	}
	async diagnosticsLog(): Promise<DiagEntry[]> {
		return [];
	}
	async setDiagnosticsVerbose(): Promise<void> {}
	async clearDiagnosticsLog(): Promise<void> {}
	async getAgentConfig(): Promise<AgentsConfigData> {
		return { debug: false, entries: [] };
	}
	async setAgentConfig(): Promise<void> {}
	async getMcpServers(): Promise<McpConfigData> {
		return {
			servers: [],
			companionMemory: { enabled: false, serverId: null, vault: null, readOnly: true }
		};
	}
	async setMcpServers(): Promise<void> {}
	onEvent(cb: (sessionId: string, event: AgentEvent) => void): () => void {
		this.eventCb = cb;
		return () => {
			this.eventCb = null;
		};
	}
	onPermission(cb: (event: PermissionEvent) => void): () => void {
		this.permCb = cb;
		return () => {
			this.permCb = null;
		};
	}
	emit(sessionId: string, event: AgentEvent): void {
		this.eventCb?.(sessionId, event);
	}
	emitPermission(event: PermissionEvent): void {
		this.permCb?.(event);
	}
}

function makeThread(id: string, title: string, acpSessionId: string | null = null): Thread {
	return {
		id,
		vault: 'work',
		title,
		agent: 'copilot',
		model: null,
		acp_session_id: acpSessionId,
		created_at: '2026-01-01T00:00:00Z',
		updated_at: '2026-01-01T00:00:00Z'
	};
}

/** A chat with a live session `sess-1` in this mode. */
async function startChat(store: ChatStore, readOnly: boolean): Promise<void> {
	await store.setReadOnly(readOnly);
	store.start();
	await store.loadAgents();
	await store.prepareSession();
	expect(store.sessionId).toBe('sess-1');
}

/** Fake transcript API capturing persistence calls. */
function fakeTranscripts() {
	const appended: Array<{ threadId: string; role: string; content: string }> = [];
	const sessionsSet: Array<{ threadId: string; acpSessionId: string | null }> = [];
	let created = 0;
	const api: TranscriptApi = {
		listThreads: vi.fn(async () => [makeThread('t-existing', 'Old chat')]),
		createThread: vi.fn(async (_v, title) => {
			created += 1;
			return makeThread(`t-new-${created}`, title);
		}),
		listMessages: vi.fn(async () => [
			{ role: 'user' as const, content: 'previous q' },
			{ role: 'agent' as const, content: 'previous a' }
		]),
		appendMessage: vi.fn(async (_v, threadId, role, content) => {
			appended.push({ threadId, role, content });
			return {};
		}),
		deleteThread: vi.fn(async () => {}),
		renameThread: vi.fn(async (_v, id, title) => makeThread(id, title)),
		setThreadSession: vi.fn(async (_v, threadId, acpSessionId) => {
			sessionsSet.push({ threadId, acpSessionId });
			return makeThread(threadId, 'x', acpSessionId);
		})
	};
	return { api, appended, sessionsSet };
}

function fakePermissions(initial: string[] = []) {
	const granted: string[] = [];
	const revoked: string[] = [];
	const api: PermissionApi = {
		listGrants: vi.fn(async () => [...initial]),
		grant: vi.fn(async (_v: string, tool: string) => {
			granted.push(tool);
		}),
		revoke: vi.fn(async (_v: string, tool: string) => {
			revoked.push(tool);
		})
	};
	return { api, granted, revoked };
}

beforeEach(() => {
	// `.svelte.ts` rune fields compile to `$state()` calls; under vitest there is
	// no Svelte compiler, so make `$state` an identity function.
	vi.stubGlobal('$state', <T>(value: T) => value);
	// Tests that start a session but do not inject a fake `permissions` dep fall
	// through to the real permission client, which fetches persisted grants.
	// Stub fetch to return an empty grant list so those starts stay fast and
	// offline (the store seeds `[]` and never re-prompts).
	vi.stubGlobal(
		'fetch',
		vi.fn(async () => new Response(JSON.stringify([]), { status: 200 }))
	);
});

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('ChatStore orchestration', () => {
	it('loads agents and defaults to the first available one', async () => {
		const client = new MockAgentClient();
		const store = new ChatStore('work', client);
		await store.loadAgents();
		expect(store.selectedAgent).toBe('copilot');
		expect(store.currentAgentName).toBe('Copilot');
	});

	it('sending creates a thread, persists the user message, starts a session, and prompts', async () => {
		const client = new MockAgentClient();
		const { api, appended } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		store.input = 'summarize my week';
		await store.send();

		expect(api.createThread).toHaveBeenCalledOnce();
		expect(store.currentThreadId).toBe('t-new-1');
		expect(appended[0]).toMatchObject({ role: 'user', content: 'summarize my week' });
		expect(client.startCalls).toHaveLength(1);
		expect(client.prompts[0]).toMatchObject({ sessionId: 'sess-1', text: 'summarize my week' });
		expect(store.input).toBe('');
	});

	it('passes read-only and break-glass into the session start', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api, breakGlass: () => true });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();
		expect(client.startCalls[0]).toMatchObject({
			vault: 'work',
			agent: 'copilot',
			readOnly: true,
			breakGlass: true
		});
	});

	it('renders streamed events and persists the final agent message on done', async () => {
		const client = new MockAgentClient();
		const { api, appended } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();
		store.input = 'hi';
		await store.send();

		client.emit('sess-1', { type: 'agent_message_delta', text: 'Hel' });
		client.emit('sess-1', { type: 'agent_message_delta', text: 'lo' });
		expect(store.busy).toBe(true);
		client.emit('sess-1', { type: 'done', result: null });

		expect(store.busy).toBe(false);
		const agentMsg = store.conversation.items.find(
			(i) => i.kind === 'message' && i.role === 'agent'
		);
		expect(agentMsg && agentMsg.kind === 'message' && agentMsg.text).toBe('Hello');
		// The final agent text is persisted exactly once.
		expect(appended.filter((a) => a.role === 'agent')).toEqual([
			{ threadId: 't-new-1', role: 'agent', content: 'Hello' }
		]);
	});

	it('stop cancels the in-flight turn and unlocks the composer', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();
		store.input = 'hi';
		await store.send();

		client.emit('sess-1', { type: 'agent_message_delta', text: 'partial' });
		expect(store.busy).toBe(true);

		await store.stop();

		expect(client.stopped).toEqual(['sess-1']);
		expect(store.busy).toBe(false);
	});

	it('endSession stops an idle live session and clears session state (#262)', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();
		store.input = 'hi';
		await store.send();
		client.emit('sess-1', { type: 'done', result: null });
		// The turn has already finished — unlike `stop()`, `endSession()` must
		// still release the process even though the store is idle.
		expect(store.busy).toBe(false);

		await store.endSession();

		expect(client.stopped).toEqual(['sess-1']);
		expect(store.sessionId).toBeNull();
		expect(store.modelPicker).toBeNull();
	});

	it('endSession is a no-op when no session was ever started (#262)', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		await store.endSession();

		expect(client.stopped).toEqual([]);
	});

	it('forks a saved thread, copying prior messages into a new continuable thread', async () => {
		const client = new MockAgentClient();
		const { api, appended } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		await store.loadThreads();

		const newId = await store.forkThread('t-existing');

		expect(api.createThread).toHaveBeenCalledWith(
			'work',
			'Old chat (fork)',
			'copilot',
			null
		);
		expect(appended.filter((a) => a.threadId === newId)).toEqual([
			{ threadId: newId, role: 'user', content: 'previous q' },
			{ threadId: newId, role: 'agent', content: 'previous a' }
		]);
		expect(store.currentThreadId).toBe(newId);
	});

	it('exports a saved thread to a markdown note with metadata and roles', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const created: Array<{ title: string; content: string }> = [];
		const store = new ChatStore('work', client, {
			transcripts: api,
			createNote: async (_v, title, content) => {
				created.push({ title, content });
				return { path: 'inbox/Old chat.md' };
			}
		});
		await store.loadThreads();

		const path = await store.exportThread('t-existing');

		expect(path).toBe('inbox/Old chat.md');
		expect(created).toHaveLength(1);
		expect(created[0].title).toBe('Old chat');
		expect(created[0].content).toContain('type: chat-transcript');
		expect(created[0].content).toContain('**User:**');
		expect(created[0].content).toContain('previous q');
		expect(created[0].content).toContain('**Agent:**');
		expect(created[0].content).toContain('previous a');
	});

	it('renders the user message immediately on send, without a backend echo', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		store.input = 'summarize my week';
		await store.send();

		// ACP agents do not echo the prompt; the store renders it locally.
		const userMsgs = store.conversation.items.filter(
			(i) => i.kind === 'message' && i.role === 'user'
		);
		expect(userMsgs).toHaveLength(1);
		expect(userMsgs[0].kind === 'message' && userMsgs[0].text).toBe('summarize my week');
		expect(store.busy).toBe(true);
	});

	it('ignores events from a superseded session', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();
		store.input = 'hi';
		await store.send(); // sessionId = sess-1, one local user echo

		client.emit('sess-OTHER', { type: 'agent_message_delta', text: 'leak' });
		// Only the local user echo remains; the leaked agent delta is dropped.
		expect(store.conversation.items).toHaveLength(1);
		expect(
			store.conversation.items.some((i) => i.kind === 'message' && i.role === 'agent')
		).toBe(false);
	});

	it('eagerly prepares the session so the model picker is ready before sending', async () => {
		const client = new MockAgentClient();
		client.models = {
			realModels: true,
			current: 'gpt-5',
			options: [
				{ id: 'gpt-5', name: 'GPT-5' },
				{ id: 'opus', name: 'Opus' }
			]
		};
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();

		await store.prepareSession();
		expect(client.startCalls).toHaveLength(1);
		expect(store.modelPicker?.current).toBe('gpt-5');
		expect(store.selectedModel).toBe('gpt-5');

		// Sending reuses the established session rather than starting a new one.
		store.input = 'hi';
		await store.send();
		expect(client.startCalls).toHaveLength(1);
	});

	it('does not eagerly start a session for an unavailable agent', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.selectAgent('claude'); // unavailable in the mock list

		await store.prepareSession();
		expect(client.startCalls).toHaveLength(0);
		expect(store.modelPicker).toBeNull();
	});

	it('captures and answers a permission prompt', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await startChat(store, false);

		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: false,
			request: { tool: 'Write', kind: 'edit' }
		});
		expect(store.pendingPermission?.request.tool).toBe('Write');

		await store.answerPermission('allow_always');
		expect(store.pendingPermission).toBeNull();
		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'allow_always' }]);
	});

	it('allow_session answers without persisting a grant', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await startChat(store, false);

		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: false,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('allow_session');

		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'allow_session' }]);
		// This-session grants are not persisted to the daemon store.
		expect(perms.api.grant).not.toHaveBeenCalled();
		expect(perms.granted).toEqual([]);
	});

	it('always allow answers AND persists the grant for the tool', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await startChat(store, false);

		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: false,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('allow_always');

		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'allow_always' }]);
		expect(perms.api.grant).toHaveBeenCalledWith('work', 'Write');
		expect(perms.granted).toEqual(['Write']);
	});

	it('a read-only session persists no grant', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await startChat(store, true);

		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: true,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('allow_always');

		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'allow_always' }]);
		expect(perms.api.grant).not.toHaveBeenCalled();
	});

	it('deny answers deny and persists nothing', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await startChat(store, false);

		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: false,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('deny');

		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'deny' }]);
		expect(perms.api.grant).not.toHaveBeenCalled();
	});
	it('refuses an open request when the mode is switched, and saves nothing', async () => {
		const client = new MockAgentClient();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, {
			transcripts: fakeTranscripts().api,
			permissions: perms.api
		});
		await startChat(store, true);
		const ask = (requestId: string) =>
			client.emitPermission({
				sessionId: 'sess-1',
				requestId,
				readOnly: true,
				request: { tool: 'Write', kind: 'edit' }
			});
		ask('before');
		const switched = store.setReadOnly(false);
		expect(store.pendingPermission).toBeNull();
		// The old agent asks once more before it is stopped.
		ask('during');
		await switched;
		expect(store.pendingPermission).toBeNull();
		expect(client.answered).toEqual([
			{ requestId: 'before', decision: 'deny' },
			{ requestId: 'during', decision: 'deny' }
		]);
		await store.answerPermission('allow_always');
		expect(perms.api.grant).not.toHaveBeenCalled();
	});

	it('goes by the mode of the request, not of the chat', async () => {
		const client = new MockAgentClient();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, {
			transcripts: fakeTranscripts().api,
			permissions: perms.api
		});
		await startChat(store, false);
		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: true,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('allow_always');
		expect(perms.api.grant).not.toHaveBeenCalled();
	});

	it('saves nothing for a request that is no longer open, and says so', async () => {
		const client = new MockAgentClient();
		client.permissionOpen = false;
		const perms = fakePermissions();
		const store = new ChatStore('work', client, {
			transcripts: fakeTranscripts().api,
			permissions: perms.api
		});
		await startChat(store, false);
		client.emitPermission({
			sessionId: 'sess-1',
			requestId: 'req-1',
			readOnly: false,
			request: { tool: 'Write', kind: 'edit' }
		});
		await store.answerPermission('allow_always');
		expect(perms.api.grant).not.toHaveBeenCalled();
		expect(store.errorMessage).toContain('nothing was allowed');
	});

	it('shows only the requests of its own session', async () => {
		const client = new MockAgentClient();
		const store = new ChatStore('work', client, { transcripts: fakeTranscripts().api });
		await startChat(store, true);
		client.emitPermission({
			sessionId: 'sess-9',
			requestId: 'req-1',
			readOnly: true,
			request: { tool: 'Write', kind: 'edit' }
		});
		expect(store.pendingPermission).toBeNull();
		expect(client.answered).toEqual([]);
	});

	it('refuses the request and stops the agent when the session is left', async () => {
		const leave: Array<(store: ChatStore) => unknown> = [
			(store) => store.newThread(),
			(store) => store.openThread('t-1'),
			(store) => store.selectAgent('claude'),
			(store) => store.endSession()
		];
		for (const go of leave) {
			const client = new MockAgentClient();
			const store = new ChatStore('work', client, { transcripts: fakeTranscripts().api });
			await startChat(store, true);
			client.emitPermission({
				sessionId: 'sess-1',
				requestId: 'req-1',
				readOnly: true,
				request: { tool: 'Write', kind: 'edit' }
			});
			await go(store);
			expect(store.pendingPermission).toBeNull();
			expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'deny' }]);
			expect(client.stopped).toEqual(['sess-1']);
		}
	});

	/** An agent that starts when `go` is called, with a chat that prepares its session. */
	async function startingChat() {
		const client = new MockAgentClient();
		let go!: (error?: Error) => void;
		const gate = new Promise<void>((resolve, reject) => {
			go = (error) => (error ? reject(error) : resolve());
		});
		const startSession = client.startSession.bind(client);
		client.startSession = async (opts) => {
			const { sessionId } = opts as { sessionId: string };
			const result = await startSession(opts);
			await gate;
			return { ...result, sessionId };
		};
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();
		store.threads = [makeThread('t-existing', 'Old chat', 'acp-saved')];
		await store.openThread('t-existing');
		const started = () => (client.startCalls.at(-1) as { sessionId: string }).sessionId;
		const ask = (requestId: string, readOnly = true, sessionId = started()) =>
			client.emitPermission({
				sessionId,
				requestId,
				readOnly,
				request: { tool: 'Write', kind: 'edit' }
			});
		return { client, store, go, ask, started, sessionsSet };
	}

	it('shows what the agent asks while it starts', async () => {
		const { client, store, go, ask, started } = await startingChat();
		const prepare = store.prepareSession();
		await vi.waitFor(() => expect(client.startCalls).toHaveLength(1));
		ask('req-1');
		expect(store.pendingPermission?.requestId).toBe('req-1');
		// The agent is still the one that starts.
		void store.setReadOnly(false);
		expect(store.pendingPermission?.requestId).toBe('req-1');
		await store.answerPermission('allow_once');
		expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'allow_once' }]);
		go();
		await prepare;
		expect(store.sessionId).toBe(started());
	});

	it('shows what the agent asks when a model is chosen before the first message', async () => {
		const { client, store, go, ask } = await startingChat();
		go();
		await store.prepareSession();
		client.selectModel = async () => ask('req-1');
		await store.selectModel('opus');
		expect(store.pendingPermission?.requestId).toBe('req-1');
	});

	it('shows what the agent of the new mode asks while it starts', async () => {
		const { client, store, go, ask } = await startingChat();
		go();
		await store.prepareSession();
		client.setReadOnly = async () => {
			ask('old', true);
			ask('new', false);
			return { acpSessionId: null };
		};
		await store.setReadOnly(false);
		expect(store.pendingPermission?.requestId).toBe('new');
		expect(client.answered).toEqual([]);
	});

	it('stops an agent that still starts when the chat is left', async () => {
		for (const leave of ['newThread', 'endSession'] as const) {
			const { client, store, go, ask, started } = await startingChat();
			const prepare = store.prepareSession();
			await vi.waitFor(() => expect(client.startCalls).toHaveLength(1));
			ask('req-1');
			await store[leave]();
			expect(store.pendingPermission).toBeNull();
			expect(client.answered).toEqual([{ requestId: 'req-1', decision: 'deny' }]);
			expect(client.stopped).toEqual([started()]);
			// It asks again: it was not there yet when it was told to stop.
			ask('req-2');
			expect(store.pendingPermission).toBeNull();
			expect(client.stopped).toEqual([started(), started()]);
			go(new Error('the session was ended'));
			await prepare;
			expect(store.errorMessage).toBeNull();
			expect(store.sessionId).toBeNull();
		}
	});

	it('says nothing in a new chat about the start that it left', async () => {
		const { client, store, go } = await startingChat();
		store.input = 'hi';
		const send = store.send();
		await vi.waitFor(() => expect(client.startCalls).toHaveLength(1));
		store.newThread();
		go(new Error('the session was ended'));
		await send;
		expect(store.errorMessage).toBeNull();
		expect(client.prompts).toEqual([]);
	});

	it('keeps the saved session if its start fails, and lets the user try again', async () => {
		const { store, go, ask, client, sessionsSet } = await startingChat();
		store.input = 'hi';
		const send = store.send();
		await vi.waitFor(() => expect(client.startCalls).toHaveLength(1));
		ask('req-1');
		go(new Error('a request of the agent was refused'));
		await send;
		expect(store.errorMessage).toContain('was refused');
		expect(store.pendingPermission).toBeNull();
		expect(store.busy).toBe(false);
		expect(sessionsSet).toEqual([]);
		expect(store.threads[0].acp_session_id).toBe('acp-saved');
	});

	it('does not apply a later answer for an inline command that was not sent', async () => {
		const client = new MockAgentClient();
		const applied: string[] = [];
		const store = new ChatStore('work', client, {
			transcripts: fakeTranscripts().api,
			applyToEditor: (_mode, text) => applied.push(text) > 0
		});
		await store.loadAgents();
		store.start();
		const startSession = client.startSession.bind(client);
		client.startSession = async () => {
			throw new Error('it does not start');
		};
		await store.runInlineCommand({ instruction: 'shorten', selection: 'text' });
		client.startSession = startSession;
		store.input = 'hi';
		await store.send();
		client.emit('sess-1', { type: 'agent_message_delta', text: 'Hello' });
		client.emit('sess-1', { type: 'done', result: null });
		expect(applied).toEqual([]);
	});

	it('ends in the mode that was chosen last', async () => {
		const client = new MockAgentClient();
		const store = new ChatStore('work', client, { transcripts: fakeTranscripts().api });
		await startChat(store, true);
		// The second click comes while the agent is built anew.
		await Promise.all([store.setReadOnly(false), store.setReadOnly(true)]);
		expect(client.readOnlyCalls.map((call) => call.readOnly)).toEqual([false, true]);
	});


	it('seeds persisted grants from listGrants into the new session', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions(['create_note', 'append_note']);
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();

		expect(perms.api.listGrants).toHaveBeenCalledWith('work');
		const opts = client.startCalls[0] as { persistedGrants?: string[] };
		expect(opts.persistedGrants).toEqual(['create_note', 'append_note']);
	});

	it('proceeds with no seed when fetching persisted grants fails', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const perms = fakePermissions();
		perms.api.listGrants = vi.fn(async () => {
			throw new Error('daemon offline');
		});
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();

		// A grant-fetch failure must not block the session.
		expect(store.sessionId).toBe('sess-1');
		const opts = client.startCalls[0] as { persistedGrants?: string[] };
		expect(opts.persistedGrants).toEqual([]);
	});

	it('toggles read-only and forwards to a live session', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send(); // session live, readOnly defaults true

		await store.toggleReadOnly();
		expect(store.readOnly).toBe(false);
		expect(client.readOnlyCalls).toEqual([{ sessionId: 'sess-1', readOnly: false }]);
	});

	it('sets read-only explicitly and no-ops when unchanged', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send(); // session live, readOnly defaults true

		// No-op: already read-only ⇒ no forward to the session.
		await store.setReadOnly(true);
		expect(store.readOnly).toBe(true);
		expect(client.readOnlyCalls).toEqual([]);

		// Flip to read-write ⇒ forwarded once.
		await store.setReadOnly(false);
		expect(store.readOnly).toBe(false);
		expect(client.readOnlyCalls).toEqual([{ sessionId: 'sess-1', readOnly: false }]);
	});

	it('reconciles read-write toggled while an eager session start is still in flight', async () => {
		// Repro: opening the panel eagerly starts a read-only session. If the user
		// flips to read-write before that (slow) start resolves, the toggle sees a
		// null session id and cannot rebuild — so the store must reconcile once the
		// session lands, or writes hit the read-only `/mcp-ro/` endpoint.
		const client = new MockAgentClient();
		let release!: () => void;
		const gate = new Promise<void>((resolve) => {
			release = resolve;
		});
		const startSession = client.startSession.bind(client);
		client.startSession = async (opts: unknown) => {
			await gate;
			return startSession(opts);
		};
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		// Eager start begins (readOnly defaults true) but is gated mid-flight.
		const prepare = store.prepareSession();
		await store.toggleReadOnly();
		expect(store.readOnly).toBe(false);
		// No backend rebuild yet — the session id is still null.
		expect(client.readOnlyCalls).toEqual([]);

		release();
		await prepare;

		expect(store.sessionId).toBe('sess-1');
		expect(client.startCalls[0]).toMatchObject({ readOnly: true });
		// The store reconciled the scope to match the visible toggle.
		expect(client.readOnlyCalls).toEqual([{ sessionId: 'sess-1', readOnly: false }]);
	});

	it.each([
		['new models', 'c', 'c', 'c'],
		['no models', null, null, null],
		['nothing, from an older app', undefined, 'a', 'a']
	])('takes the models of the agent for the new mode: %s', async (_name, current, shown, own) => {
		const list = (id: string) => ({ realModels: true, current: id, options: [{ id, name: id }] });
		const client = new MockAgentClient();
		client.models = list('a');
		client.setReadOnly = async () => ({
			acpSessionId: null,
			...(current === undefined ? {} : { models: current === null ? null : list(current) })
		});
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();
		await store.setReadOnly(false);
		expect(store.modelPicker?.current ?? null).toBe(shown);
		expect(store.selectedModel).toBe(own);
		expect(client.modelCalls).toEqual([]);
	});

	it('says so if the agent for the new mode does not offer the chosen model', async () => {
		const list = (...ids: string[]) => ({
			realModels: true,
			current: ids[0],
			options: ids.map((id) => ({ id, name: id }))
		});
		const client = new MockAgentClient();
		client.models = list('a', 'b');
		let models = list('c', 'b');
		client.setReadOnly = async () => ({ acpSessionId: null, models });
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();
		await store.selectModel('b');
		await store.setReadOnly(false);
		expect(store.selectedModel).toBe('b');
		expect(client.modelCalls.map((call) => call.value)).toEqual(['b', 'b']);
		models = list('c');
		await store.setReadOnly(true);
		expect(store.selectedModel).toBe('c');
		expect(store.errorMessage).toContain('"b"');
		expect(client.modelCalls).toHaveLength(2);
	});

	it('selects a model and forwards to a live session', async () => {
		const client = new MockAgentClient();
		client.models = {
			realModels: true,
			current: 'gpt-5',
			options: [
				{ id: 'gpt-5', name: 'GPT-5' },
				{ id: 'opus', name: 'Opus' }
			]
		};
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.input = 'hi';
		await store.send();
		expect(store.selectedModel).toBe('gpt-5');

		await store.selectModel('opus');
		expect(store.selectedModel).toBe('opus');
		expect(client.modelCalls).toEqual([{ sessionId: 'sess-1', value: 'opus' }]);
	});

	it('reopening a thread seeds the conversation and re-establishes the session lazily', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();

		await store.openThread('t-existing');
		expect(store.currentThreadId).toBe('t-existing');
		expect(store.conversation.items).toHaveLength(2);
		expect(store.sessionId).toBeNull(); // lazy
		expect(client.startCalls).toHaveLength(0);

		// Next send re-establishes the ACP session.
		store.input = 'follow up';
		await store.send();
		expect(client.startCalls).toHaveLength(1);
		expect((client.startCalls[0] as { threadId?: string }).threadId).toBe('t-existing');
	});

	it('deleting the current thread resets to a new conversation', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		store.threads = [makeThread('t1', 'one'), makeThread('t2', 'two')];
		store.currentThreadId = 't1';

		await store.deleteThread('t1');
		expect(api.deleteThread).toHaveBeenCalledWith('work', 't1');
		expect(store.threads.map((t) => t.id)).toEqual(['t2']);
		expect(store.currentThreadId).toBeNull();
	});

	it('does not send empty input or while busy', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();

		store.input = '   ';
		await store.send();
		expect(client.prompts).toHaveLength(0);
	});
});

describe('ChatStore inline commands', () => {
	it('runs an inline command and applies the final agent text on done', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const applyToEditor = vi.fn(() => true);
		const store = new ChatStore('work', client, { transcripts: api, applyToEditor });
		await store.loadAgents();
		store.start();

		await store.runInlineCommand({
			instruction: 'Rewrite the selected text.',
			selection: 'foo bar',
			applyMode: 'replace',
			activeNote: 'Notes/a.md'
		});

		// The instruction becomes the user turn; the selection rides via EditorContext.
		expect(client.prompts[0]).toMatchObject({
			sessionId: 'sess-1',
			text: 'Rewrite the selected text.',
			editor: { activeNote: 'Notes/a.md', selection: 'foo bar' }
		});

		client.emit('sess-1', { type: 'agent_message_delta', text: 'Foo ' });
		client.emit('sess-1', { type: 'agent_message_delta', text: 'Bar' });
		expect(applyToEditor).not.toHaveBeenCalled();
		client.emit('sess-1', { type: 'done', result: null });

		expect(applyToEditor).toHaveBeenCalledTimes(1);
		expect(applyToEditor).toHaveBeenCalledWith('replace', 'Foo Bar');
	});

	it('defaults the apply mode to replace', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const applyToEditor = vi.fn(() => true);
		const store = new ChatStore('work', client, { transcripts: api, applyToEditor });
		await store.loadAgents();
		store.start();

		await store.runInlineCommand({ instruction: 'Fix it.', selection: 'teh' });
		client.emit('sess-1', { type: 'agent_message_delta', text: 'the' });
		client.emit('sess-1', { type: 'done', result: null });

		expect(applyToEditor).toHaveBeenCalledWith('replace', 'the');
	});

	it('does not apply to the editor for an ordinary send', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const applyToEditor = vi.fn(() => true);
		const store = new ChatStore('work', client, { transcripts: api, applyToEditor });
		await store.loadAgents();
		store.start();

		store.input = 'just chatting';
		await store.send();
		client.emit('sess-1', { type: 'agent_message_delta', text: 'hi' });
		client.emit('sess-1', { type: 'done', result: null });

		expect(applyToEditor).not.toHaveBeenCalled();
	});

	it('ignores an inline command while busy or with no agent', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		store.start();
		// No agent selected yet.
		await store.runInlineCommand({ instruction: 'Rewrite.', selection: 'x' });
		expect(client.prompts).toHaveLength(0);
	});
});

function persona(id: string, overrides: Partial<CustomAgent> = {}): CustomAgent {
	return {
		id,
		name: id,
		description: '',
		backend: null,
		model: null,
		readOnly: false,
		body: `Body for ${id}.`,
		source: 'project',
		...overrides
	};
}

function fakeCustomizations(set: Partial<Customizations>): CustomizationsApi {
	const full: Customizations = {
		agents: set.agents ?? [],
		skills: set.skills ?? [],
		instructions: set.instructions ?? []
	};
	return { listCustomizations: vi.fn(async () => full) };
}

describe('ChatStore customizations & persona routing (#210/#212)', () => {
	it('loads discovered personas and exposes them', async () => {
		const client = new MockAgentClient();
		const customizations = fakeCustomizations({ agents: [persona('researcher')] });
		const store = new ChatStore('work', client, { customizations });
		await store.loadCustomizations();
		expect(store.personas.map((p) => p.id)).toEqual(['researcher']);
	});

	it('degrades to an empty set when discovery fails', async () => {
		const client = new MockAgentClient();
		const customizations: CustomizationsApi = {
			listCustomizations: vi.fn(async () => {
				throw new Error('network down');
			})
		};
		const store = new ChatStore('work', client, { customizations });
		await store.loadCustomizations();
		expect(store.personas).toEqual([]);
	});

	it('assembles a preamble from instructions plus the active persona', async () => {
		const client = new MockAgentClient();
		const instructions: Instruction[] = [
			{ id: 'tone', name: 'Tone', description: '', body: 'Be concise.', source: 'project' }
		];
		const customizations = fakeCustomizations({
			agents: [persona('researcher', { body: 'You research.' })],
			instructions
		});
		const store = new ChatStore('work', client, { customizations });
		await store.loadAgents();
		await store.loadCustomizations();

		// No persona yet: only the always-on instruction.
		expect(store.sessionPreamble).toBe('Be concise.');

		store.selectPersona('researcher');
		expect(store.sessionPreamble).toBe('Be concise.\n\nYou research.');
	});

	it('selecting a persona applies its backend and model', async () => {
		const client = new MockAgentClient();
		const customizations = fakeCustomizations({
			agents: [persona('coder', { backend: 'copilot', model: 'gpt-4o' })]
		});
		const store = new ChatStore('work', client, { customizations });
		await store.loadAgents();
		await store.loadCustomizations();

		store.selectPersona('coder');
		expect(store.selectedAgent).toBe('copilot');
		expect(store.selectedModel).toBe('gpt-4o');
		expect(store.activePersona?.id).toBe('coder');
	});

	it.each([
		['with a list', [{ id: 'opus', name: 'Opus' }], 'opus'],
		['without a list', null, null],
		// What an older desktop app gives. Any names are possible.
		['with a list that is not marked', [{ id: 'x#agent', name: 'Agent' }], null]
	])('says that the model of a persona is not offered, %s', async (name, options, own) => {
		const client = new MockAgentClient();
		client.models = options && { current: options[0].id, options };
		if (name === 'with a list') client.models!.realModels = true;
		const customizations = fakeCustomizations({
			agents: [persona('old', { backend: 'copilot', model: 'bypassPermissions' })]
		});
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { customizations, transcripts: api });
		await store.loadAgents();
		await store.loadCustomizations();

		store.selectPersona('old');
		await vi.waitFor(() => expect(store.sessionId).toBe('sess-1'));
		await store.prepareSession();
		await vi.waitFor(() => expect(store.errorMessage).toContain('"bypassPermissions"'));
		expect(store.selectedModel).toBe(own);
		expect(store.modelPicker?.current ?? null).toBe(own);
		expect(client.modelCalls).toEqual([]);

		// It is said once, and messages go on as usual.
		store.input = 'hi';
		await store.send();
		await store.setReadOnly(!store.readOnly);
		expect(store.errorMessage).toBeNull();
		expect(client.modelCalls).toEqual([]);
	});

	it('keeps the current agent when the persona backend is unavailable', async () => {
		const client = new MockAgentClient();
		const customizations = fakeCustomizations({
			agents: [persona('mystery', { backend: 'not-installed' })]
		});
		const store = new ChatStore('work', client, { customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.selectAgent('copilot');

		store.selectPersona('mystery');
		expect(store.selectedAgent).toBe('copilot');
		expect(store.activePersona?.id).toBe('mystery');
	});

	it('applies a persona read/write access on selection', async () => {
		const client = new MockAgentClient();
		const customizations = fakeCustomizations({
			agents: [
				persona('librarian', { readOnly: true }),
				persona('scribe', { readOnly: false })
			]
		});
		const store = new ChatStore('work', client, { customizations });
		await store.loadAgents();
		await store.loadCustomizations();

		// readOnly defaults true; a read-write persona flips it to false.
		store.selectPersona('scribe');
		expect(store.readOnly).toBe(false);

		// A read-only persona sets it back to true.
		store.selectPersona('librarian');
		expect(store.readOnly).toBe(true);
	});

	it('keeps the current agent when the persona backend is detected but unavailable', async () => {
		// 'claude' is in the mock agent list but available: false (line 40). A
		// persona referencing it must NOT switch to it, else prepareSession
		// early-returns and the next send runs against an uninstalled agent.
		const client = new MockAgentClient();
		const customizations = fakeCustomizations({
			agents: [persona('cross-machine', { backend: 'claude' })]
		});
		const store = new ChatStore('work', client, { customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.selectAgent('copilot');

		store.selectPersona('cross-machine');
		expect(store.selectedAgent).toBe('copilot');
		expect(store.activePersona?.id).toBe('cross-machine');
	});

	it('passes the assembled preamble to startSession', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const customizations = fakeCustomizations({
			agents: [persona('researcher', { body: 'You research.' })]
		});
		const store = new ChatStore('work', client, { transcripts: api, customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.start();
		store.selectPersona('researcher');

		store.input = 'find related notes';
		await store.send();

		const opts = client.startCalls[0] as { preamble?: string | null };
		expect(opts.preamble).toBe('You research.');
	});

	it('routes a leading @persona mention: switches and strips the mention', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const customizations = fakeCustomizations({ agents: [persona('researcher')] });
		const store = new ChatStore('work', client, { transcripts: api, customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.start();

		store.input = '@researcher summarize the vault';
		await store.send();

		expect(store.activePersona?.id).toBe('researcher');
		expect(client.prompts[0]?.text).toBe('summarize the vault');
	});

	it('treats a bare @persona mention as a switch with no message sent', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const customizations = fakeCustomizations({ agents: [persona('researcher')] });
		const store = new ChatStore('work', client, { transcripts: api, customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.start();

		store.input = '@researcher';
		await store.send();

		expect(store.activePersona?.id).toBe('researcher');
		expect(client.prompts).toHaveLength(0);
		expect(store.input).toBe('');
	});

	it('leaves an unknown @mention as ordinary message text', async () => {
		const client = new MockAgentClient();
		const { api } = fakeTranscripts();
		const customizations = fakeCustomizations({ agents: [persona('researcher')] });
		const store = new ChatStore('work', client, { transcripts: api, customizations });
		await store.loadAgents();
		await store.loadCustomizations();
		store.start();

		store.input = '@nobody hello there';
		await store.send();

		expect(store.activePersona).toBeNull();
		expect(client.prompts[0]?.text).toBe('@nobody hello there');
	});

	it('persists the agent-side ACP sessionId onto a freshly created thread (#262)', async () => {
		const client = new MockAgentClient();
		client.acpSessionId = 'acp-fresh';
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		store.input = 'hello';
		await store.send();

		expect(store.currentThreadId).toBe('t-new-1');
		expect(sessionsSet).toContainEqual({ threadId: 't-new-1', acpSessionId: 'acp-fresh' });
		expect(store.threads.find((t) => t.id === 't-new-1')?.acp_session_id).toBe('acp-fresh');
	});

	it('resumes a reopened thread by passing its saved ACP sessionId (#262)', async () => {
		const client = new MockAgentClient();
		client.acpSessionId = 'acp-old'; // agent replays the same id on resume
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.threads = [makeThread('t-existing', 'Old chat', 'acp-old')];

		await store.openThread('t-existing');
		store.input = 'follow-up';
		await store.send();

		expect(client.startCalls[0]).toMatchObject({ resumeAcpSessionId: 'acp-old' });
		// The id was already recorded, so no redundant persist.
		expect(sessionsSet).toHaveLength(0);
	});

	it('re-links a thread when resume falls back to a new session id (#262)', async () => {
		const client = new MockAgentClient();
		client.acpSessionId = 'acp-new'; // load failed agent-side → fresh session id
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.threads = [makeThread('t-existing', 'Old chat', 'acp-stale')];

		await store.openThread('t-existing');
		store.input = 'follow-up';
		await store.send();

		expect(client.startCalls[0]).toMatchObject({ resumeAcpSessionId: 'acp-stale' });
		expect(sessionsSet).toContainEqual({ threadId: 't-existing', acpSessionId: 'acp-new' });
		expect(store.threads.find((t) => t.id === 't-existing')?.acp_session_id).toBe('acp-new');
	});

	it('discards an in-flight session start after a thread switch instead of mis-binding it (#262)', async () => {
		const client = new MockAgentClient();
		client.acpSessionId = 'acp-eager';
		let release!: () => void;
		const gate = new Promise<void>((resolve) => {
			release = resolve;
		});
		const orig = client.startSession.bind(client);
		let entered = false;
		client.startSession = async (opts: unknown) => {
			entered = true;
			await gate;
			return orig(opts);
		};
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.threads = [makeThread('t-existing', 'Old chat', 'acp-existing')];
		store.start();

		// Eager start begins with no thread, then the user opens a different thread
		// before it resolves.
		const prepare = store.prepareSession();
		await vi.waitFor(() => expect(entered).toBe(true));
		await store.openThread('t-existing');
		release();
		await prepare;

		// The stale eager session must NOT be bound to the reopened thread, and the
		// reopened thread keeps its own saved id.
		expect(sessionsSet).not.toContainEqual({ threadId: 't-existing', acpSessionId: 'acp-eager' });
		expect(store.threads.find((t) => t.id === 't-existing')?.acp_session_id).toBe('acp-existing');
		// The orphaned agent process is stopped.
		expect(client.stopped).toContain('sess-1');
		// No live session leaked onto the store from the discarded start.
		expect(store.sessionId).toBeNull();
	});

	it('re-binds the thread to the rebuilt session id when read-only is toggled (#262)', async () => {
		const client = new MockAgentClient();
		client.acpSessionId = 'acp-initial';
		client.readOnlyAcpSessionId = 'acp-after-toggle';
		const { api, sessionsSet } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		store.start();

		store.input = 'hello';
		await store.send(); // creates t-new-1, binds acp-initial

		await store.setReadOnly(false);

		expect(client.readOnlyCalls).toEqual([{ sessionId: 'sess-1', readOnly: false }]);
		expect(sessionsSet).toContainEqual({ threadId: 't-new-1', acpSessionId: 'acp-after-toggle' });
		expect(store.threads.find((t) => t.id === 't-new-1')?.acp_session_id).toBe('acp-after-toggle');
	});
});

describe('commands that the agent runs from the vault', () => {
	async function openStore() {
		const client = new MockAgentClient();
		client.folderCommands = ['.github/hooks/a.json'];
		const { api } = fakeTranscripts();
		const store = new ChatStore('work', client, { transcripts: api });
		await store.loadAgents();
		await store.prepareSession();
		return { client, store };
	}

	it('are known before the first message, also of the next chat', async () => {
		const { client, store } = await openStore();
		expect(client.prompts).toEqual([]);
		expect(store.folderCommands).toEqual(['.github/hooks/a.json']);
		store.newThread();
		expect(store.sessionId).toBeNull();
		expect(store.folderCommands).toEqual(['.github/hooks/a.json']);
		// They are looked for again when a session starts.
		client.folderCommands = undefined;
		await store.prepareSession();
		expect(store.folderCommands).toEqual([]);
	});

	it('are looked for again when the mode changes', async () => {
		const { client, store } = await openStore();
		client.folderCommands = ['.github/hooks/new.json'];
		client.folderCommandsIncomplete = true;
		await store.setReadOnly(false);
		expect(store.folderCommands).toEqual(['.github/hooks/new.json']);
		expect(store.folderCommandsIncomplete).toBe(true);
		// An older desktop app says nothing about them here.
		client.folderCommands = undefined;
		client.folderCommandsIncomplete = undefined;
		await store.setReadOnly(true);
		expect(store.folderCommands).toEqual(['.github/hooks/new.json']);
		expect(store.folderCommandsIncomplete).toBe(true);
		client.folderCommands = [];
		await store.setReadOnly(false);
		expect(store.folderCommands).toEqual([]);
		expect(store.folderCommandsIncomplete).toBe(false);
	});

	it('are looked for again after a stop', async () => {
		const { client, store } = await openStore();
		client.folderCommandsIncomplete = true;
		store.input = 'hello';
		await store.send();
		await store.stop();
		client.folderCommands = [];
		store.input = 'again';
		await store.send();
		expect(client.startCalls).toHaveLength(2);
		expect(store.folderCommands).toEqual([]);
		expect(store.folderCommandsIncomplete).toBe(true);
	});

	it('are not shown for another agent', async () => {
		const { client, store } = await openStore();
		client.folderCommandsIncomplete = true;
		await store.setReadOnly(false);
		store.selectAgent('claude');
		expect(store.folderCommands).toEqual([]);
		expect(store.folderCommandsIncomplete).toBe(false);
	});

	it('are not shown for the other agent of a persona', async () => {
		const { store } = await openStore();
		store.agents = store.agents.map((agent) => ({ ...agent, available: true }));
		const persona = { id: 'p', name: 'P', readOnly: true, backend: 'copilot', model: null };
		const other = { ...persona, id: 'q', backend: 'claude' };
		store.customizations = {
			...store.customizations,
			agents: [persona, other] as unknown as typeof store.customizations.agents
		};
		store.selectPersona('p');
		expect(store.folderCommands).toEqual(['.github/hooks/a.json']);
		store.selectPersona('q');
		expect(store.folderCommands).toEqual([]);
	});
});

/** A desktop app that can stay at a point until `goOn`, where the agent may also ask. */
class SlowDesktop extends MockAgentClient {
	/** The agents that run or start, by the session. */
	agents = new Map<string, { readOnly: boolean; model: string; agent: string }>();
	/** Those that are not there yet, which get no commands. */
	private starting = new Set<string>();
	private ended = new Set<string>();
	/** What an agent does, which ends with it. */
	private ends = new Map<string, Array<(error: Error) => void>>();
	private open = new Map<string, { sessionId: string; answer: (allowed: boolean) => void }>();
	private choices = new Map<string, Promise<void>>();
	private go: Array<() => void> = [];
	private requests = 0;
	/** The point to stay at, and whether the agent asks there. */
	hold: { point: 'start' | 'mode' | 'model' | 'turn'; asks: boolean } | null = null;
	reached = false;
	onPrompt: () => void = () => {};

	goOn(): void {
		this.hold = null;
		for (const go of this.go) go();
	}

	override async listAgents(): Promise<AgentInfo[]> {
		return ['copilot', 'claude'].map((id) => ({ id, name: id, available: true }));
	}

	private async stay(point: string, sessionId: string): Promise<void> {
		if (this.hold?.point !== point) return;
		const { asks } = this.hold;
		this.hold = null;
		const ended = new Promise<void>((_, reject) =>
			this.ends.set(sessionId, [...(this.ends.get(sessionId) ?? []), reject])
		);
		const free = new Promise<void>((resolve, reject) => {
			// Only an answer helps if it asks.
			if (!asks) return void this.go.push(resolve);
			const requestId = `req-${(this.requests += 1)}`;
			const answer = (allowed: boolean) => {
				if (allowed || point !== 'model') resolve();
				else reject(new Error('the model was refused'));
			};
			this.open.set(requestId, { sessionId, answer });
			this.emitPermission({
				sessionId,
				requestId,
				readOnly: this.agents.get(sessionId)!.readOnly,
				request: { tool: 'Write', kind: 'edit' }
			});
		});
		this.reached = true;
		await Promise.race([free, ended]);
	}

	private async startUp(point: string, sessionId: string): Promise<void> {
		this.starting.add(sessionId);
		await this.stay(point, sessionId);
		this.starting.delete(sessionId);
	}

	override async startSession(opts: unknown): Promise<StartSessionResult> {
		const { sessionId, readOnly, agent } = opts as {
			sessionId: string;
			readOnly: boolean;
			agent: string;
		};
		this.startCalls.push(opts);
		if (this.ended.has(sessionId)) throw new Error('ended before');
		this.agents.set(sessionId, { readOnly, model: 'a', agent });
		await this.startUp('start', sessionId);
		const options = ['a', 'b', 'c'].map((id) => ({ id, name: id }));
		return { sessionId, models: { realModels: true, current: 'a', options }, acpSessionId: `acp-${sessionId}` };
	}

	override async setReadOnly(sessionId: string, readOnly: boolean): Promise<ModeChangeResult> {
		const { agent } = this.running(sessionId);
		this.endAgent(sessionId);
		this.agents.set(sessionId, { readOnly, model: 'a', agent });
		await this.startUp('mode', sessionId);
		return { acpSessionId: `acp-${sessionId}-${readOnly}` };
	}

	override async selectModel(sessionId: string, value: string): Promise<void> {
		const agent = this.running(sessionId);
		// One after the other.
		const before = this.choices.get(sessionId);
		const choice = (async () => {
			await before?.catch(() => {});
			await this.stay('model', sessionId);
			if (this.agents.get(sessionId) !== agent) throw new Error('the session was ended');
			agent.model = value;
		})();
		this.choices.set(sessionId, choice);
		await choice;
	}

	override async sendPrompt(sessionId: string, text: string): Promise<void> {
		this.running(sessionId);
		this.prompts.push({ sessionId, text });
		this.onPrompt();
		void this.stay('turn', sessionId).then(
			() => {
				this.emit(sessionId, { type: 'agent_message_delta', text: `to ${text}` });
				this.emit(sessionId, { type: 'done', result: null });
			},
			() => {}
		);
	}

	override async answerPermission(requestId: string, decision: PermissionDecision) {
		this.answered.push({ requestId, decision });
		this.open.get(requestId)?.answer(decision !== 'deny');
		return this.open.delete(requestId);
	}

	override async stop(sessionId: string): Promise<void> {
		this.stopped.push(sessionId);
		this.ended.add(sessionId);
		this.endAgent(sessionId);
	}

	/** With its turn, its requests, and the commands that wait for it. */
	private endAgent(sessionId: string): void {
		this.agents.delete(sessionId);
		this.choices.delete(sessionId);
		for (const [id, request] of this.open) {
			if (request.sessionId === sessionId) this.open.delete(id);
		}
		for (const end of this.ends.get(sessionId) ?? []) end(new Error('the session was ended'));
		this.ends.delete(sessionId);
	}

	private running(sessionId: string) {
		const agent = this.agents.get(sessionId);
		if (!agent) throw new Error(`no such session '${sessionId}'`);
		if (this.starting.has(sessionId)) throw new Error('the agent still starts');
		return agent;
	}
}

describe('every action in every phase of a session', () => {
	const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

	async function openChat() {
		const client = new SlowDesktop();
		const { api, appended } = fakeTranscripts();
		const perms = fakePermissions();
		const store = new ChatStore('work', client, { transcripts: api, permissions: perms.api });
		await store.loadThreads();
		await store.loadAgents();
		store.start();
		/** Lets a call of the daemon wait until `goOn`. */
		const holdBack = (mock: unknown) => {
			const { goOn } = client;
			const gate = new Promise<void>((resolve) => {
				client.goOn = () => {
					resolve();
					goOn.call(client);
				};
			});
			const fn = mock as ReturnType<typeof vi.fn>;
			const original = fn.getMockImplementation() as (...args: unknown[]) => unknown;
			fn.mockImplementationOnce(async (...args: unknown[]) => {
				client.reached = true;
				await gate;
				return original(...args);
			});
		};
		const send = (text: string) => {
			store.input = text;
			return store.send();
		};
		const hold = (point: 'start' | 'mode' | 'model' | 'turn', asks: boolean) => {
			client.hold = { point, asks };
		};
		const errors: unknown[] = [];
		/** What the panel calls without waiting for it. */
		const begin = (work: Promise<unknown>) => void work.catch((error) => errors.push(error));
		return { client, store, api, perms, appended, holdBack, hold, send, begin, errors };
	}
	type Chat = Awaited<ReturnType<typeof openChat>>;

	/** What has begun when the action comes. Those with `first` have sent that message. */
	const phases: Record<string, (chat: Chat) => unknown> = {
		'no session': () => {},
		'the grants are read': ({ store, holdBack, perms, begin }) => {
			holdBack(perms.api.listGrants);
			begin(store.prepareSession());
		},
		'the agent starts': ({ store, hold, begin }) => {
			hold('start', false);
			begin(store.prepareSession());
		},
		'the agent asks at the start': ({ store, hold, begin }) => {
			hold('start', true);
			begin(store.prepareSession());
		},
		'first: the thread is made': ({ send, holdBack, api, begin }) => {
			holdBack(api.createThread);
			begin(send('first'));
		},
		'first: the message is saved': ({ send, holdBack, api, begin }) => {
			holdBack(api.appendMessage);
			begin(send('first'));
		},
		'first: the agent starts': ({ send, hold, begin }) => {
			hold('start', false);
			begin(send('first'));
		},
		'first: the agent asks at the start': ({ send, hold, begin }) => {
			hold('start', true);
			begin(send('first'));
		},
		'no message yet': ({ store }) => store.prepareSession(),
		'first: the turn runs': ({ send, hold, begin }) => {
			hold('turn', false);
			begin(send('first'));
		},
		'first: the agent asks in the turn': ({ send, hold, begin }) => {
			hold('turn', true);
			begin(send('first'));
		},
		'the mode changes': async ({ store, hold, begin }) => {
			await store.prepareSession();
			hold('mode', false);
			begin(store.setReadOnly(false));
		},
		'the new mode asks': async ({ store, hold, begin }) => {
			await store.prepareSession();
			hold('mode', true);
			begin(store.setReadOnly(false));
		},
		'first: the mode changes': async ({ store, hold, send, begin }) => {
			await store.prepareSession();
			hold('mode', true);
			begin(store.setReadOnly(false));
			begin(send('first'));
		},
		'the choice of a model asks': async ({ store, hold, begin }) => {
			await store.prepareSession();
			hold('model', true);
			begin(store.selectModel('b'));
		},
		'another choice of a model asks': async ({ store, hold, begin }) => {
			await store.prepareSession();
			await store.selectModel('b');
			hold('model', true);
			begin(store.selectModel('c'));
		},
		'the model asks in the new mode': async ({ store, hold, begin }) => {
			await store.prepareSession();
			await store.selectModel('b');
			hold('model', true);
			begin(store.setReadOnly(false));
		}
	};

	/** The model that the agent asks about, and the one that it has until then. */
	const models: Record<string, [string, string]> = {
		'the choice of a model asks': ['b', 'a'],
		'another choice of a model asks': ['c', 'b'],
		'the model asks in the new mode': ['b', 'a']
	};

	/** The ones that end what runs, except `stop` where there is nothing to stop. */
	const leaving: Record<string, (chat: Chat) => unknown> = {
		stop: ({ store }) => store.stop(),
		'new chat': ({ store }) => store.newThread(),
		'open another chat': ({ store }) => store.openThread('t-existing'),
		'delete the chat': ({ store }) => store.deleteThread(store.currentThreadId ?? 't-existing'),
		'choose another agent': ({ store }) => store.selectAgent('claude'),
		'end the session': ({ store }) => store.endSession()
	};
	const staying: Record<string, (chat: Chat) => unknown> = {
		nothing: () => {},
		allow: ({ store }) => store.answerPermission('allow_once'),
		refuse: ({ store }) => store.answerPermission('deny'),
		'change the mode': ({ store }) => store.toggleReadOnly(),
		'choose a model': ({ store }) => store.selectModel('c'),
		'send a message': ({ send }) => send('second')
	};
	const table = <T>(actions: Record<string, unknown>, last: T[]) =>
		Object.keys(phases).flatMap((phase) =>
			Object.keys(actions).flatMap((name) =>
				last.map((value): [string, string, T] => [phase, name, value])
			)
		);

	async function reach(phase: string): Promise<Chat> {
		const chat = await openChat();
		await phases[phase](chat);
		if (!['no session', 'no message yet'].includes(phase)) {
			await vi.waitFor(() => expect(chat.client.reached).toBe(true));
		}
		return chat;
	}

	/** Only the agent of the chat runs, as the chat shows it, and a message gets to it. */
	async function expectToWork({ client, store, send, appended, errors }: Chat): Promise<void> {
		expect(errors).toEqual([]);
		expect(store.pendingPermission).toBeNull();
		expect(store.busy).toBe(false);
		expect(store.errorMessage).toBeNull();
		expect([...client.agents.keys()]).toEqual(store.sessionId ? [store.sessionId] : []);
		await send('last');
		await settle();
		expect(client.prompts.at(-1)).toEqual({ sessionId: store.sessionId, text: 'last' });
		expect(appended.slice(-2).map(({ threadId, content }) => [threadId, content])).toEqual([
			[store.currentThreadId, 'last'],
			[store.currentThreadId, 'to last']
		]);
		expect([...client.agents.entries()]).toEqual([
			[
				store.sessionId,
				{ readOnly: store.readOnly, model: store.selectedModel, agent: store.selectedAgent }
			]
		]);
		expect(store.busy).toBe(false);
		expect(store.errorMessage).toBeNull();
	}

	it.each(table(leaving, ['later', 'at once']))('%s: %s, next message %s', async (phase, name, next) => {
		const chat = await reach(phase);
		const { client, store, appended, api } = chat;
		const first = phase.startsWith('first');
		const goesOn = name === 'delete the chat' && !store.currentThreadId;
		const keepsAgent =
			goesOn || (name === 'stop' && !store.busy && !/agent (starts|asks)/.test(phase));
		const before = [...client.agents.keys()];
		const sent = client.prompts.length;
		const starts = client.startCalls.length;
		const left = leaving[name](chat);
		if (!keepsAgent) {
			// At once, without waiting for anything that is slow.
			if (name !== 'delete the chat') {
				expect(store.pendingPermission).toBeNull();
				expect(store.busy).toBe(false);
			}
		}
		if (name === 'delete the chat') await left;
		// While everything slow is still on its way.
		const atOnce = next === 'at once';
		if (atOnce) chat.begin(chat.send('second'));
		await settle();
		if (!keepsAgent) for (const id of before) expect(client.stopped).toContain(id);
		await left;
		client.goOn();
		await store.answerPermission('allow_once');
		await settle();
		if (!keepsAgent) {
			const texts = client.prompts.slice(sent).map((prompt) => prompt.text);
			expect(texts).toEqual(atOnce ? ['second'] : []);
			// Only another agent is prepared at once.
			const more = atOnce || name === 'choose another agent' ? 1 : 0;
			expect(client.startCalls).toHaveLength(starts + more);
		}
		if (atOnce && !store.pendingPermission && client.prompts.at(-1)?.text === 'second') {
			const saved = appended.find((message) => message.content === 'second');
			expect(saved?.threadId).toBe(store.currentThreadId);
			expect(store.conversation.items.at(-1)).toMatchObject({ text: 'to second' });
		}
		if (first && name === 'stop' && !atOnce) {
			expect(store.currentThreadId).toBe('t-new-1');
			expect(appended).toEqual([{ threadId: 't-new-1', role: 'user', content: 'first' }]);
		}
		if (name === 'new chat' && !atOnce) expect(store.currentThreadId).toBeNull();
		if (name === 'open another chat') expect(store.currentThreadId).toBe('t-existing');
		await expectToWork(chat);
		if (first && name === 'stop' && !atOnce) expect(api.createThread).toHaveBeenCalledTimes(1);
	});

	const answers: PermissionDecision[] = ['allow_once', 'deny'];
	it.each(table(staying, answers))('%s: %s, then %s', async (phase, name, answer) => {
		const chat = await reach(phase);
		const { client, store } = chat;
		const asked = phase in models;
		const [wanted, old] = models[phase] ?? ['a', 'a'];
		client.onPrompt = () => expect(store.busy).toBe(true);
		const readOnly = store.readOnly !== (name === 'change the mode');
		const wasBusy = store.busy;
		const done = staying[name](chat);
		await settle();
		// An agent of the other mode is stopped, and the one that takes its place asks no more.
		client.goOn();
		await store.answerPermission(answer);
		await done;
		await settle();
		// A newer choice counts, and a new agent gets the choice that the old one did not answer.
		// Where the mode still changes, the agent that asks stays until it has its answer.
		const denied = ['nothing', 'send a message'].includes(name) ||
			(name === 'change the mode' && phase === 'the model asks in the new mode');
		const refused = asked && (name === 'refuse' || (answer === 'deny' && denied));
		if (refused) {
			expect(store.errorMessage).toBe('the model was refused');
			store.errorMessage = null;
		}
		const model = name === 'choose a model' ? 'c' : refused ? old : wanted;
		const texts = client.prompts.map((prompt) => prompt.text);
		const sent = name === 'send a message' && !wasBusy ? ['second'] : [];
		expect(texts).toEqual(phase.startsWith('first') ? ['first'] : sent);
		expect(client.stopped).toEqual([]);
		expect(store.readOnly).toBe(readOnly);
		await expectToWork(chat);
		expect(store.selectedModel).toBe(model);
		store.newThread();
		await expectToWork(chat);
		expect(store.selectedModel).toBe(model);
	});

	it('shows the chat that was opened last', async () => {
		const { client, store, api, holdBack } = await openChat();
		holdBack(api.listMessages);
		const opened = store.openThread('t-existing');
		store.newThread();
		client.goOn();
		await opened;
		expect(store.conversation.items).toEqual([]);
	});

	it('says nothing in a new chat about an answer in the old one', async () => {
		const { client, store, hold, send } = await openChat();
		hold('turn', true);
		await send('first');
		let reply!: (open: boolean) => void;
		client.answerPermission = () => new Promise((resolve) => (reply = resolve));
		const answered = store.answerPermission('allow_once');
		store.newThread();
		reply(false);
		await answered;
		expect(store.errorMessage).toBeNull();
	});

	it('does not apply a later answer for an inline command that was stopped', async () => {
		const client = new SlowDesktop();
		const applied: string[] = [];
		const store = new ChatStore('work', client, {
			transcripts: fakeTranscripts().api,
			applyToEditor: (_mode, text) => applied.push(text) > 0
		});
		await store.loadAgents();
		store.start();
		client.hold = { point: 'turn', asks: false };
		await store.runInlineCommand({ instruction: 'shorten', selection: 'text' });
		await store.stop();
		store.input = 'hi';
		await store.send();
		await settle();
		expect(client.prompts.map((prompt) => prompt.text)).toEqual(['shorten', 'hi']);
		expect(applied).toEqual([]);
	});

	it.each(Object.keys(phases))('%s: leave the panel', async (phase) => {
		const chat = await reach(phase);
		const { client, store } = chat;
		void store.endSession();
		store.dispose();
		await settle();
		client.goOn();
		await settle();
		void store.prepareSession();
		await settle();
		expect([...client.agents.keys()]).toEqual([]);
	});
});
