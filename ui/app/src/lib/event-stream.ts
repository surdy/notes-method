export interface StreamMessage {
	type: string;
	data: string;
	lastEventId: string;
}

/**
 * Reads a stream of events as `EventSource` does, which cannot send the header that a daemon
 * on another computer wants. A message without its empty line at the end is left out, because
 * the rest of it may be missing.
 */
export async function readEventStream(
	body: ReadableStream<Uint8Array>,
	onMessage: (message: StreamMessage) => void
): Promise<void> {
	const reader = body.getReader();
	// This also takes off a byte order mark.
	const decoder = new TextDecoder();
	const parse = eventParser(onMessage);
	try {
		for (;;) {
			const { done, value } = await reader.read();
			if (done) return;
			parse(decoder.decode(value, { stream: true }));
		}
	} finally {
		reader.releaseLock();
	}
}

function eventParser(onMessage: (message: StreamMessage) => void): (text: string) => void {
	let rest = '';
	let type = '';
	let data: string[] = [];
	let lastEventId = '';

	const readLine = (line: string) => {
		if (line === '') {
			const message = { type: type || 'message', data: data.join('\n'), lastEventId };
			const hasData = data.length > 0;
			type = '';
			data = [];
			if (hasData) onMessage(message);
			return;
		}
		const colon = line.indexOf(':');
		const field = colon < 0 ? line : line.slice(0, colon);
		const value = colon < 0 ? '' : line.slice(colon + 1).replace(/^ /, '');
		if (field === 'event') type = value;
		else if (field === 'data') data.push(value);
		else if (field === 'id' && !value.includes('\0')) lastEventId = value;
	};

	return (text) => {
		// A line can come in many pieces, so only the new one is searched for its end.
		let start = 0;
		// The end of a line can be cut in two as well.
		const ends = /\r\n|\n|\r(?!$)/g;
		if (rest.endsWith('\r')) {
			text = '\r' + text;
			rest = rest.slice(0, -1);
		}
		for (let end = ends.exec(text); end; end = ends.exec(text)) {
			readLine(rest + text.slice(start, end.index));
			rest = '';
			start = ends.lastIndex;
		}
		rest += text.slice(start);
	};
}
