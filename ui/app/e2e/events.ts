import type { Page } from '@playwright/test';

/** Gives the page a stream of events that `window.tell` writes to and `window.disconnect` ends. */
export const fakeEvents = (page: Page) =>
	page.addInitScript(() => {
		type Stream = ReadableStreamDefaultController<Uint8Array>;
		const streams: Stream[] = [];
		const original = window.fetch;
		window.fetch = async (input, init) => {
			const url = input instanceof Request ? input.url : String(input);
			if (!/\/events(\?|$)/.test(url)) return original(input, init);
			const body = new ReadableStream<Uint8Array>({
				start: (stream) => {
					streams.push(stream);
				}
			});
			return new Response(body, { headers: { 'Content-Type': 'text/event-stream' } });
		};
		const tell = (data: string) =>
			streams
				.at(-1)
				?.enqueue(new TextEncoder().encode(`event: ${JSON.parse(data).type}\ndata: ${data}\n\n`));
		const disconnect = () => streams.at(-1)?.close();
		Object.assign(window, { streams, tell, disconnect });
	});
