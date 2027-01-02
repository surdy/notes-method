import { endsWithin } from './time-limit.ts';

/** The editor of the open note, for those who are about to move its file. */
export interface OpenEditor {
	path: () => string | null;
	/** Rejects if the text could not be saved. */
	save: () => Promise<void>;
	/**
	 * Such notes are about to move. Until the answer is called, nobody can type in one that is on
	 * the screen, or is told that it is gone.
	 */
	moving: (isMoved: (path: string) => boolean) => () => void;
	/** A text of this note was saved, but not by this editor. */
	changedElsewhere?: (vault: string, path: string) => void;
}

/** The editor on the screen, if there is one. */
export function openEditor(): OpenEditor | null {
	return current;
}

export class NotSavedError extends Error {
	constructor() {
		super('A note has changes that are not saved yet. Save them first, or try again later.');
		this.name = 'NotSavedError';
	}
}

/** After that the user is told, and not left without a word. */
export const SAVED_WITHIN_MS = 5_000;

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
 * Saves the note if it is in the editor. Whether its file has all of it then.
 */
export async function isSavedNow(path: string, hasUnsaved: () => Promise<boolean>): Promise<boolean> {
	const editor = current?.path() === path ? current : null;
	try {
		if (editor && !(await endsWithin(editor.save(), SAVED_WITHIN_MS))) return false;
		return !(await hasUnsaved());
	} catch {
		return false;
	}
}

/**
 * Runs `rename` once no text is left that would be saved to an old path, and then `open`, which
 * shows the open note under its new path. Nobody can type in it until then.
 */
export async function renameWhenSaved<T>(options: {
	isMoved: (path: string) => boolean;
	/** Whether other texts of notes that move are not saved. */
	hasUnsaved: (isMoved: (path: string) => boolean) => Promise<boolean>;
	rename: () => Promise<T>;
	/** Must not wait for anything: until it is done the note is locked. */
	open: (result: T) => void;
}): Promise<T> {
	const path = current?.path() ?? null;
	const editor = path !== null && options.isMoved(path) ? current : null;
	const end = current?.moving(options.isMoved);
	try {
		try {
			if (editor && !(await endsWithin(editor.save(), SAVED_WITHIN_MS))) throw new NotSavedError();
		} catch {
			throw new NotSavedError();
		}
		// The links in another note can change with the name. What is typed there is saved before, or it would be made from an old version.
		if (!editor && current) await endsWithin(current.save().catch(() => {}), SAVED_WITHIN_MS);
		if (await options.hasUnsaved(options.isMoved)) {
			throw new NotSavedError();
		}
		const result = await options.rename();
		options.open(result);
		return result;
	} finally {
		end?.();
	}
}
