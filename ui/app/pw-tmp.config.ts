import base from '/repo/ui/app/playwright.config';
import { devices } from '@playwright/test';
export default { ...base, testDir: '/repo/ui/app/e2e', outputDir: '/tmp/out', workers: 1, projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }, { name: 'webkit', use: { ...devices['Desktop Safari'] } }] };
