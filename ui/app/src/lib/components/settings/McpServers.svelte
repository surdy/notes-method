<script lang="ts">
	import { onMount } from 'svelte';
	import { createAgentClient } from '$lib/agent/agent-client';
	import type {
		CompanionMemoryData,
		McpConfigData,
		McpHeaderData,
		McpServerData
	} from '$lib/agent/types';
	import {
		createConnectionClient,
		type ConnectionCachedVaults,
		type ConnectionList
	} from '$lib/connection/connection-client';

	const client = createAgentClient();
	const connectionClient = createConnectionClient();

	let config = $state<McpConfigData>({
		servers: [],
		companionMemory: { enabled: false, serverId: null, vault: null, readOnly: true }
	});
	let saving = $state(false);
	let error = $state<string | null>(null);
	/** Why the settings are not known. What the page shows then must not be saved. */
	let unreadable = $state<string | null>(null);
	let connections = $state<ConnectionList>({ active_id: 'local', servers: [] });
	let cachedVaults = $state<ConnectionCachedVaults[]>([]);
	let refreshingVaults = $state(false);

	// Draft for the "Add MCP server" form.
	let draftId = $state('');
	let draftTransport = $state<'command' | 'url'>('command');
	let draftCommand = $state('');
	let draftArgs = $state('');
	let draftUrl = $state('');
	let draftDisplayName = $state('');

	onMount(() => {
		void Promise.all([reload(), reloadConnections()]);
	});

	async function reload() {
		try {
			config = await client.getMcpServers();
			unreadable = null;
		} catch (e) {
			config = {
				servers: [],
				companionMemory: { enabled: false, serverId: null, vault: null, readOnly: true }
			};
			unreadable = errorText(e);
		}
	}

	async function reloadConnections() {
		if (!connectionClient.available()) return;
		try {
			connections = await connectionClient.list();
			cachedVaults = await connectionClient.cachedVaults();
		} catch (e) {
			error = errorText(e);
		}
	}

	function errorText(e: unknown): string {
		return e instanceof Error ? e.message : String(e);
	}

	/** Split a whitespace-separated args string into an args array. */
	function splitArgs(text: string): string[] {
		return text.trim().length === 0 ? [] : text.trim().split(/\s+/);
	}

	/** Persist the whole `[mcp]` section, then reload to reflect what was saved. */
	async function saveConfig() {
		saving = true;
		error = null;
		try {
			await client.setMcpServers(config);
			await reload();
		} catch (e) {
			error = errorText(e);
		} finally {
			saving = false;
		}
	}

	const selectedCompanionCache = $derived(
		cachedVaults.find((entry) => entry.serverId === config.companionMemory.serverId) ?? null
	);
	const savedServerOptions = $derived(connections.servers);
	const companionVaultOptions = $derived(selectedCompanionCache?.vaults ?? []);

	function companionStatusText(status: ConnectionCachedVaults['status'] | null): string {
		switch (status) {
			case 'fresh':
				return 'Vault list is up to date.';
			case 'stale':
				return 'Using a stale cached vault list; refresh if the server changed.';
			case 'auth_error':
				return 'Saved credentials were rejected. Update the server token in Connection settings.';
			case 'unreachable':
				return 'The saved server is unreachable right now.';
			case 'missing':
				return 'No cached vaults yet. Refresh saved server vaults to populate this list.';
			default:
				return '';
		}
	}

	function setCompanionEnabled(value: boolean) {
		config.companionMemory.enabled = value;
	}

	function setCompanionServer(serverId: string) {
		config.companionMemory.serverId = serverId || null;
		const options = cachedVaults.find((entry) => entry.serverId === serverId)?.vaults ?? [];
		if (!options.includes(config.companionMemory.vault ?? '')) {
			config.companionMemory.vault = options[0] ?? null;
		}
	}

	async function refreshCompanionVaults() {
		if (!connectionClient.available()) return;
		refreshingVaults = true;
		try {
			await connectionClient.refreshCachedVaults();
			await reloadConnections();
		} catch (e) {
			error = errorText(e);
		} finally {
			refreshingVaults = false;
		}
	}

	async function saveCompanionMemory() {
		const companion = config.companionMemory;
		if (companion.enabled) {
			if (!companion.serverId) {
				error = 'Select a saved server for companion memory.';
				return;
			}
			if (!companion.vault) {
				error = 'Select a companion vault.';
				return;
			}
		}
		await saveConfig();
	}

	function setArgs(server: McpServerData, text: string) {
		server.args = splitArgs(text);
	}

	function addEnvRow(server: McpServerData) {
		server.env = [...server.env, ['', '']];
	}

	function removeEnvRow(server: McpServerData, index: number) {
		server.env = server.env.filter((_, i) => i !== index);
	}

	/**
	 * Headers of an HTTP server, tolerating payloads that predate the field.
	 * Stored values are redacted by the backend (`value: null`, `hasValue`
	 * true); leaving the value blank on save keeps the stored value.
	 */
	function headerRows(server: McpServerData): McpHeaderData[] {
		return server.headers ?? [];
	}

	function addHeaderRow(server: McpServerData) {
		server.headers = [...headerRows(server), { name: '', value: '', hasValue: false }];
	}

	function removeHeaderRow(server: McpServerData, index: number) {
		server.headers = headerRows(server).filter((_, i) => i !== index);
	}

	async function toggleEnabled(server: McpServerData, value: boolean) {
		server.enabled = value;
		await saveConfig();
	}

	async function removeServer(index: number) {
		config.servers = config.servers.filter((_, i) => i !== index);
		await saveConfig();
	}

	/** Whether a server uses the stdio (command) transport. */
	function isStdio(server: McpServerData): boolean {
		return Boolean(server.command && server.command.trim().length > 0);
	}

	async function addServer() {
		const id = draftId.trim();
		if (id.length === 0) {
			error = 'An MCP server needs an id.';
			return;
		}
		if (config.servers.some((s) => s.id === id)) {
			error = `A server with id "${id}" already exists.`;
			return;
		}
		const command = draftTransport === 'command' ? draftCommand.trim() : '';
		const url = draftTransport === 'url' ? draftUrl.trim() : '';
		if (command.length === 0 && url.length === 0) {
			error = 'Provide a command (stdio) or a URL (HTTP) for the server.';
			return;
		}
		error = null;
		const server: McpServerData = {
			id,
			command: command || null,
			args: draftTransport === 'command' ? splitArgs(draftArgs) : [],
			env: [],
			url: url || null,
			headers: [],
			displayName: draftDisplayName.trim() || null,
			enabled: true
		};
		config.servers = [...config.servers, server];
		await saveConfig();
		if (!error) {
			draftId = '';
			draftCommand = '';
			draftArgs = '';
			draftUrl = '';
			draftDisplayName = '';
			draftTransport = 'command';
		}
	}
</script>

<div class="mcp-settings">
	{#if error}
		<div class="error-banner" role="alert">{error}</div>
	{/if}
	{#if unreadable}
		<div class="error-banner" role="alert">
			{unreadable}. MCP servers can be changed here again when that is corrected.
		</div>
	{/if}

	<!-- 1. Built-in vault tools (always present, non-removable) -->
	<section class="config-section">
		<h3 class="section-title">Built-in vault tools</h3>
		<p class="section-hint">
			Every chat session exposes the active vault's notes to the agent over the daemon's MCP
			endpoint. These tools are always available and cannot be removed; read-only vs read-write
			is controlled by the chat panel's scope toggle.
		</p>
		<ul class="server-list">
			<li class="server-row">
				<span class="server-name">Notesmith vault</span>
				<span class="badge badge-ok" data-testid="builtin-status">✓ always on</span>
			</li>
		</ul>
	</section>

	<!-- 2. Companion memory vault -->
	<section class="config-section" inert={unreadable !== null}>
		<h3 class="section-title">Companion memory vault</h3>
		<p class="section-hint">
			Attach one saved server + vault beside the active work vault so embedded chat can recall
			fact memory without switching windows. The active vault still resolves through the calling
			window's daemon; this companion resolves through its selected saved connection.
		</p>

		<div class="entry-card">
			<label class="field field-toggle">
				<span class="field-label">Enable companion memory</span>
				<input
					aria-label="Enable companion memory"
					type="checkbox"
					checked={config.companionMemory.enabled}
					onchange={(e) => setCompanionEnabled(e.currentTarget.checked)}
				/>
			</label>

			<label class="field">
				<span class="field-label">Saved server</span>
				<select
					aria-label="Saved server"
					value={config.companionMemory.serverId ?? ''}
					onchange={(e) => setCompanionServer(e.currentTarget.value)}
					disabled={!config.companionMemory.enabled}
				>
					<option value="">Select a saved server…</option>
					{#each savedServerOptions as server (server.id)}
						<option value={server.id}>{server.name}</option>
					{/each}
				</select>
				<span class="field-description">
					Companion memory must point at an existing saved server from Connection settings.
				</span>
			</label>

			<label class="field">
				<span class="field-label">Companion vault</span>
				<select
					aria-label="Companion vault"
					value={config.companionMemory.vault ?? ''}
					onchange={(e) => (config.companionMemory.vault = e.currentTarget.value || null)}
					disabled={!config.companionMemory.enabled || !config.companionMemory.serverId}
				>
					<option value="">Select a cached vault…</option>
					{#each companionVaultOptions as vault}
						<option value={vault}>{vault}</option>
					{/each}
				</select>
				<div class="field-description-row">
					<span class="field-description">
						{companionStatusText(selectedCompanionCache?.status ?? null)}
					</span>
					<button
						type="button"
						class="btn btn-ghost"
						onclick={() => void refreshCompanionVaults()}
						disabled={refreshingVaults}
					>
						{refreshingVaults ? 'Refreshing…' : 'Refresh saved server vaults'}
					</button>
				</div>
			</label>

			<div class="field">
				<span class="field-label">Access mode</span>
				<div class="transport-toggle">
					<label class="radio">
						<input
							aria-label="Read-only"
							type="radio"
							name="companion-memory-access"
							checked={config.companionMemory.readOnly}
							onchange={() => (config.companionMemory.readOnly = true)}
							disabled={!config.companionMemory.enabled}
						/>
						<span>Read-only</span>
					</label>
					<label class="radio">
						<input
							aria-label="Read-write"
							type="radio"
							name="companion-memory-access"
							checked={!config.companionMemory.readOnly}
							onchange={() => (config.companionMemory.readOnly = false)}
							disabled={!config.companionMemory.enabled}
						/>
						<span>Read-write</span>
					</label>
				</div>
				<span class="field-description">
					Read-only is the default. Read-write uses the normal MCP write permission prompts,
					and still becomes read-only when the chat session itself is locked to read-only.
				</span>
			</div>

			<div class="row-actions">
				<button
					type="button"
					class="btn btn-primary"
					onclick={() => void saveCompanionMemory()}
					disabled={saving}
				>
					Save companion memory
				</button>
			</div>
		</div>
	</section>

	<!-- 3. External MCP servers -->
	<section class="config-section" inert={unreadable !== null}>
		<h3 class="section-title">External MCP servers</h3>
		<p class="section-hint">
			Add MCP servers the agent can use alongside the vault tools. Saved to your global
			<code>config.toml</code> <code>[mcp]</code> section and shared across vaults.
		</p>

		{#if config.servers.length > 0}
			{#each config.servers as server, i (server.id)}
				<div class="entry-card" data-testid="mcp-server">
					<div class="entry-head">
						<span class="entry-id">{server.displayName || server.id}</span>
						<span class="badge badge-kind">{isStdio(server) ? 'stdio' : 'http'}</span>
						<label class="entry-enabled">
							<input
								type="checkbox"
								checked={server.enabled}
								onchange={(e) => void toggleEnabled(server, e.currentTarget.checked)}
							/>
							<span>Enabled</span>
						</label>
					</div>
					{#if isStdio(server)}
						<label class="field">
							<span class="field-label">Command</span>
							<input
								type="text"
								placeholder="path or PATH-resolved program"
								value={server.command ?? ''}
								oninput={(e) => (server.command = e.currentTarget.value || null)}
							/>
						</label>
						<label class="field">
							<span class="field-label">Args (whitespace-separated)</span>
							<input
								type="text"
								placeholder="-y @modelcontextprotocol/server-filesystem"
								value={server.args.join(' ')}
								oninput={(e) => setArgs(server, e.currentTarget.value)}
							/>
						</label>
					{:else}
						<label class="field">
							<span class="field-label">URL</span>
							<input
								type="text"
								placeholder="https://tools.example.com/mcp"
								value={server.url ?? ''}
								oninput={(e) => (server.url = e.currentTarget.value || null)}
							/>
						</label>
					{/if}
					<label class="field">
						<span class="field-label">Display name</span>
						<input
							type="text"
							placeholder="optional"
							value={server.displayName ?? ''}
							oninput={(e) => (server.displayName = e.currentTarget.value || null)}
						/>
					</label>
					{#if !isStdio(server)}
						<div class="env-block">
							<span class="field-label">Headers</span>
							{#each headerRows(server) as header, hi}
								<div class="env-row">
									<input
										type="text"
										class="env-key"
										placeholder="Header"
										value={header.name}
										oninput={(e) => (header.name = e.currentTarget.value)}
									/>
									<input
										type="text"
										class="env-val"
										placeholder={header.hasValue && !header.value
											? 'value stored — leave blank to keep'
											: 'value, e.g. Bearer $MY_TOKEN'}
										value={header.value ?? ''}
										oninput={(e) => (header.value = e.currentTarget.value || null)}
									/>
									<button
										type="button"
										class="btn btn-ghost"
										onclick={() => removeHeaderRow(server, hi)}
									>
										Remove
									</button>
								</div>
							{/each}
							<button type="button" class="btn btn-ghost" onclick={() => addHeaderRow(server)}>
								Add header
							</button>
							<p class="field-description">
								Stored header values are never shown. Saving with a blank value keeps the stored
								one; remove the row to delete the header. Values support <code>$VAR</code>
								expansion, so secrets can stay in the environment.
							</p>
						</div>
					{/if}
					{#if isStdio(server)}
						<div class="env-block">
							<span class="field-label">Environment</span>
							{#each server.env as pair, ei}
								<div class="env-row">
									<input
										type="text"
										class="env-key"
										placeholder="KEY"
										value={pair[0]}
										oninput={(e) => (server.env[ei][0] = e.currentTarget.value)}
									/>
									<input
										type="text"
										class="env-val"
										placeholder="value"
										value={pair[1]}
										oninput={(e) => (server.env[ei][1] = e.currentTarget.value)}
									/>
									<button
										type="button"
										class="btn btn-ghost"
										onclick={() => removeEnvRow(server, ei)}
									>
										Remove
									</button>
								</div>
							{/each}
							<button type="button" class="btn btn-ghost" onclick={() => addEnvRow(server)}>
								Add variable
							</button>
						</div>
					{/if}
					<div class="row-actions">
						<button
							type="button"
							class="btn btn-primary"
							onclick={() => void saveConfig()}
							disabled={saving}
						>
							Save
						</button>
						<button type="button" class="btn btn-danger" onclick={() => void removeServer(i)}>
							Remove
						</button>
					</div>
				</div>
			{/each}
		{:else}
			<p class="empty">No external MCP servers configured.</p>
		{/if}

		<div class="entry-card add-card">
			<h4 class="add-title">Add MCP server</h4>
			<label class="field">
				<span class="field-label">Id</span>
				<input type="text" placeholder="filesystem" bind:value={draftId} />
			</label>
			<div class="field">
				<span class="field-label">Transport</span>
				<div class="transport-toggle">
					<label class="radio">
						<input type="radio" value="command" bind:group={draftTransport} />
						<span>Command (stdio)</span>
					</label>
					<label class="radio">
						<input type="radio" value="url" bind:group={draftTransport} />
						<span>URL (HTTP)</span>
					</label>
				</div>
			</div>
			{#if draftTransport === 'command'}
				<label class="field">
					<span class="field-label">Command</span>
					<input type="text" placeholder="npx" bind:value={draftCommand} />
				</label>
				<label class="field">
					<span class="field-label">Args (whitespace-separated)</span>
					<input
						type="text"
						placeholder="-y @modelcontextprotocol/server-filesystem ~/notes"
						bind:value={draftArgs}
					/>
				</label>
			{:else}
				<label class="field">
					<span class="field-label">URL</span>
					<input type="text" placeholder="https://tools.example.com/mcp" bind:value={draftUrl} />
				</label>
			{/if}
			<label class="field">
				<span class="field-label">Display name</span>
				<input type="text" placeholder="optional" bind:value={draftDisplayName} />
			</label>
			<div class="row-actions">
				<button
					type="button"
					class="btn btn-primary"
					onclick={() => void addServer()}
					disabled={saving}
				>
					Add server
				</button>
			</div>
		</div>
	</section>
</div>

<style>
	.mcp-settings {
		display: flex;
		flex-direction: column;
	}

	.config-section {
		padding: 1.25rem 0;
		border-bottom: 1px solid var(--border-default);
	}

	.config-section[inert] {
		opacity: 0.5;
	}

	.config-section:last-child {
		border-bottom: none;
	}

	.section-title {
		margin: 0 0 0.35rem;
		font-size: 0.95rem;
		font-weight: 600;
		color: var(--text-default);
	}

	.section-hint {
		margin: 0 0 0.85rem;
		font-size: 0.82rem;
		color: var(--text-muted);
	}

	.error-banner {
		padding: 0.6rem 0.8rem;
		background: var(--danger-bg);
		color: var(--color-danger);
		border: 1px solid var(--danger-border);
		border-radius: 6px;
		font-size: 0.85rem;
	}

	.empty {
		font-size: 0.85rem;
		color: var(--text-muted);
	}

	.server-list {
		list-style: none;
		margin: 0;
		padding: 0;
	}

	.server-row {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		padding: 0.4rem 0;
		color: var(--text-default);
	}

	.server-name {
		font-weight: 500;
	}

	.badge {
		font-size: 0.72rem;
		padding: 0.1rem 0.45rem;
		border-radius: 4px;
	}

	.badge-ok {
		color: var(--color-success);
		background: var(--success-bg);
	}

	.badge-kind {
		color: var(--text-muted);
		background: var(--bg-secondary);
		text-transform: uppercase;
		letter-spacing: 0.04em;
	}

	.row-actions {
		display: flex;
		gap: 0.5rem;
		margin-top: 0.75rem;
	}

	.btn {
		padding: 0.4rem 0.85rem;
		border: 1px solid var(--border-default);
		border-radius: 6px;
		background: var(--button-bg);
		color: var(--button-text);
		font-size: 0.82rem;
		cursor: pointer;
	}

	.btn:hover:not(:disabled) {
		background: var(--button-hover);
	}

	.btn:disabled {
		opacity: 0.6;
		cursor: default;
	}

	.btn-primary {
		background: var(--accent-bg);
		color: var(--accent-text);
		border-color: var(--accent-bg);
	}

	.btn-danger {
		color: var(--color-danger);
		border-color: var(--danger-border);
	}

	.btn-ghost {
		background: transparent;
		color: var(--text-muted);
	}

	.entry-card {
		border: 1px solid var(--border-default);
		border-radius: 8px;
		padding: 0.9rem;
		margin-bottom: 0.85rem;
		background: var(--bg-secondary);
	}

	.add-card {
		margin-bottom: 0;
	}

	.add-title {
		margin: 0 0 0.6rem;
		font-size: 0.88rem;
		font-weight: 600;
		color: var(--text-default);
	}

	.entry-head {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		margin-bottom: 0.6rem;
	}

	.entry-id {
		font-weight: 600;
		color: var(--text-default);
	}

	.entry-enabled {
		display: flex;
		align-items: center;
		gap: 0.3rem;
		margin-left: auto;
		font-size: 0.8rem;
		color: var(--text-muted);
	}

	.field {
		display: flex;
		flex-direction: column;
		gap: 0.25rem;
		margin-bottom: 0.6rem;
	}

	.field-toggle {
		flex-direction: row;
		align-items: center;
		justify-content: space-between;
	}

	.field-label {
		font-size: 0.78rem;
		font-weight: 500;
		color: var(--text-muted);
	}

	.field input[type='text'],
	.field select {
		padding: 0.4rem 0.55rem;
		border: 1px solid var(--border-default);
		border-radius: 6px;
		background: var(--input-bg);
		color: var(--text-default);
		font-size: 0.85rem;
	}

	.field-description,
	.field-description-row {
		font-size: 0.78rem;
		color: var(--text-muted);
	}

	.field-description-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 0.75rem;
	}

	.transport-toggle {
		display: flex;
		gap: 1rem;
	}

	.radio {
		display: flex;
		align-items: center;
		gap: 0.3rem;
		font-size: 0.82rem;
		color: var(--text-default);
	}

	.env-block {
		margin-bottom: 0.6rem;
	}

	.env-row {
		display: flex;
		gap: 0.4rem;
		margin: 0.35rem 0;
	}

	.env-key,
	.env-val {
		flex: 1;
		padding: 0.35rem 0.5rem;
		border: 1px solid var(--border-default);
		border-radius: 6px;
		background: var(--input-bg);
		color: var(--text-default);
		font-size: 0.82rem;
	}
</style>
