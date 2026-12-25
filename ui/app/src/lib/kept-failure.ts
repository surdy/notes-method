import { ApiError } from './api/core.ts';
import type { KeptFailure } from './kept-texts.ts';

export const CHANGED: KeptFailure = {
	kind: 'changed',
	message: 'The note was changed somewhere else meanwhile.'
};

/** What to tell the user about a text that could not be saved. */
export function failureOf(error: unknown): KeptFailure {
	const status = error instanceof ApiError ? error.status : null;
	if (status === 409) return CHANGED;
	if (status === 404) return { kind: 'other', message: 'The note is not there any more.' };
	return { kind: 'other', message: error instanceof Error ? error.message : 'Unknown reason.' };
}
