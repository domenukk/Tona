import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['src/**/*.test.ts'],
    exclude: [
      'e2e/**',
      'node_modules/**',
      'tona/**',
      'daws/**',
      'target/**',
      'out/**',
    ],
    maxWorkers: 2,
    environment: 'node',
  },
});
