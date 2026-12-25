/** The editor of the open note, for those who are about to move its file. */
export interface OpenEditor {
	path: () => string | null;
	/** Rejects if the text could not be saved. */
	save: () => Promise<void>;
	setReadOnly: (readOnly: boolean) => void;
	/** A text of this note was saved, but not by this editor. */
	changedElsewhere?: (vault: string, path: string) => void;
}

/** The editor on the screen, if there is one. */
export function openEditor(): OpenEditor | null {
	return current;
}

export class NotSavedError extends Error {
	constructor() {
		super('An open note has changes that could not be saved. Save them first.');
		this.name = 'NotSavedError';
	}
}

let current: OpenEditor | null = null;

export function registerOpenEditor(editor: OpenEditor): () => void {
	current = editor;
	return () => {
		if (current === editor) {
			current = null;
		}
	};
}

/**
 * Runs `rename` once no text is left that would be saved to an old path. Nobody can type in the
 * open note meanwhile, because it is loaded again under its new path.
 */
export async function renameWhenSaved<T>(options: {
	isMoved: (path: string) => boolean;
	/** Whether other texts of notes that move are not saved. */
	hasUnsaved: (isMoved: (path: string) => boolean) => Promise<boolean>;
	rename: () => Promise<T>;
}): Promise<T> {
	const path = current?.path() ?? null;
	const editor = path !== null && options.isMoved(path) ? current : null;
	editor?.setReadOnly(true);
	try {
		try {
			await editor?.save();
		} catch {
			throw new NotSavedError();
		}
		if (await options.hasUnsaved(options.isMoved)) {
			throw new NotSavedError();
		}
		return await options.rename();
	} finally {
		editor?.setReadOnly(false);
	}
}
