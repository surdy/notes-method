import { keptTexts } from './kept-texts.ts';
import { noteTexts } from './note-text.ts';
import { lifeEnds, showLife } from './page-life.ts';

const LAST_PAGE = 'notesmith:page';

function lockName(page: string): string {
	return `notesmith:page:${page}`;
}

/** The page that was in this tab before, if any. A reload can come before its lock is free. */
function replacedPage(): string | null {
	try {
		const last = sessionStorage.getItem(LAST_PAGE);
		sessionStorage.setItem(LAST_PAGE, keptTexts.page);
		return last;
	} catch {
		return null;
	}
}

/**
 * Keeps the texts of a page that goes away, by whatever way: reload, another address, closing
 * the tab, the window or the app. The next page saves them.
 */
export function attachPageLeave(): () => void {
	const { locks } = navigator;
	// Held for as long as this page exists.
	void locks?.request(lockName(keptTexts.page), () => new Promise(() => {}));
	const startLife = () => {
		try {
			if (!locks) return showLife(localStorage, keptTexts.page);
		} catch {
			// No storage. Then no text of this page is in there either.
		}
		return () => {};
	};
	let endLife = startLife();
	const replaced = replacedPage();
	noteTexts.saveLeftBehind(async (page) => {
		if (!locks) await lifeEnds(localStorage, page);
		else if (page !== replaced) await locks.request(lockName(page), () => {});
	});
	keptTexts.removeOldMarks();
	keptTexts.refresh();

	const onBeforeUnload = (event: BeforeUnloadEvent) => {
		// Ask only if something would be lost.
		if (!noteTexts.keepAll()) event.preventDefault();
	};
	const onPageHide = () => {
		noteTexts.keepAll();
		noteTexts.pageIsLeaving = true;
		noteTexts.saveAll();
		endLife();
	};
	const onPageShow = ({ persisted }: PageTransitionEvent) => {
		noteTexts.pageIsLeaving = false;
		if (persisted) endLife = startLife();
	};
	const onVisibilityChange = () => {
		if (document.visibilityState !== 'hidden') return;
		noteTexts.keepAll();
		noteTexts.saveAll();
	};
	const onStorage = () => keptTexts.refresh();

	window.addEventListener('beforeunload', onBeforeUnload);
	window.addEventListener('pagehide', onPageHide);
	window.addEventListener('pageshow', onPageShow);
	window.addEventListener('storage', onStorage);
	document.addEventListener('visibilitychange', onVisibilityChange);
	return () => {
		endLife();
		window.removeEventListener('beforeunload', onBeforeUnload);
		window.removeEventListener('pagehide', onPageHide);
		window.removeEventListener('pageshow', onPageShow);
		window.removeEventListener('storage', onStorage);
		document.removeEventListener('visibilitychange', onVisibilityChange);
	};
}
