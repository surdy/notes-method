/**
 * Texts that `notesmith://app/capture` links ask to save. Any website can open such a link,
 * so each text waits here until the user saves or discards it.
 *
 * The desktop shell appends `{ vault, text }` to `window.notesmithCaptures` and sends the
 * event `notesmith://capture` (`PageMessage::Capture` in `crates/notesmith-tauri`).
 */
export type LinkCapture = {
	id: number;
	vault: string;
	/** What the link brought, after {@link textFromLink}. */
	original: string;
	/** The text as the user sees and edits it, and exactly what gets saved. */
	text: string;
	title: string;
	/** What {@link textFromLink} changed. */
	changes: string[];
};

/** Links beyond this many waiting ones are dropped, so that a page cannot flood the app. */
export const MAX_WAITING = 20;

const EVENT = 'notesmith://capture';

type CaptureWindow = EventTarget & { notesmithCaptures?: unknown };

/**
 * Characters that a text field does not show, though they would be saved: control
 * characters, changes of the reading direction, zero-width characters and tags. Joiners
 * and variation selectors that emoji and some scripts need stay.
 */
const HIDDEN =
	/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u00ad\u180e\u200b\u202a-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb\u{e0000}-\u{e0fff}]/gu;

/** The first line opens frontmatter. */
const FRONTMATTER = /^---[ \t]*(?:\n|$)/;

export function startsWithFrontmatter(text: string): boolean {
	return FRONTMATTER.test(text);
}

/**
 * The text of a link as the user gets to see it. A link cannot set frontmatter: that decides
 * how Notesmith treats a note, for example whether an agent takes it for a remembered fact.
 */
export function textFromLink(raw: string): { text: string; changes: string[] } {
	const changes: string[] = [];
	let text = raw.replace(/\r\n?|[\u2028\u2029]/g, '\n');
	const visible = text.replace(HIDDEN, '');
	if (visible !== text) {
		text = visible;
		changes.push('Invisible characters were removed.');
	}
	text = text.trim();
	if (startsWithFrontmatter(text)) {
		text = `\\${text}`;
		changes.push(
			'The text started with frontmatter. A backslash before the first line makes it plain text.'
		);
	}
	return { text, changes };
}

class LinkCaptureStore {
	waiting = $state<LinkCapture[]>([]);
	/** How many links were dropped because too many are waiting. */
	dropped = $state(0);
	private nextId = 0;

	/** Take what the desktop shell left in `target`, now and whenever more arrives. */
	listen(target: CaptureWindow): () => void {
		const take = () => {
			const captures = target.notesmithCaptures;
			target.notesmithCaptures = [];
			if (!Array.isArray(captures)) return;
			for (const capture of captures) {
				if (typeof capture?.vault === 'string' && typeof capture?.text === 'string') {
					this.add(capture.vault, capture.text);
				}
			}
		};
		take();
		target.addEventListener(EVENT, take);
		return () => target.removeEventListener(EVENT, take);
	}

	private add(vault: string, raw: string) {
		if (this.waiting.length >= MAX_WAITING) {
			this.dropped += 1;
			return;
		}
		const { text, changes } = textFromLink(raw);
		this.waiting.push({ id: this.nextId++, vault, original: text, text, title: '', changes });
	}

	remove(id: number) {
		this.waiting = this.waiting.filter((capture) => capture.id !== id);
		if (this.waiting.length === 0) this.dropped = 0;
	}

	clear() {
		this.waiting = [];
		this.dropped = 0;
	}
}

export const linkCaptures = new LinkCaptureStore();
