import { API_BASE, ApiError, apiFetch, readErrorBody } from './core.ts';

export interface SqlQueryResult {
	columns: string[];
	rows: Record<string, unknown>[];
	/** Whether there are more rows than these. */
	truncated: boolean;
}

/** What to show below the rows if they are not all. */
export function truncationNotice(result: SqlQueryResult): string | null {
	return result.truncated ? `Only the first ${result.rows.length} rows are shown.` : null;
}

interface RawSqlQueryResult {
	columns: string[];
	rows: unknown[][];
	row_count: number;
	truncated: boolean;
}

export async function executeSql(vault: string, sql: string): Promise<SqlQueryResult> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/query/sql`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify({ sql })
	});
	if (!res.ok) {
		// The daemon says why in `error`: the message is for whoever wrote the query.
		const { code } = await readErrorBody(res);
		throw new ApiError(code ?? `SQL query failed: ${res.status}`, res.status, code);
	}

	const raw = (await res.json()) as RawSqlQueryResult;
	return {
		columns: raw.columns,
		rows: raw.rows.map((values) =>
			Object.fromEntries(raw.columns.map((column, index) => [column, values[index]]))
		),
		truncated: raw.truncated
	};
}
