import { reasonOr } from './api/core.ts';
import { loadDraft, saveDraft, type InputDraft } from './input-drafts.ts';
import { toastStore } from './toast-store.svelte.ts';

export type InputStep =
	| {
			mode: 'text';
			label: string;
			placeholder?: string;
			required?: boolean;
			defaultValue?: string;
	  }
	| {
			mode: 'list';
			label: string;
			items: { id: string; label: string; description?: string }[];
			placeholder?: string;
			/**
			 * Accept a typed value that matches no item. Needed for field pickers:
			 * suggestions come from values already in the vault, but the first
			 * meeting with a new customer has to be able to name one.
			 */
			allowCustom?: boolean;
	  };

export type InputRequest = {
	steps: InputStep[];
	/** With a {@link draft} it has to reject if the text was not saved. */
	onComplete: (values: (string | null)[]) => void | Promise<void>;
	onCancel?: () => void;
	/**
	 * For a form whose text must not get lost. What is typed is kept until `onComplete` is
	 * done, and is there again when a form with this key is opened. The form stays until then.
	 */
	draft?: {
		key: string;
		/** What to say if `onComplete` rejects without a reason for the user. */
		failure: string;
	};
};

class InputPaletteStore {
	request = $state<InputRequest | null>(null);
	currentStep = $state(0);
	values = $state<(string | null)[]>([]);
	/** What is in the fields, by the labels of the steps. */
	typed = $state<InputDraft>({});
	/** The form was opened with what is left from the last time. */
	restored = $state(false);
	saving = $state(false);
	error = $state('');

	open(request: InputRequest) {
		this.reset(request);
		if (request.draft) {
			this.typed = loadDraft(request.draft.key);
			this.restored = Object.keys(this.typed).length > 0;
		}
	}

	private reset(request: InputRequest | null) {
		this.request = request;
		this.currentStep = 0;
		this.values = request ? Array(request.steps.length).fill(null) : [];
		this.typed = {};
		this.restored = false;
		this.saving = false;
		this.error = '';
	}

	/** The user changed the field of the current step. */
	type(value: string) {
		const step = this.request?.steps[this.currentStep];
		if (!step || this.saving) return;
		const typed = { ...this.typed, [step.label]: value };
		const untouched = step.mode === 'text' ? (step.defaultValue ?? '') : '';
		if (value === untouched) delete typed[step.label];
		this.typed = typed;
		this.keepDraft();
	}

	private keepDraft() {
		if (this.request?.draft) saveDraft(this.request.draft.key, this.typed);
	}

	/** Empties a form that was opened with an old text. */
	startOver() {
		this.typed = {};
		this.restored = false;
		this.error = '';
		this.currentStep = 0;
		this.keepDraft();
	}

	async submitStep(value: string) {
		const request = this.request;
		const step = request?.steps[this.currentStep];
		if (!request || !step || this.saving) return;

		const trimmed = value.trim();
		if (step.mode === 'text') {
			if (step.required && !trimmed) {
				return;
			}

			this.values[this.currentStep] = trimmed ? value : null;
		} else {
			if (!trimmed) {
				return;
			}

			this.values[this.currentStep] = value;
		}
		this.type(value);

		if (this.currentStep < request.steps.length - 1) {
			this.currentStep += 1;
			return;
		}

		const completedValues = [...this.values];
		if (request.draft) {
			await this.complete(request, request.draft, completedValues);
			return;
		}
		this.reset(null);
		await request.onComplete(completedValues);
	}

	private async complete(
		request: InputRequest,
		draft: NonNullable<InputRequest['draft']>,
		values: (string | null)[]
	) {
		this.saving = true;
		this.error = '';
		try {
			await request.onComplete(values);
		} catch (cause) {
			console.error(draft.failure, cause);
			const reason = reasonOr(draft.failure, cause).replace(/[.\s]*$/, '.');
			if (this.request === request) {
				this.saving = false;
				this.currentStep = 0;
				this.error = `${reason} Your text is still here.`;
			} else {
				toastStore.add(`${reason} Your text is there when you open the form again.`, 'error');
			}
			return;
		}
		saveDraft(draft.key, {});
		if (this.request === request) this.reset(null);
	}

	/** Closes the form. A draft stays for the next time. */
	cancel() {
		if (this.saving) return;
		const request = this.request;
		this.reset(null);
		request?.onCancel?.();
	}
}

export const inputPalette = new InputPaletteStore();
