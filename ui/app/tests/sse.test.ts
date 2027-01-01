import test, { mock } from 'node:test';
import assert from 'node:assert/strict';

import { get } from 'svelte/store';

import { readEventStream, type StreamMessage } from '../src/lib/event-stream.ts';
import { connectSSE, connectionState, daemonShuttingDown } from '../src/lib/sse.ts';

/** What the page asks for, and what the daemon answers until it ends the stream. */
class FakeStream {
	url: string;
	headers: Headers;
	signal: AbortSignal;
	response: Response;
	private writer!: ReadableStreamDefaultController<Uint8Array>;
	private answer!: (response: Response) => void;

	constructor(url: string, init: RequestInit, answer: (response: Response) => void) {
		this.url = url;
		this.headers = new Headers(init.headers);
		this.signal = init.signal as AbortSignal;
		this.answer = answer;
		const body = new ReadableStream<Uint8Array>({
			start: (writer) => {
				this.writer = writer;
			}
		});
		this.signal.addEventListener('abort', () => this.writer.error(this.signal.reason));
		this.response = new Response(body, { headers: { 'Content-Type': 'text/event-stream' } });
	}

	async open(response = this.response) {
		this.answer(response);
		await settled();
	}

	async write(text: string) {
		this.writer.enqueue(new TextEncoder().encode(text));
		await settled();
	}

	async tell(type: string, path: string, id?: number) {
		const data = JSON.stringify({ id, vault: 'work', type, path });
		await this.write(`event: ${type}\ndata: ${data}\n${id ? `id: ${id}\n` : ''}\n`);
	}

	async end() {
		this.writer.close();
		await settled();
	}
}

/** Until everything that waits for no timer has run. */
async function settled() {
	for (let turn = 0; turn < 5; turn += 1) {
		await new Promise((resolve) => setImmediate(resolve));
	}
}

async function withStreams(run: (streams: FakeStream[]) => Promise<void>) {
	const streams: FakeStream[] = [];
	const original = globalThis.fetch;
	globalThis.fetch = ((url: string, init: RequestInit) =>
		new Promise<Response>((resolve, reject) => {
			const stream = new FakeStream(url, init, resolve);
			stream.signal.addEventListener('abort', () => reject(stream.signal.reason));
			streams.push(stream);
		})) as typeof fetch;
	mock.timers.enable({ apis: ['setTimeout'] });
	connectionState.set('disconnected');
	daemonShuttingDown.set(false);
	try {
		await run(streams);
	} finally {
		mock.timers.reset();
		globalThis.fetch = original;
	}
}

test('connectSSE reconnects with exponential backoff and replays from the last event id', () =>
	withStreams(async (streams) => {
		const seen: string[] = [];
		let reconnects = 0;
		const connection = connectSSE(
			'work',
			(event) => seen.push(`${event.type} ${event.path}`),
			() => (reconnects += 1)
		);
		assert.equal(streams.length, 1);
		assert.equal(streams[0].url, '/api/v/work/events');
		assert.equal(streams[0].headers.get('Accept'), 'text/event-stream');
		assert.ok(streams[0].headers.get('X-Notesmith-Client-Version'));
		assert.equal(get(connectionState), 'disconnected');

		await streams[0].open();
		assert.equal(get(connectionState), 'connected');
		await streams[0].tell('note.updated', 'Inbox/Refactor.md', 5);
		await streams[0].write(': keep-alive\n\n');
		await streams[0].write('event: something.new\ndata: {"type":"something.new"}\nid: 9\n\n');
		await streams[0].tell('shutting_down', '', 6);
		await streams[0].tell('note.updated', 'Without.md');
		assert.deepEqual(seen, [
			'note.updated Inbox/Refactor.md',
			'shutting_down ',
			'note.updated Without.md'
		]);
		assert.equal(get(daemonShuttingDown), true);

		await streams[0].end();
		assert.equal(get(connectionState), 'reconnecting');
		mock.timers.tick(999);
		assert.equal(streams.length, 1);
		mock.timers.tick(1);
		assert.equal(streams.length, 2);
		assert.equal(streams[1].url, '/api/v/work/events?last_event_id=6');

		// Not there yet, and then without events.
		await streams[1].open(new Response('{}', { status: 503 }));
		assert.equal(get(connectionState), 'reconnecting');
		mock.timers.tick(1999);
		assert.equal(streams.length, 2);
		mock.timers.tick(1);
		await streams[2].open(new Response('<p>a page</p>', { status: 200 }));
		assert.equal(get(connectionState), 'reconnecting');
		assert.equal(reconnects, 0);
		mock.timers.tick(4000);

		await streams[3].open();
		assert.equal(get(connectionState), 'connected');
		assert.equal(get(daemonShuttingDown), false);
		assert.equal(reconnects, 1);
		await streams[3].end();
		mock.timers.tick(1000);
		assert.equal(streams.length, 5, 'it waits a short time again after it was connected');

		connection.close();
		assert.equal(streams[4].signal.aborted, true);
	}));

test('the events are there soon after the vault is loaded', () =>
	withStreams(async (streams) => {
		let reconnects = 0;
		const connection = connectSSE(
			'work',
			() => {},
			() => (reconnects += 1)
		);
		for (let turn = 0; turn < 8; turn += 1) {
			const headers = { 'Retry-After': '2' };
			await streams[turn].open(new Response('{}', { status: 503, headers }));
			mock.timers.tick(1000);
			assert.equal(streams.length, turn + 2);
		}
		await streams[8].open();
		assert.equal(get(connectionState), 'connected');
		assert.equal(reconnects, 1);
		connection.close();
	}));

test('nothing is heard or tried after connectSSE is closed', () =>
	withStreams(async (streams) => {
		const seen: string[] = [];
		const listen = () => connectSSE('work', (event) => seen.push(event.path));

		const open = listen();
		await streams[0].open();
		open.close();
		assert.equal(streams[0].signal.aborted, true);
		await settled();
		assert.equal(get(connectionState), 'disconnected');

		const waiting = listen();
		await streams[1].open();
		await streams[1].end();
		assert.equal(get(connectionState), 'reconnecting');
		waiting.close();

		listen().close();
		await settled();
		mock.timers.tick(60_000);
		await settled();
		assert.equal(streams.length, 3);
		assert.equal(get(connectionState), 'disconnected');
		assert.deepEqual(seen, []);
	}));

test('a listener that closes gets nothing more of what came with it', () =>
	withStreams(async (streams) => {
		const seen: string[] = [];
		const connection = connectSSE('work', (event) => {
			seen.push(event.path);
			connection.close();
		});
		await streams[0].open();
		const message = (path: string) =>
			`event: note.updated\ndata: ${JSON.stringify({ type: 'note.updated', path })}\n\n`;
		await streams[0].write(message('First.md') + message('Second.md'));
		assert.deepEqual(seen, ['First.md']);
	}));

async function read(chunks: Uint8Array[]): Promise<StreamMessage[]> {
	const messages: StreamMessage[] = [];
	const body = new ReadableStream<Uint8Array>({
		start(writer) {
			for (const chunk of chunks) writer.enqueue(chunk);
			writer.close();
		}
	});
	await readEventStream(body, (message) => messages.push(message));
	return messages;
}

test('a stream of events is read the same wherever it is cut', async () => {
	const text =
		'\uFEFFdata: first\n\n' +
		': a comment\n\n' +
		'event: note.updated\r\ndata:{"path":"\u00e9\u{1F600}.md"}\r\nid: 1\r\n\r\n' +
		'event: without.data\n\n' +
		'data\rdata:  two\rretry: 5\r\r' +
		'id\ndata: x: y\nother: z\n\n' +
		'id: a\0b\ndata\n\n' +
		'data: without its end\n';
	const expected = [
		{ type: 'message', data: 'first', lastEventId: '' },
		{ type: 'note.updated', data: '{"path":"\u00e9\u{1F600}.md"}', lastEventId: '1' },
		{ type: 'message', data: '\n two', lastEventId: '1' },
		{ type: 'message', data: 'x: y', lastEventId: '' },
		{ type: 'message', data: '', lastEventId: '' }
	];
	const bytes = new TextEncoder().encode(text);
	assert.deepEqual(await read([bytes]), expected);
	assert.deepEqual(await read([...bytes].map((byte) => new Uint8Array([byte]))), expected);
	for (let cut = 0; cut <= bytes.length; cut += 1) {
		const parts = [bytes.subarray(0, cut), bytes.subarray(cut)];
		assert.deepEqual(await read(parts), expected, `cut at ${cut}`);
	}
});

test('a message is there as soon as its last line ends', async () => {
	const bytes = new TextEncoder().encode('data: a\r\rdata: b\r\r');
	const expected = ['a', 'b'].map((data) => ({ type: 'message', data, lastEventId: '' }));
	assert.deepEqual(await read([bytes]), expected);
	assert.deepEqual(await read([...bytes].map((byte) => new Uint8Array([byte]))), expected);
});

test('a long line in many pieces does not take longer and longer', async () => {
	const piece = new TextEncoder().encode('x'.repeat(64));
	const pieces = Array.from({ length: 2 ** 15 }, () => piece);
	const [start, end] = ['data:', '\n\n'].map((text) => new TextEncoder().encode(text));
	const started = performance.now();
	const [message] = await read([start, ...pieces, end]);
	assert.equal(message.data.length, 2 ** 21);
	// It takes a small part of a second, and took half a minute.
	assert.ok(performance.now() - started < 8000);
});

test('an answer that is no stream of events is not read on', () =>
	withStreams(async (streams) => {
		const connection = connectSSE('work', () => {});
		let isCancelled = false;
		const body = new ReadableStream({
			cancel: () => {
				isCancelled = true;
			}
		});
		await streams[0].open(new Response(body, { status: 503 }));
		assert.equal(isCancelled, true);
		connection.close();
	}));

test('connectSSE is ready when it is open, or soon if it does not open', () =>
	withStreams(async (streams) => {
		const start = () => {
			const seen = { ready: false, reconnects: 0 };
			const connection = connectSSE('work', () => {}, () => (seen.reconnects += 1));
			void connection.ready.then(() => (seen.ready = true));
			return { seen, connection, stream: streams.at(-1)! };
		};
		const fast = start();
		await settled();
		assert.equal(fast.seen.ready, false);
		await fast.stream.open();
		mock.timers.tick(600);
		await settled();
		assert.deepEqual(fast.seen, { ready: true, reconnects: 0 });

		// What was loaded meanwhile can be old.
		const slow = start();
		mock.timers.tick(600);
		await settled();
		assert.deepEqual(slow.seen, { ready: true, reconnects: 0 });
		await slow.stream.open();
		assert.deepEqual(slow.seen, { ready: true, reconnects: 1 });

		const refused = start();
		await refused.stream.open(new Response('', { status: 503 }));
		assert.deepEqual(refused.seen, { ready: true, reconnects: 0 });

		const closed = start();
		closed.connection.close();
		await settled();
		assert.equal(closed.seen.ready, true);
		for (const { connection } of [fast, slow, refused]) connection.close();
	}));
