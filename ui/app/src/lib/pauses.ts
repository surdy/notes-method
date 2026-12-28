/** How long the browser works before it can do something else, in milliseconds. */
const SLICE = 25;
/** And where a pause is due, if the browser needs very long for what it does in them. */
const LONGEST_WAIT = 300;

/** The result gives the browser time for other things if that is due. `signal` ends the work, with an `AbortError`. */
export function pauses(signal?: AbortSignal): (isDue?: boolean) => Promise<void> {
	let from = performance.now();
	/** So long the browser was busy in the last pauses, such as with drawing. It does not draw in each of them. */
	let busy = 0;
	return async (isDue = false) => {
		const start = performance.now();
		// A screen of rare letters is drawn for half a second, again for each stretch that comes to it.
		if (start < from + (isDue ? Math.min(busy, LONGEST_WAIT) : SLICE)) return;
		await new Promise<void>((done) => {
			// Timers wait for a second each while the window is not seen.
			const { port1, port2 } = new MessageChannel();
			port1.onmessage = () => {
				port1.close();
				done();
			};
			port2.postMessage(null);
		});
		signal?.throwIfAborted();
		from = performance.now();
		busy = Math.max(from - start, busy / 2);
	};
}
