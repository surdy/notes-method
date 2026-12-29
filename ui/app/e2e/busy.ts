import type { Page } from '@playwright/test';

type Watched = { busy?: { start: () => void; end: () => Load } };
/**
 * `gap`: for so many milliseconds the page could do nothing else, at the longest. `most`: so much came to the note before the browser
 * got to something else, in units as the app counts them for simple text: a node is one, and so are 40 letters.
 */
export type Load = { most: number; gap: number };

/** The browsers need up to 1.4 seconds with two processors, but for the largest table. The faults that this is for take 4 seconds or more. */
export const LONGEST_GAP = 3000;

/** How much the browser does in one go while a note is shown. */
export class Busy {
	constructor(private readonly page: Page) {}

	async start() {
		await this.page.evaluate(() => {
			const watched = window as unknown as Watched;
			if (!watched.busy) {
				let [count, most, last, gap] = [0, 0, 0, 0];
				const { port1, port2 } = new MessageChannel();
				port1.onmessage = () => (count = 0);
				new MutationObserver((changes) => {
					if (count === 0) port2.postMessage(null);
					for (const change of changes) {
						for (const node of change.addedNodes) {
							const nodes = document.createTreeWalker(node, NodeFilter.SHOW_ALL);
							do count += 1 + (nodes.currentNode instanceof Text ? nodes.currentNode.length / 40 : 0);
							while (nodes.nextNode());
						}
					}
					most = Math.max(most, count);
				}).observe(document.querySelector('.note-html')!, { childList: true, subtree: true });
				const beat = () => {
					const now = performance.now();
					gap = Math.max(gap, now - last);
					last = now;
				};
				setInterval(beat, 20);
				watched.busy = {
					start: () => ([most, last, gap] = [0, performance.now(), 0]),
					end: () => {
						beat();
						return { most, gap };
					}
				};
			}
			watched.busy.start();
		});
	}

	async end(name: string): Promise<Load> {
		const load = await this.page.evaluate(() => (window as unknown as Watched).busy!.end());
		if (process.env.LOUD) console.log(name, Math.round(load.most), Math.round(load.gap));
		return load;
	}
}
