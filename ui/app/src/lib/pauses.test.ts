import { afterEach, describe, expect, it, vi } from 'vitest';
import { pauses } from './pauses';

describe('pauses', () => {
	afterEach(() => void vi.restoreAllMocks());

	/** How often there was a pause in ten steps, if each takes so long, and each pause. */
	async function count(step: number, pause: number, isDue: boolean): Promise<number> {
		let [now, found] = [0, 0];
		vi.spyOn(performance, 'now').mockImplementation(() => now);
		const rest = pauses();
		let last = vi.mocked(performance.now).mock.calls.length;
		for (let at = 0; at < 10; at += 1) {
			now += step;
			const promise = rest(isDue);
			// Only one that is a pause looks at the clock again when it is over.
			now += pause;
			await promise;
			if (vi.mocked(performance.now).mock.calls.length - last > 1) found += 1;
			else now -= pause;
			last = vi.mocked(performance.now).mock.calls.length;
		}
		return found;
	}

	it('are there after some time, or when they are due', async () => {
		expect(await count(1, 0, false)).toBe(0);
		expect(await count(30, 0, false)).toBe(10);
		expect(await count(1, 0, true)).toBe(10);
	});

	it('are fewer when the browser needs long in them', async () => {
		expect(await count(60, 600, true)).toBeLessThan(5);
		expect(await count(60, 600, true)).toBeGreaterThan(1);
		// But never none for long.
		expect(await count(300, 60_000, true)).toBe(10);
	});

	it('end with an error when the work is stopped', async () => {
		const stop = new AbortController();
		const rest = pauses(stop.signal);
		stop.abort();
		await expect(rest(true)).rejects.toThrow('abort');
	});
});
