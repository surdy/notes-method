/** What the user typed into the steps of a form, by the labels of the steps. */
export type InputDraft = Record<string, string>;

const PREFIX = 'notesmith:input-draft:';

/** Drafts that the storage did not take. They go with the page. */
const onlyHere = new Map<string, InputDraft>();

function read(key: string): InputDraft {
	const draft: InputDraft = {};
	try {
		const saved = JSON.parse(localStorage.getItem(PREFIX + key) ?? '{}');
		for (const [label, text] of Object.entries(saved ?? {})) {
			if (typeof text === 'string') draft[label] = text;
		}
	} catch {
		// No storage, or not one of ours.
	}
	return draft;
}

export function loadDraft(key: string): InputDraft {
	return { ...(onlyHere.get(key) ?? read(key)) };
}

/** Keeps the draft, or forgets it if it is empty. */
export function saveDraft(key: string, draft: InputDraft) {
	const isEmpty = Object.keys(draft).length === 0;
	onlyHere.delete(key);
	try {
		if (isEmpty) localStorage.removeItem(PREFIX + key);
		else localStorage.setItem(PREFIX + key, JSON.stringify(draft));
	} catch {
		if (!isEmpty) onlyHere.set(key, { ...draft });
	}
}
