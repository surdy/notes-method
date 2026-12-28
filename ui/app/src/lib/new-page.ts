/**
 * Whether notes are shown as the page that `notesmith-ofm` writes, or by the old viewer (#325). It is hidden until all of it
 * is there: `localStorage.setItem('notesmith.newPage', '1')`.
 */
import { getCapabilities } from './api/config';

export const NEW_PAGE_KEY = 'notesmith.newPage';

export function wantsNewPage(): boolean {
	try {
		return localStorage.getItem(NEW_PAGE_KEY) === '1';
	} catch {
		return false;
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
