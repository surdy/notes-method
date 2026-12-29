import type { Page } from '@playwright/test';

/** Lets the command `get` of the fake bridge fail, as with an error in config.toml. */
export async function failToRead(page: Page, get: string): Promise<void> {
	await page.addInitScript((get) => {
		type Invoke = (cmd: string, args: unknown) => Promise<unknown>;
		const { core } = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__;
		const invoke = core.invoke;
		core.invoke = async (cmd, args) => {
			if (cmd === get) throw 'config.toml has an error in line 3';
			return invoke(cmd, args);
		};
	}, get);
}
