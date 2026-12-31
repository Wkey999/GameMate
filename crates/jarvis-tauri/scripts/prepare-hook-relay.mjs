import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const tauriCrateDir = resolve(__dirname, '..');
const workspaceRoot = resolve(tauriCrateDir, '..', '..');
const manifestPath = resolve(workspaceRoot, 'Cargo.toml');
const binName = process.platform === 'win32' ? 'gamemate-hook-relay.exe' : 'gamemate-hook-relay';
const builtBin = resolve(workspaceRoot, 'target', 'release', binName);
const destDir = resolve(tauriCrateDir, 'src-tauri', 'resources');
const destBin = resolve(destDir, binName);

execFileSync(
  'cargo',
  ['build', '--release', '-p', 'gamemate-hook-relay', '--manifest-path', manifestPath],
  { cwd: workspaceRoot, stdio: 'inherit' },
);

if (!existsSync(builtBin)) {
  throw new Error(`Expected built relay binary not found: ${builtBin}`);
}

mkdirSync(destDir, { recursive: true });
copyFileSync(builtBin, destBin);

const size = statSync(destBin).size;
if (size === 0) {
  throw new Error(`Copied relay binary is empty: ${destBin}`);
}
console.log(`[prepare-hook-relay] staged ${destBin} (${size} bytes)`);
