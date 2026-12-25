export type ToastType = 'success' | 'error' | 'warning';

export type Toast = {
	id: string;
	message: string;
	type: ToastType;
};

/** For a text that takes a while to read, such as one with the names of notes. */
export const LONG_TOAST_MS = 20_000;

class ToastStore {
	toasts = $state<Toast[]>([]);

	add(message: string, type: ToastType = 'success', durationMs = 4000) {
		const id = crypto.randomUUID();
		this.toasts.push({ id, message, type });
		setTimeout(() => this.dismiss(id), durationMs);
	}

	dismiss(id: string) {
		this.toasts = this.toasts.filter((toast) => toast.id !== id);
	}
}

export const toastStore = new ToastStore();
