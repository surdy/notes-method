import type { NoteSummary, RelatedNotesResult } from './api';

export type RailMetadata = Record<string, unknown>;

export function escapeSqlLiteral(value: string): string {
	return value.replace(/'/g, "''");
}

/** The notes that link to this one, whatever their links say. */
export function buildBacklinksQuery(path: string): string {
	const note = escapeSqlLiteral(path);
	return `SELECT DISTINCT b.source_path, COALESCE(b.source_title, b.source_path) AS source_title FROM v_backlinks b WHERE b.resolved_path = '${note}' AND b.source_path <> '${note}' ORDER BY source_title`;
}

/** Where this note links to. A link without a note has what it says, but one in Markdown may lead to another file. */
export function buildOutgoingLinksQuery(path: string): string {
	const note = escapeSqlLiteral(path);
	return `SELECT DISTINCT COALESCE(b.resolved_path, b.target_path) AS target_path, COALESCE(n.title, b.target_path) AS target FROM v_backlinks b LEFT JOIN v_notes n ON n.path = b.resolved_path WHERE b.source_path = '${note}' AND b.resolved_path IS NOT '${note}' AND (b.resolved_path IS NOT NULL OR b.kind <> 'markdown_link') ORDER BY target`;
}

/** What to say above the links of a note, if some of them are unknown. */
export function unknownOutgoing(related: Pick<RelatedNotesResult, 'links_unknown'> | null): string | null {
	const reason = related?.links_unknown;
	return reason ? `Some or all links in the text of this note are unknown, because ${reason}.` : null;
}

export function unknownBacklinks(related: Pick<RelatedNotesResult, 'unknown_notes'> | null): string | null {
	const count = related?.unknown_notes ?? 0;
	if (count === 0) return null;
	const notes = count === 1 ? '1 note' : `${count} notes`;
	return `${notes} could not be searched for links, so backlinks may be missing.`;
}

export function buildRailMetadata(
	note: NoteSummary | null | undefined,
	frontmatter: Record<string, unknown> | null | undefined
): RailMetadata | null {
	const metadata: RailMetadata = {};
	// Which of its properties are tags is what the daemon says, and only without that what stands there.
	const tags = readTags(note?.tags ?? frontmatter?.tags);

	if (tags.length > 0) {
		metadata.tags = tags;
	}
	if (frontmatter) {
		for (const [key, value] of Object.entries(frontmatter)) {
			if (key.startsWith('_') || key.toLowerCase() === 'tags') {
				continue;
			}

			const normalized = normalizeMetadataValue(value);
			if (normalized !== undefined) {
				metadata[key] = normalized;
			}
		}
	}

	return Object.keys(metadata).length > 0 ? metadata : null;
}

export function isDashboardNote(frontmatter: Record<string, unknown> | null | undefined): boolean {
	return readString(frontmatter?.type) === 'dashboard';
}

function readString(value: unknown): string | undefined {
	return typeof value === 'string' && value.length > 0 ? value : undefined;
}
function readTags(value: unknown): string[] {
	if (typeof value === 'string' && value.length > 0) {
		return [value];
	}

	if (!Array.isArray(value)) {
		return [];
	}

	return value.filter((tag): tag is string => typeof tag === 'string' && tag.length > 0);
}

function normalizeMetadataValue(value: unknown): unknown {
	if (value === null || value === undefined) {
		return undefined;
	}

	if (typeof value === 'string') {
		return value.length > 0 ? value : undefined;
	}

	if (Array.isArray(value)) {
		const filtered = value.filter((item) => item !== null && item !== undefined && item !== '');
		return filtered.length > 0 ? filtered : undefined;
	}

	return value;
}
