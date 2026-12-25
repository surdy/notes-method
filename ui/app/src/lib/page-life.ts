const PREFIX = 'notesmith:page-lives:';
const SIGN_MS = 5_000;
const LOOK_MS = 10_000;
/** Browsers let the timers of hidden pages run only once a minute. */
const GONE_AFTER_LOOKS = 15;

type LifeStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

/**
 * Tells other pages again and again that this one is there, for browsers without locks. Those
 * are missing on plain http to another computer. Ends with a call of what it returns.
 */
export function showLife(storage: LifeStorage, page: string): () => void {
	let signs = 0;
	const sign = () => {
		try {
			storage.setItem(PREFIX + page, String((signs += 1)));
		} catch {
			// Then its texts are not in there either.
		}
	};
	sign();
	const timer = setInterval(sign, SIGN_MS);
	return () => {
		clearInterval(timer);
		storage.removeItem(PREFIX + page);
	};
}

/**
 * Ends once that page is gone: at once if it said so, and else when it gives no sign for a while.
 * No clock is compared, because all pages stop while the computer sleeps.
 */
export async function lifeEnds(storage: LifeStorage, page: string): Promise<void> {
	let last = storage.getItem(PREFIX + page);
	for (let looks = 0; last !== null && looks < GONE_AFTER_LOOKS; looks += 1) {
		await new Promise((resolve) => setTimeout(resolve, LOOK_MS));
		const now = storage.getItem(PREFIX + page);
		if (now !== last) looks = -1;
		last = now;
	}
	storage.removeItem(PREFIX + page);
}
