import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeAll, beforeEach, expect, test } from 'vitest';

beforeAll(() => {
  execFileSync('cargo', ['build', '--quiet'], { stdio: 'inherit' });
}, 120_000);

let directory;
beforeEach(() => { directory = mkdtempSync(join(tmpdir(), 'corpusbrain-cli-')); });
afterEach(() => { rmSync(directory, { recursive: true, force: true }); });

test('opens and searches a new record through the executable', () => {
  const database = join(directory, 'record.db');
  const run = (...args) => execFileSync('./target/debug/corpusbrain', args, { encoding: 'utf8' });
  expect(run(database)).toBe('Record ready\n');
  expect(run(database, 'missing')).toBe('');
});
