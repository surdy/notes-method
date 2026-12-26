import { afterEach, describe, expect, it, vi } from 'vitest';

import { TauriAgentClient, resolveTauriBridge } from './agent-client.ts';

function withTauri(tauri: unknown) {
	(globalThis as { __TAURI__?: unknown }).__TAURI__ = tauri;
	return new TauriAgentClient(resolveTauriBridge()!);
}

describe('the bridge to the desktop app', () => {
	afterEach(() => {
		delete (globalThis as { __TAURI__?: unknown }).__TAURI__;
	});

	it('listens only for the events of its own window', () => {
		const listen = vi.fn(async (..._args: unknown[]) => () => {});
		const core = { invoke: vi.fn() };
		const webviewWindow = { getCurrentWebviewWindow: () => ({ label: 'vault-1' }) };
		const client = withTauri({ core, event: { listen }, webviewWindow });
		client.onEvent(() => {});
		client.onPermission(() => {});
		expect(listen.mock.calls.map(([event, , options]) => [event, options])).toEqual([
			['notesmith://agent-event', { target: 'vault-1' }],
			['notesmith://agent-permission', { target: 'vault-1' }]
		]);
	});

	it('starts an agent only when the page can show what it asks', async () => {
		let heard!: () => void;
		const listen = vi.fn(
			(..._args: unknown[]) =>
				new Promise<() => void>((resolve) => {
					heard = () => resolve(() => {});
				})
		);
		const invoke = vi.fn(async () => ({}));
		const client = withTauri({ core: { invoke }, event: { listen } });
		client.onPermission(() => {});
		const opts = { sessionId: 's', vault: 'work', agent: 'copilot', readOnly: true };
		const start = client.startSession(opts);
		await new Promise((resolve) => setTimeout(resolve));
		expect(invoke).not.toHaveBeenCalled();
		heard();
		await start;
		expect(invoke).toHaveBeenCalledWith('agent_start', { opts });
	});

	it('does not start an agent for a chat that was left meanwhile', async () => {
		const opts = { sessionId: 's', vault: 'work', agent: 'copilot', readOnly: true };
		for (const leave of ['stop', 'dispose', 'both', 'neither'] as const) {
			let register!: () => void;
			const registered = new Promise<void>((resolve) => (register = resolve));
			const listen = async () => {
				await registered;
				return () => {};
			};
			const invoke = vi.fn(async (..._args: unknown[]) => ({}));
			const client = withTauri({ core: { invoke }, event: { listen } });
			const dispose = client.onPermission(() => {});
			const start = client.startSession(opts).then(
				() => 'started',
				() => 'refused'
			);
			if (leave === 'stop' || leave === 'both') await client.stop('s');
			if (leave === 'dispose' || leave === 'both') dispose();
			register();
			expect(await start).toBe(leave === 'neither' ? 'started' : 'refused');
			const commands = invoke.mock.calls.map(([command]) => command);
			expect(commands).toEqual(leave === 'neither' ? ['agent_start'] : []);
			// Once it has started, the desktop app stops it.
			await client.stop('s');
			expect(invoke).toHaveBeenLastCalledWith('agent_stop', { sessionId: 's' });
		}
	});

	it('gets the commands in the vault with a new mode, but not from an older app', async () => {
		const found = { acpSessionId: 'x', folderCommands: ['a.json'], folderCommandsIncomplete: true };
		for (const [answer, expected] of [
			[found, found],
			['x', { acpSessionId: 'x' }],
			[null, { acpSessionId: null }]
		]) {
			const invoke = vi.fn(async () => answer);
			const client = withTauri({ core: { invoke }, event: { listen: vi.fn() } });
			expect(await client.setReadOnly('s', false)).toEqual(expected);
			const args = { sessionId: 's', readOnly: false, detailed: true };
			expect(invoke).toHaveBeenCalledWith('agent_set_read_only', args);
		}
	});

	it('still listens if the window has no known name', () => {
		const listen = vi.fn(async (..._args: unknown[]) => () => {});
		withTauri({ core: { invoke: vi.fn() }, event: { listen } }).onEvent(() => {});
		expect(listen).toHaveBeenCalledTimes(1);
	});
});
