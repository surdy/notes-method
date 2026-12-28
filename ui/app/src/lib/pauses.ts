/** How long the browser works before it can do something else, in milliseconds. */
const SLICE = 25;

/** The result gives the browser time for other things if that is due. `signal` ends the work, with an `AbortError`. */
export function pauses(signal?: AbortSignal): (isDue?: boolean) => Promise<void> {
	let until = performance.now() + SLICE;
	return async (isDue = false) => {
		if (!isDue && performance.now() < until) return;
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
		until = performance.now() + SLICE;
	};
}
