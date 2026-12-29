/**
 * Whether notes are shown as the page that `notesmith-ofm` writes, or by the old viewer (#325). For the days after the switch,
 * `localStorage.setItem('notesmith.newPage', '0')` and loading the app again bring the old one back, and the old boxes of the editor.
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
