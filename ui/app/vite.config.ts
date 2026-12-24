import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [sveltekit()],
	// The licences of the npm packages in the bundle, as part of the build.
	build: { license: { fileName: 'licenses.md' } }
});
