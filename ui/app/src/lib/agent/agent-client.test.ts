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

	it('still listens if the window has no known name', () => {
		const listen = vi.fn(async (..._args: unknown[]) => () => {});
		withTauri({ core: { invoke: vi.fn() }, event: { listen } }).onEvent(() => {});
		expect(listen).toHaveBeenCalledTimes(1);
	});
});
