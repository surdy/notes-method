import { expect, type Browser, type Page } from '@playwright/test';

type Watched = { added?: { most: number } };

/**
 * How much the browser does in one go while a note is shown. By the clock, a computer that is busy with something else would
 * look like a page that is slow.
 *
 * In all browsers this counts how much comes to the note before the browser gets to something else. Chromium also says for how
 * many milliseconds the processor worked on each task.
 */
export class Busy {
	constructor(
		private readonly page: Page,
		private readonly browser: Browser
	) {}

	async start() {
		await this.page.evaluate(() => {
			const watched = window as unknown as Watched;
			if (watched.added) {
				watched.added.most = 0;
				return;
			}
			const added = (watched.added = { most: 0 });
			const { port1, port2 } = new MessageChannel();
			let count = 0;
			port1.onmessage = () => (count = 0);
			new MutationObserver((changes) => {
				if (count === 0) port2.postMessage(null);
				for (const change of changes) {
					for (const node of change.addedNodes) {
						// As the app counts it for simple text: a node is one, and so are 40 letters.
						const nodes = document.createTreeWalker(node, NodeFilter.SHOW_ALL);
						do count += 1 + (nodes.currentNode instanceof Text ? nodes.currentNode.length / 40 : 0);
						while (nodes.nextNode());
					}
				}
				added.most = Math.max(added.most, count);
			}).observe(document.querySelector('.note-html')!, { childList: true, subtree: true });
		});
		if (this.isChromium()) await this.browser.startTracing(this.page, { categories: ['toplevel'] });
	}

	/** `longest` is null if the browser does not say it. */
	async end(name: string): Promise<{ most: number; longest: number | null }> {
		let longest: number | null = null;
		if (this.isChromium()) {
			const trace = JSON.parse((await this.browser.stopTracing()).toString()) as { traceEvents: { name: string; tdur?: number }[] };
			const tasks = trace.traceEvents.filter(({ name, tdur }) => name.endsWith('RunTask') && tdur !== undefined);
			expect(tasks.length, name).toBeGreaterThan(20);
			longest = tasks.reduce((most, { tdur }) => Math.max(most, tdur!), 0) / 1000;
		}
		const most = await this.page.evaluate(() => (window as unknown as Watched).added!.most);
		if (process.env.LOUD) console.log(name, Math.round(most), longest && Math.round(longest));
		return { most, longest };
	}

	private isChromium() {
		return this.browser.browserType().name() === 'chromium';
	}
}
