import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const listTemplates = vi.fn();
const createNote = vi.fn();
const inputPaletteOpen = vi.fn();
const toastAdd = vi.fn();
const loadNotes = vi.fn();
let vaultNotes: unknown[] = [];
let vaultTree: unknown = { name: '', path: '', children: [], notes: [] };

vi.mock('./api', () => ({
	capture: vi.fn(),
	createNote,
	ensureDaily: vi.fn(),
	getNote: vi.fn(),
	getNoteCopy: vi.fn(),
	instantiateTemplate: vi.fn(),
	listTemplates,
	routeApply: vi.fn()
}));

vi.mock('./input-palette.svelte', () => ({
	inputPalette: {
		open: inputPaletteOpen
	}
}));

vi.mock('./editor/active-editor.svelte', () => ({
	activeEditorStore: {
		view: null
	}
}));

vi.mock('./agent/active-session.svelte', () => ({
	activeSession: {
		current: null
	}
}));

vi.mock('./toast-store.svelte', () => ({
	toastStore: {
		add: toastAdd
	}
}));

vi.mock('./tab-store.svelte', () => ({
	tabStore: {
		selectedPath: '',
		toggleViewMode: vi.fn()
	}
}));

vi.mock('./stores.svelte', () => ({
	vaultStore: {
		get notes() {
			return vaultNotes;
		},
		set notes(notes: unknown[]) {
			vaultNotes = notes;
		},
		get tree() {
			return vaultTree;
		},
		loadNotes
	}
}));

// It needs a document.
vi.mock('./safe-html', () => ({
	noteDocument: (html: string) => `safe ${html}`
}));

vi.mock('$app/navigation', () => ({
	goto: vi.fn()
}));

vi.mock('$app/paths', () => ({
	base: ''
}));

beforeEach(() => {
	listTemplates.mockReset();
	createNote.mockReset();
	inputPaletteOpen.mockReset();
	toastAdd.mockReset();
	loadNotes.mockReset();
	vaultNotes = [];
	vaultTree = { name: '', path: '', children: [], notes: [] };
});

afterEach(() => {
	vi.resetModules();
});

describe('buildCommands', () => {
	it('registers a change theme command for the command palette', async () => {
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', vi.fn());
		const command = commands.find((entry) => entry.id === 'change-theme');

		expect(command).toMatchObject({
			id: 'change-theme',
			label: 'Change Theme',
			category: 'Appearance'
		});
	});

	it('opens the sequential input palette for new note creation', async () => {
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', vi.fn());

		await commands.find((command) => command.id === 'new-note')?.execute();

		expect(inputPaletteOpen).toHaveBeenCalledOnce();
		expect(inputPaletteOpen).toHaveBeenCalledWith(
			expect.objectContaining({
				steps: [
					expect.objectContaining({
						mode: 'text',
						label: 'Note title',
						required: true
					}),
					expect.objectContaining({
						mode: 'text',
						label: 'Folder',
						defaultValue: 'Inbox'
					})
				]
			})
		);
	});

	it('shows a warning toast instead of opening input when no vault is selected', async () => {
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('', vi.fn());

		await commands.find((command) => command.id === 'new-note')?.execute();

		expect(inputPaletteOpen).not.toHaveBeenCalled();
		expect(toastAdd).toHaveBeenCalledWith('Select a vault first.', 'warning');
	});

	it('shows a warning toast when no templates are available', async () => {
		listTemplates.mockResolvedValue([]);
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', vi.fn());

		await commands.find((command) => command.id === 'new-from-template')?.execute();

		expect(listTemplates).toHaveBeenCalledWith('vault-a');
		expect(inputPaletteOpen).not.toHaveBeenCalled();
		expect(toastAdd).toHaveBeenCalledWith('No templates available.', 'warning');
	});

	it('creates a folder note from a folder picker and opens it', async () => {
		vaultTree = {
			name: '',
			path: '',
			notes: [],
			children: [{ name: 'Acme', path: 'Customers/Acme', notes: [], children: [] }]
		};
		createNote.mockResolvedValue({ path: 'Customers/Acme/Acme.md', hash: 'hash-a' });
		const onNavigate = vi.fn();
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', onNavigate);

		await commands.find((command) => command.id === 'create-folder-note')?.execute();

		expect(inputPaletteOpen).toHaveBeenCalledWith(
			expect.objectContaining({
				steps: [
					expect.objectContaining({
						mode: 'list',
						label: 'Choose a folder',
						items: [
							{
								id: 'Customers/Acme',
								label: 'Acme',
								description: 'Customers/Acme'
							}
						]
					})
				]
			})
		);

		await inputPaletteOpen.mock.calls[0][0].onComplete(['Customers/Acme']);

		expect(createNote).toHaveBeenCalledWith('vault-a', 'Acme', '# Acme\n', 'Customers/Acme');
		expect(loadNotes).toHaveBeenCalledOnce();
		expect(onNavigate).toHaveBeenCalledWith('Customers/Acme/Acme.md');
	});

	it('saves a note before it copies it, or says what was copied', async () => {
		const write = vi.fn();
		vi.stubGlobal('navigator', { clipboard: { write } });
		vi.stubGlobal('ClipboardItem', class { constructor(public types: Record<string, Blob>) {} });
		const api = await import('./api');
		const { registerOpenEditor } = await import('./open-editor');
		const { tabStore } = await import('./tab-store.svelte');
		tabStore.selectedPath = 'a.md';
		const steps: string[] = [];
		vi.mocked(api.getNoteCopy).mockImplementation(async (vault, path) => {
			steps.push(`copy ${vault} ${path}`);
			return { html: '<p>a</p>', markdown: 'a' };
		});
		const { buildCommands } = await import('./commands.ts');
		const copy = buildCommands('vault-a', vi.fn()).find((command) => command.id === 'copy-as-html');
		for (const isLost of [false, true]) {
			const unregister = registerOpenEditor({
				path: () => 'a.md',
				save: async () => {
					steps.push('save');
					if (isLost) throw new Error('conflict');
				},
				moving: () => () => {}
			});
			await copy?.execute();
			unregister();
		}
		tabStore.selectedPath = '';
		vi.unstubAllGlobals();

		expect(steps).toEqual(['save', 'copy vault-a a.md', 'save', 'copy vault-a a.md']);
		const types = write.mock.calls[0][0][0].types;
		expect(await types['text/plain'].text()).toBe('a');
		expect(await types['text/html'].text()).toBe('safe <p>a</p>');
		expect(toastAdd.mock.calls).toEqual([
			['Copied note as HTML.', 'success'],
			['Copied the last saved text of the note. It has changes that could not be saved.', 'warning']
		]);
	});

	it('opens an archived note at its new path without waiting for the list', async () => {
		vaultNotes = [{ path: 'a.md', title: 'Titled', tags: [] }];
		loadNotes.mockReturnValue(new Promise(() => {}));
		const api = await import('./api');
		vi.mocked(api.routeApply).mockResolvedValue({
			routed: 1,
			results: [{ from: 'a.md', to: 'done/a.md' }]
		} as Awaited<ReturnType<typeof api.routeApply>>);
		const { tabStore } = await import('./tab-store.svelte');
		tabStore.selectedPath = 'a.md';
		const seen: unknown[] = [];
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', (path) => seen.push(path, ...vaultNotes));

		void commands.find((command) => command.id === 'archive-current')?.execute();

		await vi.waitFor(() =>
			expect(seen).toEqual(['done/a.md', { path: 'done/a.md', title: 'Titled', tags: [] }])
		);
	});

	it('opens an existing folder note from the command without overwriting it', async () => {
		vaultTree = {
			name: '',
			path: '',
			notes: [],
			children: [{ name: 'Acme', path: 'Customers/Acme', notes: [], children: [] }]
		};
		vaultNotes = [{ path: 'Customers/Acme/Acme.md', title: '', tags: [] }];
		const onNavigate = vi.fn();
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', onNavigate);

		await commands.find((command) => command.id === 'create-folder-note')?.execute();
		await inputPaletteOpen.mock.calls[0][0].onComplete(['Customers/Acme']);

		expect(createNote).not.toHaveBeenCalled();
		expect(toastAdd).toHaveBeenCalledWith('Folder note already exists.', 'success');
		expect(loadNotes).toHaveBeenCalledOnce();
		expect(onNavigate).toHaveBeenCalledWith('Customers/Acme/Acme.md');
	});

	it('registers the six inline AI commands under the AI category', async () => {
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', vi.fn());
		const ai = commands.filter((command) => command.category === 'AI');

		expect(ai.map((command) => command.id)).toEqual([
			'ai-rewrite',
			'ai-summarize',
			'ai-expand',
			'ai-fix',
			'ai-continue',
			'ai-custom'
		]);
		expect(ai.map((command) => command.label)).toEqual([
			'Rewrite',
			'Summarize',
			'Expand',
			'Fix',
			'Continue writing',
			'Custom prompt…'
		]);
	});

	it('warns when an AI command runs without an active editor', async () => {
		const { buildCommands } = await import('./commands.ts');
		const commands = buildCommands('vault-a', vi.fn());

		await commands.find((command) => command.id === 'ai-rewrite')?.execute();

		expect(toastAdd).toHaveBeenCalledWith('Open a note first.', 'warning');
	});
});
