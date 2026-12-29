import { defineConfig } from 'vitest/config';

export default defineConfig({
	test: {
		environment: 'node',
		include: ['src/**/*.test.ts'],
		// Some take more than two seconds, and the computers of CI are not always fast.
		testTimeout: 20_000
	}
});
