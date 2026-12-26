/**
 * Orchestration store for the agent chat panel. Coordinates three things:
 *
 * 1. the {@link AgentClient} transport (Tauri IPC in the app, a fake in tests),
 * 2. the per-vault transcript store over HTTP (persistence + reopen), and
 * 3. the pure {@link reduce} conversation reducer (streaming render).
 *
 * Dependencies are injected so the orchestration is unit-testable without a
 * DOM, Tauri, or a running daemon. Reactive fields use `$state`; derived values
 * are plain getters (the codebase tests `.svelte.ts` stores by stubbing
 * `$state` as identity, so we avoid `$derived`).
 */

import * as transcriptApi from '../api/transcripts.ts';
import type { Thread } from '../api/transcripts.ts';
import * as permissionApi from '../api/permissions.ts';
import * as customizationApi from '../api/customizations.ts';
import {
	emptyCustomizations,
	type Customizations,
	type CustomAgent
} from '../api/customizations.ts';
import { assembleSessionPreamble, parseAgentMention } from './persona.ts';
import { createNote as createVaultNote } from '../api/notes.ts';
import type { ApplyMode } from '../editor/apply-output.ts';
import { formatTranscriptMarkdown } from './transcript-format.ts';
import type { AgentClient, PermissionEvent } from './agent-client.ts';
import {
	emptyConversation,
	fromMessages,
	reduce,
	type ConversationState,
	type MessageItem
} from './conversation.ts';
import type {
	AgentEvent,
	AgentInfo,
	EditorContext,
	ModelPicker,
	PermissionDecision,
	ModeChangeResult,
	StartSessionResult
} from './types.ts';

/** The subset of the transcript API the store needs; injectable for tests. */
export interface TranscriptApi {
	listThreads(vault: string): Promise<Thread[]>;
	createThread(
		vault: string,
		title: string,
		agent?: string | null,
		model?: string | null
	): Promise<Thread>;
	listMessages(
		vault: string,
		threadId: string
	): Promise<Array<{ role: 'user' | 'agent' | 'system'; content: string; created_at?: string }>>;
	appendMessage(
		vault: string,
		threadId: string,
		role: 'user' | 'agent' | 'system',
		content: string
	): Promise<unknown>;
	deleteThread(vault: string, threadId: string): Promise<void>;
	renameThread(vault: string, threadId: string, title: string): Promise<Thread>;
	setThreadSession(vault: string, threadId: string, acpSessionId: string | null): Promise<Thread>;
}

/** The subset of the permission API the store needs; injectable for tests. */
export interface PermissionApi {
	listGrants(vault: string): Promise<string[]>;
	grant(vault: string, tool: string): Promise<void>;
	revoke(vault: string, tool: string): Promise<void>;
}

/** The subset of the customization API the store needs; injectable for tests. */
export interface CustomizationsApi {
	listCustomizations(vault: string): Promise<Customizations>;
}

export interface ChatStoreDeps {
	client: AgentClient;
	transcripts?: TranscriptApi;
	permissions?: PermissionApi;
	customizations?: CustomizationsApi;
	/** Reads the current break-glass setting at session start. */
	breakGlass?: () => boolean;
	/**
	 * Applies an inline command's result to the active editor (issue #195).
	 * Injected so the store stays DOM-free and testable; defaults to a no-op that
	 * reports "no editor".
	 */
	applyToEditor?: (mode: ApplyMode, text: string) => boolean;
	/**
	 * Creates a vault note (issue #190 export). Injected so the store stays
	 * API-agnostic and testable; defaults to the real notes client.
	 */
	createNote?: (
		vault: string,
		title: string,
		content: string,
		folder?: string
	) => Promise<{ path: string }>;
}

/** The list of an older desktop app can be one of modes, so it is not shown. */
function realModels(models: ModelPicker | null): ModelPicker | null {
	return models?.realModels ? models : null;
}

export class ChatStore {
	agents = $state<AgentInfo[]>([]);
	selectedAgent = $state<string | null>(null);
	sessionId = $state<string | null>(null);
	modelPicker = $state<ModelPicker | null>(null);
	selectedModel = $state<string | null>(null);
	/** Safe by default: writes are hard-denied until the user enables read-write. */
	readOnly = $state(true);
	conversation = $state<ConversationState>(emptyConversation());
	threads = $state<Thread[]>([]);
	currentThreadId = $state<string | null>(null);
	pendingPermission = $state<PermissionEvent | null>(null);
	input = $state('');
	errorMessage = $state<string | null>(null);
	/**
	 * Files in the vault with commands that the selected agent runs by itself, as found
	 * at the last start of a session. They stay for a new chat with the same agent, whose
	 * session starts only with the first message.
	 */
	folderCommands = $state<string[]>([]);
	/** Whether Notesmith could not look at everything there. */
	folderCommandsIncomplete = $state(false);

	/** Discovered custom agents (personas), skills, and instructions (#210). */
	customizations = $state<Customizations>(emptyCustomizations());
	/** The active persona id, applied as a preamble + backend/model (#212). */
	activePersonaId = $state<string | null>(null);

	private readonly transcripts: TranscriptApi;
	private readonly permissions: PermissionApi;
	private readonly customizationsApi: CustomizationsApi;
	private readonly applyToEditor: (mode: ApplyMode, text: string) => boolean;
	private readonly createNote: (
		vault: string,
		title: string,
		content: string,
		folder?: string
	) => Promise<{ path: string }>;
	private pendingInlineApply: ApplyMode | null = null;
	private unsubscribers: Array<() => void> = [];
	private sessionStartPromise: Promise<void> | null = null;
	/** The session whose agent starts. It can already ask for permission. */
	private startingSessionId: string | null = null;
	/** Sessions that were left while their agent started, until that has ended. */
	private leftStarts = new Set<string>();
	/** Counts the conversations that were shown, to notice when the user went to another. */
	private chat = 0;
	/** Counts the messages that were sent, to notice that there is a newer one. */
	private turn = 0;
	/** Whether the agent has got the message of this turn. */
	private prompted = false;
	/** The model that the user or a persona chose. Each new session gets it. */
	private chosenModel: string | null = null;
	/** Counts the choices of a model, to notice that there is a newer one. */
	private choice = 0;
	/** The model that the agent has confirmed. */
	private agentModel: string | null = null;
	/** Counts how often the agent was built anew for the other mode. */
	private builds = 0;
	/** Nobody listens any more, so no agent may start. */
	private disposed = false;
	/**
	 * Monotonic token bumped on every explicit context switch (new/open thread,
	 * agent/persona change). An in-flight {@link ensureSession} captures it and
	 * discards its result if the token has advanced by the time it resolves, so a
	 * slow session start can never bind to (or persist onto) the wrong thread or
	 * be sent to a switched-away agent (#262).
	 */
	private sessionStartGeneration = 0;
	/**
	 * The live agent-side ACP `sessionId` for the current session (#262). Set at
	 * session start and persisted onto the current thread so reopening it later
	 * resumes the conversation via `session/load`.
	 */
	private liveAcpSessionId: string | null = null;
	/** The mode that the live session has, which follows {@link readOnly}. */
	private sessionReadOnly = true;
	private modeSwitch: Promise<void> | null = null;

	constructor(
		private readonly vault: string,
		private readonly client: AgentClient,
		deps?: Partial<ChatStoreDeps>
	) {
		this.transcripts = deps?.transcripts ?? (transcriptApi as TranscriptApi);
		this.permissions = deps?.permissions ?? (permissionApi as PermissionApi);
		this.customizationsApi = deps?.customizations ?? (customizationApi as CustomizationsApi);
		this.breakGlass = deps?.breakGlass ?? (() => false);
		this.applyToEditor = deps?.applyToEditor ?? (() => false);
		this.createNote = deps?.createNote ?? createVaultNote;
	}

	private breakGlass: () => boolean;

	get available(): boolean {
		return this.client.available();
	}

	get busy(): boolean {
		return this.conversation.busy;
	}

	get currentAgentName(): string | null {
		return this.agents.find((a) => a.id === this.selectedAgent)?.name ?? this.selectedAgent;
	}

	/** Subscribe to the transport's event + permission streams. */
	start(): void {
		this.unsubscribers.push(this.client.onEvent((sid, ev) => this.handleEvent(sid, ev)));
		this.unsubscribers.push(
			this.client.onPermission((p) => {
				// Not one of a chat that was left.
				if (this.isCurrent(p.sessionId)) {
					this.pendingPermission = p;
				} else if (this.leftStarts.has(p.sessionId)) {
					// It was told to stop before it was there.
					void this.stopQuietly(p.sessionId);
				}
			})
		);
	}

	/** Whether this is the session of the chat, also while its agent starts. */
	private isCurrent(sessionId: string): boolean {
		return sessionId === (this.sessionId ?? this.startingSessionId);
	}

	dispose(): void {
		this.disposed = true;
		for (const u of this.unsubscribers) u();
		this.unsubscribers = [];
	}

	async loadAgents(): Promise<void> {
		this.agents = await this.client.listAgents();
		if (!this.selectedAgent) {
			this.selectedAgent = this.agents.find((a) => a.available)?.id ?? this.agents[0]?.id ?? null;
		}
	}

	async loadThreads(): Promise<void> {
		this.threads = await this.transcripts.listThreads(this.vault);
	}

	/**
	 * Load discovered personas/skills/instructions for this vault (#210).
	 * Resilient: a fetch failure degrades to an empty set so the panel still
	 * works without any customizations.
	 */
	async loadCustomizations(): Promise<void> {
		try {
			this.customizations = await this.customizationsApi.listCustomizations(this.vault);
		} catch {
			this.customizations = emptyCustomizations();
		}
	}

	/** Discovered personas (custom agents). */
	get personas(): CustomAgent[] {
		return this.customizations.agents;
	}

	/** The currently active persona, or `null` when none is selected. */
	get activePersona(): CustomAgent | null {
		return this.customizations.agents.find((p) => p.id === this.activePersonaId) ?? null;
	}

	/**
	 * The one-time session preamble: always-on discovered instructions plus the
	 * active persona's body (ADR 0016). `null` when there is nothing to inject.
	 */
	get sessionPreamble(): string | null {
		return assembleSessionPreamble(this.customizations.instructions, this.activePersona);
	}

	/**
	 * Switch the session's active persona (#212, session-switch routing). Applies
	 * the persona's backend agent (when discovered), model, and read-only access,
	 * and resets the session so the new preamble takes effect on the next turn.
	 * Passing `null` clears the persona (and leaves the read-only mode untouched).
	 * A persona referencing an unavailable backend keeps the current agent (the
	 * preamble still applies).
	 */
	selectPersona(id: string | null): void {
		if (id === this.activePersonaId) return;
		this.activePersonaId = id;
		const persona = this.activePersona;
		if (persona?.backend) {
			const backend = this.agents.find((a) => a.id === persona.backend && a.available);
			if (backend && backend.id !== this.selectedAgent) {
				this.selectedAgent = backend.id;
				this.noteFolderCommands({});
			}
		}
		if (persona?.model) {
			this.selectedModel = persona.model;
			this.chosenModel = persona.model;
			this.choice += 1;
		}
		// A persona carries its own read/write capability. Apply it synchronously
		// here so the fresh session below is prepared with the right scope (the
		// session reset below means there is no live session to forward to).
		if (persona) this.readOnly = persona.readOnly;
		// Persona/instructions change ⇒ fresh ACP session so the new preamble and
		// any backend/model switch take effect on the next turn.
		void this.leaveSession();
		this.modelPicker = null;
		void this.prepareSession();
	}

	selectAgent(id: string): void {
		if (id === this.selectedAgent) return;
		this.selectedAgent = id;
		this.noteFolderCommands({});
		// A different agent needs a fresh ACP session.
		void this.leaveSession();
		this.modelPicker = null;
		this.selectedModel = null;
		this.chosenModel = null;
		// Re-establish eagerly so the model picker reflects the new agent.
		void this.prepareSession();
	}

	/**
	 * Go on without the session, also if its agent still starts: refuse what it asks, stop
	 * it, and end the turn, whose last event does not arrive any more. Whoever waits for the
	 * session notices by {@link sessionStartGeneration}.
	 */
	private async leaveSession(): Promise<void> {
		this.refusePending();
		this.leaveStart();
		const sessionId = this.sessionId;
		this.sessionId = null;
		this.liveAcpSessionId = null;
		this.sessionStartPromise = null;
		this.sessionStartGeneration += 1;
		this.pendingInlineApply = null;
		if (this.busy) this.conversation = reduce(this.conversation, { type: 'done', result: null });
		if (sessionId) await this.stopQuietly(sessionId);
	}

	/** Stop an agent that still starts, which may wait for an answer. */
	private leaveStart(): void {
		const sessionId = this.startingSessionId;
		if (!sessionId) return;
		this.startingSessionId = null;
		this.leftStarts.add(sessionId);
		void this.stopQuietly(sessionId);
	}

	/** The process may be gone already. */
	private async stopQuietly(sessionId: string): Promise<void> {
		try {
			await this.client.stop(sessionId);
		} catch {
			// Nothing to clean up.
		}
	}

	/** Refuse the open request, if any, and take its card away. */
	private refusePending(): void {
		const pending = this.pendingPermission;
		if (!pending) return;
		this.pendingPermission = null;
		void Promise.resolve(this.client.answerPermission(pending.requestId, 'deny')).catch(() => {});
	}

	/** Begin a brand-new conversation (no persisted thread yet). */
	newThread(): void {
		void this.leaveSession();
		this.chat += 1;
		this.currentThreadId = null;
		this.conversation = emptyConversation();
		this.errorMessage = null;
	}

	/** Reopen a persisted thread; the ACP session is re-established lazily on send. */
	async openThread(threadId: string): Promise<void> {
		void this.leaveSession();
		this.chat += 1;
		const chat = this.chat;
		this.currentThreadId = threadId;
		this.conversation = emptyConversation();
		this.errorMessage = null;
		const messages = await this.transcripts.listMessages(this.vault, threadId);
		// Another one was opened, or a message was sent already.
		if (chat !== this.chat || this.conversation.items.length > 0) return;
		this.conversation = fromMessages(messages);
	}

	async deleteThread(threadId: string): Promise<void> {
		await this.transcripts.deleteThread(this.vault, threadId);
		this.threads = this.threads.filter((t) => t.id !== threadId);
		if (this.currentThreadId === threadId) this.newThread();
	}

	/**
	 * Fork a saved thread into a new, independently continuable thread (issue
	 * #190). Copies every prior message in order; the new thread inherits the
	 * source agent/model so the conversation can resume with the same context.
	 */
	async forkThread(threadId: string): Promise<string> {
		const source = this.threads.find((t) => t.id === threadId);
		const messages = await this.transcripts.listMessages(this.vault, threadId);
		const title = `${source?.title ?? 'Conversation'} (fork)`;
		const created = await this.transcripts.createThread(
			this.vault,
			title,
			source?.agent ?? this.selectedAgent,
			source?.model ?? this.selectedModel
		);
		for (const m of messages) {
			await this.transcripts.appendMessage(this.vault, created.id, m.role, m.content);
		}
		await this.loadThreads();
		await this.openThread(created.id);
		return created.id;
	}

	/**
	 * Export a saved thread to a markdown note in the vault (issue #190). The note
	 * carries agent/model/timestamp metadata and role-labelled messages.
	 */
	async exportThread(threadId: string): Promise<string> {
		const source = this.threads.find((t) => t.id === threadId);
		const messages = await this.transcripts.listMessages(this.vault, threadId);
		const title = source?.title?.trim() || 'Chat transcript';
		const markdown = formatTranscriptMarkdown(
			{
				title,
				agent: source?.agent ?? null,
				model: source?.model ?? null,
				created_at: source?.created_at ?? null,
				updated_at: source?.updated_at ?? null
			},
			messages
		);
		const result = await this.createNote(this.vault, title, markdown);
		return result.path;
	}

	/** The currently open persisted thread, if any. */
	private get currentThread(): Thread | undefined {
		return this.threads.find((t) => t.id === this.currentThreadId);
	}

	/**
	 * Persist the live agent-side ACP `sessionId` onto the current thread so
	 * reopening it later resumes the conversation via `session/load` (#262).
	 * No-ops when there is no thread, no live session, or the value is already
	 * recorded. Best-effort: a write failure must not break the chat, so it is
	 * swallowed (the worst case is a fresh session next time).
	 */
	private async persistAcpSessionId(): Promise<void> {
		const threadId = this.currentThreadId;
		const acpSessionId = this.liveAcpSessionId;
		if (!threadId || !acpSessionId) return;
		const thread = this.currentThread;
		if (thread?.acp_session_id === acpSessionId) return;
		try {
			await this.transcripts.setThreadSession(this.vault, threadId, acpSessionId);
			this.threads = this.threads.map((t) =>
				t.id === threadId ? { ...t, acp_session_id: acpSessionId } : t
			);
		} catch {
			// Leave the thread unlinked; a later turn or reopen retries.
		}
	}

	private noteFolderCommands(
		found: Pick<StartSessionResult, 'folderCommands' | 'folderCommandsIncomplete'>
	): void {
		this.folderCommands = found.folderCommands ?? [];
		this.folderCommandsIncomplete = found.folderCommandsIncomplete ?? false;
	}

	private async ensureSession(): Promise<void> {
		// While the agent is built anew for the other mode, there is none to prompt.
		const generation = this.sessionStartGeneration;
		if (this.modeSwitch) await this.modeSwitch;
		if (generation !== this.sessionStartGeneration) return;
		if (this.sessionId || !this.selectedAgent || this.disposed) return;
		// Dedupe concurrent starts (eager prepareSession + a quick send) so the
		// agent process is spawned at most once per session.
		if (this.sessionStartPromise) return this.sessionStartPromise;
		this.sessionStartPromise = (async () => {
			const startGeneration = this.sessionStartGeneration;
			const startedReadOnly = this.readOnly;
			// Pre-seed the session with the user's persisted "Always Allow" grants
			// for this vault (issue #189) so granted tools never re-prompt — even
			// after a daemon/app restart. Best-effort: a fetch failure must not
			// block the session, so fall back to no seed. The agent layer ignores
			// them while the session is read-only.
			let persistedGrants: string[] = [];
			try {
				persistedGrants = await this.permissions.listGrants(this.vault);
			} catch {
				persistedGrants = [];
			}
			// The user went on to something else meanwhile.
			if (startGeneration !== this.sessionStartGeneration) return;
			const sessionId = crypto.randomUUID();
			this.startingSessionId = sessionId;
			const starting = this.client.startSession({
				sessionId,
				vault: this.vault,
				agent: this.selectedAgent!,
				readOnly: startedReadOnly,
				breakGlass: this.breakGlass(),
				threadId: this.currentThreadId,
				persistedGrants,
				preamble: this.sessionPreamble,
				// Resume the conversation for a reopened thread that already has an
				// agent-side session recorded (#262); a fresh thread has none.
				resumeAcpSessionId: this.currentThread?.acp_session_id ?? null
			});
			let result: StartSessionResult;
			try {
				result = await starting;
			} catch (err) {
				// It was stopped because the user left it.
				if (startGeneration !== this.sessionStartGeneration) return;
				this.refusePending();
				throw err;
			} finally {
				this.leftStarts.delete(sessionId);
				if (this.startingSessionId === sessionId) this.startingSessionId = null;
			}
			// If the user switched thread/agent/persona while this (possibly slow)
			// start was in flight, the resolved session belongs to a stale context.
			// Discard it — binding it now would attach it to the wrong thread or
			// route prompts to a switched-away agent — and stop the orphaned agent.
			if (startGeneration !== this.sessionStartGeneration) {
				void this.stopQuietly(result.sessionId);
				return;
			}
			this.sessionId = result.sessionId;
			this.sessionReadOnly = startedReadOnly;
			this.liveAcpSessionId = result.acpSessionId;
			this.noteFolderCommands(result);
			const models = realModels(result.models);
			this.modelPicker = models;
			this.agentModel = models?.current ?? null;
			this.selectedModel = models?.current ?? this.selectedModel;
			// Link the live agent session to the current thread so reopening it
			// later resumes this conversation (#262).
			await this.persistAcpSessionId();
			if (this.sessionReadOnly === this.readOnly) {
				await this.applyModel(result.sessionId, this.agentModel);
				return;
			}
			// The session binds its MCP scope (read-only `/mcp-ro/` vs read-write
			// `/mcp/`) at start. If the user flipped the toggle while this slow
			// start was in flight, `setReadOnly` no-opped on the still-null
			// session id — so reconcile now, or writes would hit the read-only
			// endpoint despite the UI showing read-write. The reconcile rebuilds
			// under a new ACP sessionId, so re-bind the thread to it (#262).
			await this.switchMode();
		})();
		const thisStart = this.sessionStartPromise;
		try {
			await thisStart;
		} finally {
			// Only clear the dedupe slot if it is still ours: a context switch
			// (openThread/newThread/select*) may have already replaced it with a
			// newer start's promise, which must not be cleared out from under it.
			if (this.sessionStartPromise === thisStart) this.sessionStartPromise = null;
		}
	}

	/**
	 * Eagerly establish the session for the selected agent so the model picker is
	 * available before the first message. Best-effort: only attempts it for an
	 * agent that detection marked available, and swallows failures so a missing
	 * or slow agent never raises a scary error on panel open — `send()` still
	 * surfaces real errors when the user actually prompts.
	 */
	async prepareSession(): Promise<void> {
		if (this.sessionId) return;
		const agent = this.agents.find((a) => a.id === this.selectedAgent);
		if (!agent?.available) return;
		try {
			await this.ensureSession();
		} catch {
			// Leave the model picker hidden; send() will retry and surface errors.
		}
	}

	/**
	 * Send the current input as a prompt. Persists the user message first.
	 *
	 * `contextPreamble` (issue #197) is an optional block of attached references
	 * (note/folder/tag/url) that the agent resolves via its MCP read/list tools.
	 * It is prepended to the text sent to the agent ONLY — the rendered bubble and
	 * the persisted transcript keep the user's original message, so context
	 * plumbing never clutters the conversation history.
	 */
	async send(editor?: EditorContext, contextPreamble?: string): Promise<void> {
		// #212 (session-switch routing): a leading `@persona-id` matching a
		// discovered persona switches the active persona for the rest of the
		// session and is stripped from the message. A bare switch (no text after
		// the mention) just switches and stops; an unknown id is left untouched
		// and sent as ordinary text.
		const mention = parseAgentMention(this.input);
		let text = this.input.trim();
		if (mention && this.personas.some((p) => p.id === mention.id)) {
			this.selectPersona(mention.id);
			text = mention.rest;
			if (!text) {
				this.input = '';
				return;
			}
		}
		if (!text || this.busy || !this.selectedAgent) return;
		this.input = '';
		this.errorMessage = null;

		// Whether the user stopped this turn or left it. Nothing goes to an agent then.
		const generation = this.sessionStartGeneration;
		const isLeft = () => generation !== this.sessionStartGeneration;
		const chat = this.chat;
		this.turn += 1;
		const turn = this.turn;
		this.prompted = false;

		// Render the user's message immediately. ACP agents do not echo the
		// prompt back as a session/update, so the UI owns this turn's user bubble.
		this.conversation = reduce(this.conversation, { type: 'user_message', text });

		try {
			let threadId = this.currentThreadId;
			if (!threadId) {
				const title = text.length > 60 ? `${text.slice(0, 57)}…` : text;
				const thread = await this.transcripts.createThread(
					this.vault,
					title,
					this.selectedAgent,
					this.selectedModel
				);
				threadId = thread.id;
				this.threads = [thread, ...this.threads];
				// After a stop, a newer message can have another thread already.
				if (chat === this.chat && turn === this.turn) {
					this.currentThreadId = thread.id;
					// A session may already be live from eager prepareSession (started
					// before this thread existed); link it so the thread can resume (#262).
					await this.persistAcpSessionId();
				}
			}
			await this.transcripts.appendMessage(this.vault, threadId, 'user', text);
			if (isLeft()) return;
			await this.ensureSession();
			if (this.sessionId && !isLeft()) {
				const preamble = contextPreamble?.trim();
				const outgoing = preamble ? `${preamble}\n\n${text}` : text;
				this.prompted = true;
				await this.client.sendPrompt(this.sessionId, outgoing, editor);
			}
		} catch (err) {
			// The turn has ended already.
			if (isLeft()) return;
			this.errorMessage = err instanceof Error ? err.message : String(err);
			// The agent did not get the message, so nothing ends this turn. The user can try again.
			this.pendingInlineApply = null;
			this.conversation = reduce(this.conversation, { type: 'done', result: null });
		}
	}

	/**
	 * Run an inline editor command (issue #195) as a normal chat turn: the short
	 * instruction becomes the user message, the editor selection rides via
	 * {@link EditorContext.selection}, and the agent's final reply is applied back
	 * to the active editor when `done` fires. Reuses {@link send} so the turn is
	 * persisted and rendered like any other.
	 */
	async runInlineCommand(opts: {
		instruction: string;
		selection: string;
		applyMode?: ApplyMode;
		activeNote?: string | null;
	}): Promise<void> {
		if (this.busy || !this.selectedAgent) return;
		this.pendingInlineApply = opts.applyMode ?? 'replace';
		this.input = opts.instruction;
		await this.send({ activeNote: opts.activeNote ?? null, selection: opts.selection });
	}

	/**
	 * End the current turn (issue #191), also while the agent still starts or waits for an
	 * answer. This stops the agent. The next message starts it again, and loads the
	 * conversation if the agent can do that.
	 */
	async stop(): Promise<void> {
		if (!this.busy && !this.startingSessionId) return;
		await this.leaveSession();
	}

	async selectModel(value: string): Promise<void> {
		this.selectedModel = value;
		this.chosenModel = value;
		this.choice += 1;
		// An agent that starts gets it when it is there.
		if (this.sessionId && !this.modeSwitch) await this.giveModel(this.sessionId, value);
	}

	/** If the agent refuses, the choice is taken back, unless there is a newer one. */
	private async giveModel(sessionId: string, value: string): Promise<void> {
		const { builds, choice } = this;
		const isSameAgent = () => this.sessionId === sessionId && this.builds === builds;
		try {
			await this.client.selectModel(sessionId, value);
			if (isSameAgent()) this.agentModel = value;
		} catch (err) {
			// An agent that was stopped also ends here. The next one gets the choice.
			if (!isSameAgent() || this.choice !== choice) return;
			this.chosenModel = this.agentModel;
			this.selectedModel = this.agentModel;
			this.errorMessage = err instanceof Error ? err.message : String(err);
		}
	}

	/**
	 * Give a new agent the model that was chosen before, or that the persona names. If the
	 * agent does not offer it, the user is told once and the agent keeps its own.
	 */
	private async applyModel(sessionId: string, current: string | null): Promise<void> {
		const value = this.chosenModel;
		if (!value || value === current) return;
		if (!this.modelPicker?.options.some((option) => option.id === value)) {
			this.chosenModel = null;
			this.selectedModel = this.agentModel;
			this.errorMessage = `The agent does not offer "${value}" as a model, so it uses its own.`;
			return;
		}
		this.selectedModel = value;
		await this.giveModel(sessionId, value);
	}

	/**
	 * Tear down the live ACP session (if any), releasing the underlying agent
	 * subprocess (issue #262). Unlike `stop()` (issue #191's cancel-the-turn),
	 * this runs unconditionally — not just while `busy` — because it is used
	 * when this store is genuinely being discarded (panel cache eviction,
	 * app/window teardown), not to interrupt a running turn. Distinct from
	 * `dispose()`, which only detaches event listeners: a cached-but-inactive
	 * store (a background vault in the panel's per-vault cache) should keep
	 * listening for its own session's events without its process being
	 * killed, so `dispose()` alone must not stop the session. Best-effort:
	 * swallows failures since the process may already be gone.
	 */
	async endSession(): Promise<void> {
		this.modelPicker = null;
		await this.leaveSession();
	}

	async toggleReadOnly(): Promise<void> {
		await this.setReadOnly(!this.readOnly);
	}

	/**
	 * Set the read-only capability explicitly (Ask = read-only, Agent =
	 * read-write). Forwards to a live session; when the session start is still
	 * in flight the flag is reconciled once it lands (see `prepareSession`).
	 */
	async setReadOnly(value: boolean): Promise<void> {
		if (this.readOnly === value) return;
		this.readOnly = value;
		await this.switchMode();
	}

	/**
	 * Build the live session anew until its mode is the chosen one, which can
	 * change again meanwhile.
	 */
	private async switchMode(): Promise<void> {
		if (this.modeSwitch) return this.modeSwitch;
		if (!this.sessionId || this.sessionReadOnly === this.readOnly) return;
		this.modeSwitch = this.followMode();
		try {
			await this.modeSwitch;
		} finally {
			this.modeSwitch = null;
		}
	}

	private async followMode(): Promise<void> {
		while (this.sessionId && this.sessionReadOnly !== this.readOnly) {
			const sessionId = this.sessionId;
			const readOnly = this.readOnly;
			let result: ModeChangeResult;
			this.builds += 1;
			this.agentModel = this.modelPicker?.current ?? null;
			// Nor does the turn that it had go on. A message that still waits goes to the new one.
			if (this.busy && this.prompted) {
				this.pendingInlineApply = null;
				this.conversation = reduce(this.conversation, { type: 'done', result: null });
			}
			// An open card is from the agent of the other mode, which is stopped.
			this.refusePending();
			try {
				result = await this.client.setReadOnly(sessionId, readOnly);
			} catch (err) {
				// It was stopped because the user left it.
				if (this.sessionId !== sessionId) continue;
				// The old agent is stopped and there is no new one. The next turn starts one.
				void this.leaveSession();
				this.errorMessage = err instanceof Error ? err.message : String(err);
				throw err;
			}
			if (this.sessionId !== sessionId) {
				// Left meanwhile, perhaps before the new agent was there to be stopped.
				void this.stopQuietly(sessionId);
				continue;
			}
			this.sessionReadOnly = readOnly;
			// An older desktop app does not say it here. What the start found stays then.
			if (result.folderCommands) this.noteFolderCommands(result);
			// Nor does it send the models. Its own list was not shown at the start either.
			if (result.models !== undefined) {
				this.modelPicker = realModels(result.models);
				this.agentModel = this.modelPicker?.current ?? null;
				if (!this.chosenModel) this.selectedModel = this.agentModel;
			}
			// The new agent may have asked already, but the old one gets no answer any more.
			if (this.pendingPermission?.readOnly !== readOnly) this.refusePending();
			// The new agent has a fresh context under a new ACP sessionId; re-bind the
			// thread to it so a later reopen resumes the post-toggle conversation, not
			// the discarded pre-toggle one (#262). `null` means that it has no resumable
			// id — keep the prior binding rather than clearing it, since resuming the
			// (partial) pre-toggle session preserves more context than starting from
			// scratch.
			if (result.acpSessionId) {
				this.liveAcpSessionId = result.acpSessionId;
				await this.persistAcpSessionId();
			}
			// Again if another model is chosen meanwhile.
			for (let choice = -1; choice !== this.choice; ) {
				if (this.sessionId !== sessionId || this.sessionReadOnly !== this.readOnly) break;
				choice = this.choice;
				await this.applyModel(sessionId, result.models ? this.agentModel : null);
			}
		}
	}

	async answerPermission(decision: PermissionDecision): Promise<void> {
		const pending = this.pendingPermission;
		if (!pending) return;
		this.pendingPermission = null;
		const generation = this.sessionStartGeneration;
		const open = await this.client.answerPermission(pending.requestId, decision);
		if (!open) {
			if (decision !== 'deny' && generation === this.sessionStartGeneration) {
				this.errorMessage = 'The agent no longer waits for this answer, so nothing was allowed.';
			}
			return;
		}
		// "Always Allow" persists the grant to the daemon store so a future
		// session (even after a restart) is pre-seeded and never re-prompts
		// (issue #189). Best-effort: a persistence failure must never block the
		// agent, so swallow it — the in-session grant still suppresses re-prompts
		// for the rest of this session. "allow_session" suppresses for this
		// session only; "allow_once"/"deny" persist nothing. Nor does a request of a
		// read-only session, whose prompt does not offer it.
		if (decision === 'allow_always' && !pending.readOnly) {
			try {
				await this.permissions.grant(this.vault, pending.request.tool);
			} catch {
				// Swallow: persistence is best-effort, the ACP answer still applies.
			}
		}
	}

	private lastAgentMessage(): MessageItem | undefined {
		return [...this.conversation.items]
			.reverse()
			.find((i): i is MessageItem => i.kind === 'message' && i.role === 'agent');
	}

	private handleEvent(sessionId: string, event: AgentEvent): void {
		// Ignore events from a superseded session.
		if (!this.isCurrent(sessionId)) return;
		this.conversation = reduce(this.conversation, event);
		if (event.type === 'error') {
			this.errorMessage = event.message;
		}
		if (event.type === 'done' && this.currentThreadId) {
			const finalAgent = this.lastAgentMessage();
			if (finalAgent && finalAgent.text) {
				void this.transcripts
					.appendMessage(this.vault, this.currentThreadId, 'agent', finalAgent.text)
					.catch(() => {});
			}
		}
		// Apply an inline command's result to the editor. NOT gated on
		// `currentThreadId` — an inline command may run on a fresh conversation.
		if (event.type === 'done' && this.pendingInlineApply) {
			const mode = this.pendingInlineApply;
			this.pendingInlineApply = null;
			const finalAgent = this.lastAgentMessage();
			if (finalAgent && finalAgent.text) this.applyToEditor(mode, finalAgent.text);
		}
	}
}
