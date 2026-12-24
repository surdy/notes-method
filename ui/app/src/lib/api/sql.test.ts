import { afterEach, describe, expect, it, vi } from 'vitest';

import { executeSql } from './sql.ts';

function answer(body: string, status: number): void {
	vi.stubGlobal(
		'fetch',
		vi.fn<typeof fetch>().mockResolvedValue(new Response(body, { status }))
	);
}

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('executeSql', () => {
	it('names the columns of each row', async () => {
		answer(
			JSON.stringify({ columns: ['a', 'b'], rows: [[1, 2]], row_count: 1, truncated: false }),
			200
		);
		expect((await executeSql('work', 'SELECT 1 a, 2 b')).rows).toEqual([{ a: 1, b: 2 }]);
	});

	it('says why the daemon refused or stopped a query', async () => {
		const reason = 'The query took longer than 10 seconds and was stopped';
		answer(JSON.stringify({ error: reason }), 422);
		await expect(executeSql('work', 'SELECT 1')).rejects.toMatchObject({
			message: reason,
			status: 422
		});
	});

	it('gives the status if the answer has no reason', async () => {
		answer('<html>', 502);
		await expect(executeSql('work', 'SELECT 1')).rejects.toThrow('SQL query failed: 502');
	});
});
