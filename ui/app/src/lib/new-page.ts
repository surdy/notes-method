/**
 * Whether notes are shown as the page that `notesmith-ofm` writes, or by the old viewer (#325). For the days after the switch,
 * "Previous reading view" in the settings of the editor brings the old one back, and the old boxes of the editor. It is kept on the
 * device: `notesmith.newPage` is `0` then.
 */
import { getCapabilities } from './api/config';

export const NEW_PAGE_KEY = 'notesmith.newPage';

export function wantsNewPage(): boolean {
	try {
		return localStorage.getItem(NEW_PAGE_KEY) !== '0';
	} catch {
		return true;
	}
}

export function chooseNewPage(isNew: boolean) {
	try {
		if (isNew) localStorage.removeItem(NEW_PAGE_KEY);
		else localStorage.setItem(NEW_PAGE_KEY, '0');
	} catch {
		// Without a storage there is only the new one.
	}
}

let isThere = false;

/** Whether the daemon has the route. "No" is asked again, as it can be updated while the app is open. */
export async function daemonHasNewPage(): Promise<boolean> {
	isThere ||= ((await getCapabilities()).note_page ?? 0) >= 1;
	return isThere;
}

/** The route is not there after all: the app may be connected to another daemon now. */
export function forgetDaemon() {
	isThere = false;
}
