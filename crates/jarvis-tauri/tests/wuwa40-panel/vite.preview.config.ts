import path from 'node:path';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const TAURI_ROOT = path.resolve(THIS_DIR, '../..');
const FIXTURE_PATH = path.join(THIS_DIR, 'fixtureCatalog.json');

export default defineConfig({
  root: TAURI_ROOT,
  plugins: [react()],
  resolve: {
    alias: [
      {
        find: '../wuwa40/catalog.json',
        replacement: FIXTURE_PATH,
      },
    ],
  },
  server: {
    host: '127.0.0.1',
    port: 14931,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
});
