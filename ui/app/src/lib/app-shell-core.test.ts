import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { chooseRegisteredVault, classifyAppShellEvent, createAppShell } from './app-shell-core.ts';
import type {
	AppShellCallbacks,
	AppShellDependencies,
	AppShellVaultStore
} from './app-shell-core.ts';

function makeVaultStore() {
	const loadNotes = vi.fn().mockResolvedValue(undefined);
	const store = { currentVault: '', loadNotes } as unknown as AppShellVaultStore & {
		loadNotes: typeof loadNotes;
	};
	return store;
}

function makeCallbacks(): AppShellCallbacks {
	return {
		onOpenCommandPalette: vi.fn(),
		onOpenQuickSwitcher: vi.fn(),
		onFocusSidebarFilter: vi.fn(),
		onToggleView: vi.fn(),
		onToggleRightRail: vi.fn(),
		onOpenSettings: vi.fn(),
		onNotesChanged: vi.fn(),
		onExternalNoteChange: vi.fn(),
		onVaultChange: vi.fn(),
		onTaskUpdated: vi.fn(),
		onSidebarConfigChanged: vi.fn(),
		onVaultConfigChanged: vi.fn(),
		onConfigError: vi.fn(),
		commands: () => []
	};
}

function makeDeps(
	overrides: Partial<AppShellDependencies> & { vaultStore: ReturnType<typeof makeVaultStore> }
): AppShellDependencies {
	return {
		connectSSE: vi.fn().mockReturnValue({ close: vi.fn() }),
		listVaults: vi.fn().mockResolvedValue([]),
		registerHotkeys: vi.fn().mockReturnValue(() => {}),
		tabStore: {
			restoreTabs: vi.fn(),
			closeActiveTab: vi.fn(),
			reopenLastTab: vi.fn(),
			switchToTab: vi.fn(),
			tabs: { length: 0 }
		},
		targetWindow: {
			addEventListener: vi.fn(),
			removeEventListener: vi.fn()
		} as unknown as Window,
		logger: { error: vi.fn() },
		...overrides
	};
}

describe('createAppShell — init with no vaults', () => {
	it('does not call loadNotes when vault list is empty', async () => {
		const vaultStore = makeVaultStore();
		const deps = makeDeps({
			vaultStore,
			listVaults: vi.fn().mockResolvedValue([])
		});
		const shell = createAppShell(makeCallbacks(), deps);

		await shell.init(null, []);

		expect(vaultStore.loadNotes).not.toHaveBeenCalled();
	});

	it('does not call connectSSE when vault list is empty', async () => {
		const vaultStore = makeVaultStore();
		const deps = makeDeps({
			vaultStore,
			listVaults: vi.fn().mockResolvedValue([])
		});
		const shell = createAppShell(makeCallbacks(), deps);

		await shell.init(null, []);

		expect(deps.connectSSE).not.toHaveBeenCalled();
	});

	it('calls loadNotes when a vault is registered', async () => {
		const vaultStore = makeVaultStore();
		const deps = makeDeps({
			vaultStore,
			listVaults: vi
				.fn()
				.mockResolvedValue([{ name: 'personal', is_default: true }])
		});
		const shell = createAppShell(makeCallbacks(), deps);

		await shell.init(null, []);

		expect(vaultStore.loadNotes).toHaveBeenCalledOnce();
		expect(deps.connectSSE).toHaveBeenCalledWith(
			'personal',
			expect.any(Function),
			expect.any(Function)
		);
	});

	it('falls back to the remote default when URL vault is not registered', async () => {
		const vaultStore = makeVaultStore();
		const deps = makeDeps({
			vaultStore,
			listVaults: vi.fn().mockResolvedValue([
				{ name: 'remote-work', is_default: true },
				{ name: 'remote-personal', is_default: false }
			])
		});
		const shell = createAppShell(makeCallbacks(), deps);
		const vaults: string[] = [];

		await shell.init('local-only', vaults);

		expect(vaultStore.currentVault).toBe('remote-work');
		expect(vaultStore.loadNotes).toHaveBeenCalledOnce();
		expect(deps.connectSSE).toHaveBeenCalledWith(
			'remote-work',
			expect.any(Function),
			expect.any(Function)
		);
		expect(vaults).toEqual(['remote-work', 'remote-personal']);
	});
});

describe('createAppShell — a vault whose folder was missing', () => {
	it('loads the notes again only when that changes', async () => {
		const vaultStore = makeVaultStore();
		const vault = { name: 'work', is_default: true, problem: 'gone' as string | null };
		const connectSSE = vi.fn().mockReturnValue({ close: vi.fn() });
		const listVaults = vi.fn().mockImplementation(async () => [{ ...vault }]);
		const shell = createAppShell(
			makeCallbacks(),
			makeDeps({ vaultStore, connectSSE, listVaults })
		);
		await shell.init(null, []);
		const send = connectSSE.mock.calls[0][1];
		const changed = async () => {
			send({ type: 'vaults.changed', vault: 'work', path: '', timestamp: '' });
			await new Promise((resolve) => setTimeout(resolve, 0));
		};

		await changed();
		expect(vaultStore.loadNotes).toHaveBeenCalledTimes(1);
		vault.problem = null;
		await changed();
		expect(vaultStore.loadNotes).toHaveBeenCalledTimes(2);
		await changed();
		expect(vaultStore.loadNotes).toHaveBeenCalledTimes(2);
	});
});

describe('chooseRegisteredVault', () => {
	it('keeps a URL-pinned vault only when it is registered', () => {
		expect(
			chooseRegisteredVault('remote-personal', [
				{ name: 'remote-work', is_default: true },
				{ name: 'remote-personal', is_default: false }
			])
		).toEqual({ vault: 'remote-personal', pinned: true });
	});

	it('falls back to default when the URL-pinned vault is stale', () => {
		expect(
			chooseRegisteredVault('local-only', [
				{ name: 'remote-work', is_default: true },
				{ name: 'remote-personal', is_default: false }
			])
		).toEqual({ vault: 'remote-work', pinned: false });
	});
});

describe('classifyAppShellEvent', () => {
	it('names the path at which a note is not any more', () => {
		const event = { vault: 'v', path: 'new.md', timestamp: '' };
		const pathOf = (type: string, from?: string) =>
			classifyAppShellEvent({ ...event, type, from }).externalNotePath;
		expect(pathOf('note.deleted')).toBe('new.md');
		expect(pathOf('note.moved', 'old.md')).toBe('old.md');
		// The list of notes tells then.
		expect(pathOf('note.moved')).toBeNull();
	});

	it('says what is new for a page that shows notes', () => {
		const changeOf = (type: string, more = {}) =>
			classifyAppShellEvent({ vault: 'v', path: 'new.md', timestamp: '', type, ...more }).change;
		expect(changeOf('note.updated', { hash: 'h' })).toEqual({ paths: ['new.md'], hash: 'h', hasNewNames: false });
		expect(changeOf('task.updated')).toEqual({ paths: ['new.md'], hasNewNames: false });
		for (const type of ['note.created', 'note.deleted', 'note.captured', 'daily.created']) {
			expect(changeOf(type), type).toEqual({ paths: ['new.md'], hasNewNames: true });
		}
		expect(changeOf('note.moved', { from: 'old.md' })).toEqual({ paths: ['new.md', 'old.md'], hasNewNames: true });
		expect(changeOf('note.moved')).toBe('any');
		expect(changeOf('cache.rebuilt')).toBe('any');
		expect(changeOf('file.changed', { path: '', paths: ['a.png'] })).toEqual({ files: ['a.png'] });
		expect(changeOf('file.changed', { path: '' })).toBe('any');
		expect(classifyAppShellEvent({ vault: 'v', path: '', timestamp: '', type: 'file.changed' }).refreshNotes).toBe(true);
		for (const type of ['job.started', 'search.reindexed', 'config.changed', 'shutting_down']) expect(changeOf(type)).toBeNull();
	});
});
