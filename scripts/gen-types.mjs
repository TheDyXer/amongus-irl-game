// Regenerates frontend/src/api/gen from the Rust wire types (server/src/wire.rs).
// Usage: node scripts/gen-types.mjs [--check]
// --check also fails when the result differs from what is committed.
import { execFileSync } from 'node:child_process';
import { readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const gen = 'frontend/src/api/gen';
const dir = join(root, gen);

// Start empty, so a type removed from Rust also disappears here.
rmSync(dir, { recursive: true, force: true });
execFileSync('cargo', ['test', '-j', '2', '-p', 'aui-server', 'export_bindings'], { cwd: root, stdio: 'inherit' });

const names = readdirSync(dir).map((file) => file.replace(/\.ts$/, '')).sort();
writeFileSync(join(dir, 'index.ts'), names.map((name) => `export type * from './${name}';\n`).join(''));

if (process.argv.includes('--check')) {
  const changed = execFileSync('git', ['status', '--porcelain', gen], { cwd: root, encoding: 'utf8' });
  if (changed) {
    console.error(`${gen} is not up to date with server/src/wire.rs:\n${changed}`);
    process.exit(1);
  }
}
