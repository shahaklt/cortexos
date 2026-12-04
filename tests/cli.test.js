import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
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

test.runIf(process.platform === 'linux')('protects the managed record directory and rejects known sync paths', () => {
  const env = { ...process.env, XDG_DATA_HOME: directory, PATH: directory, CORPUSBRAIN_ALLOW_SYNCED_RECORD: '0' };
  const executable = './target/debug/corpusbrain';
  const run = (...args) => execFileSync(executable, args, { encoding: 'utf8', env });
  const managed = join(directory, 'corpusbrain');
  const database = join(managed, 'record.db');
  expect(JSON.parse(run('--record-path'))).toBe(database);
  expect(statSync(managed).mode & 0o777).toBe(0o700);
  expect(existsSync(join(managed, '.nomedia'))).toBe(true);
  chmodSync(managed, 0o755);
  expect(run('--default-record')).toBe('Record ready\n');
  expect(statSync(managed).mode & 0o777).toBe(0o700);
  expect(existsSync(database)).toBe(true);

  const synced = join(directory, 'Dropbox');
  const alias = join(directory, 'alias');
  mkdirSync(synced);
  symlinkSync(synced, alias);
  const rejected = spawnSync(executable, [join(alias, 'example.db')], { encoding: 'utf8', env });
  expect(rejected.status).not.toBe(0);
  expect(rejected.stderr).toContain('cloud-synced');
  expect(existsSync(join(synced, 'example.db'))).toBe(false);
  expect(execFileSync(executable, [join(alias, 'example.db')], {
    encoding: 'utf8', env: { ...env, CORPUSBRAIN_ALLOW_SYNCED_RECORD: '1' },
  })).toBe('Record ready\n');
});

test.runIf(process.platform === 'linux')('registers only the managed directory with Baloo', () => {
  const bin = join(directory, 'bin');
  const log = join(directory, 'baloo-exclusions');
  mkdirSync(bin);
  writeFileSync(join(bin, 'balooctl6'), `#!/bin/sh
case "$2" in
  list) printf 'excludeFolders:\\n'; test ! -f "$BALOO_LOG" || cat "$BALOO_LOG" ;;
  add) printf '    %s/\\n' "$4" >> "$BALOO_LOG" ;;
  *) exit 1 ;;
esac
`, { mode: 0o700 });
  const env = { ...process.env, XDG_DATA_HOME: directory, PATH: `${bin}:${process.env.PATH}`, BALOO_LOG: log };
  const run = (...args) => execFileSync('./target/debug/corpusbrain', args, { encoding: 'utf8', env });
  const database = JSON.parse(run('--record-path'));
  run('--record-path');
  expect(readFileSync(log, 'utf8')).toBe(`    ${join(directory, 'corpusbrain')}/\n`);
  expect(JSON.parse(run(database, '--record-encryption'))).toMatchObject({
    gnome_marker: true, baloo_excluded: true,
  });
  run(join(directory, 'explicit.db'));
  expect(existsSync(join(directory, '.nomedia'))).toBe(false);
});

test.runIf(process.platform === 'linux')('imports repeated shell commands and dedupes re-imports', () => {
  const database = join(directory, 'record.db');
  const history = join(directory, 'bash_history');
  writeFileSync(history, '#1700000000\ncargo test\n#1700000010\ncargo test\n');
  const run = (...args) => execFileSync('./target/debug/corpusbrain', [database, ...args], { encoding: 'utf8' });
  expect(run('--import-shell-history', 'bash', history)).toBe('Imported 2 shell commands\n');
  expect(run('--import-shell-history', 'bash', history)).toBe('Imported 0 shell commands\n');
  expect(run('cargo').trim().split('\n')).toEqual(['1', '2']);
});

test.runIf(process.platform === 'linux')('backfills Git commits across refs without duplicating them', () => {
  const database = join(directory, 'record.db');
  const git = (...args) => execFileSync('git', ['-C', directory, ...args], { stdio: 'pipe' });
  git('init', '-b', 'main');
  git('config', 'user.name', 'Fixture');
  git('config', 'user.email', 'fixture@example.invalid');
  git('commit', '--allow-empty', '-m', 'harbour sensor');
  git('switch', '-c', 'experiment');
  git('commit', '--allow-empty', '-m', 'tide logger');
  git('switch', 'main');

  const run = (...args) => execFileSync('./target/debug/corpusbrain', [database, ...args], { encoding: 'utf8' });
  expect(run('--import-git', directory)).toBe('Imported 2 Git commits\n');
  git('switch', 'experiment');
  expect(run('--import-git', directory)).toBe('Imported 0 Git commits\n');
  expect(run('harbour').trim()).toMatch(/^\d+$/);
  expect(run('tide').trim()).toMatch(/^\d+$/);
});

test.runIf(process.platform === 'linux')('runs Bash in a PTY and captures the session plus its command', () => {
  const database = join(directory, 'record.db');
  const rc = join(directory, 'bashrc');
  const shell = join(directory, 'fixture-shell');
  writeFileSync(rc, 'source "$FIXTURE_HOOK"\nHISTFILE=/dev/null\nPS1="fixture> "\n');
  writeFileSync(shell, '#!/bin/sh\nexec bash --noprofile --rcfile "$FIXTURE_RC" "$@"\n', { mode: 0o700 });
  const binary = join(process.cwd(), 'target/debug/corpusbrain');
  const output = execFileSync(binary, ['shell', database], {
    input: 'printf "ptymarker\\n"\nexit\n',
    encoding: 'utf8',
    timeout: 7_000,
    env: {
      ...process.env,
      SHELL: shell,
      FIXTURE_RC: rc,
      FIXTURE_HOOK: join(process.cwd(), 'hooks/bash.sh'),
      CORPUSBRAIN_BIN: binary,
    },
  });
  expect(output).toMatch(/\r?\nptymarker\r?\n/);
  const ids = execFileSync(binary, [database, 'ptymarker'], { encoding: 'utf8' }).trim().split('\n');
  expect(ids).toHaveLength(2);
});

const shells = [
  ['zsh', process.env.CORPUSBRAIN_TEST_ZSH ?? 'zsh', ['-dfi'], 'hooks/zsh.zsh'],
  ['fish', process.env.CORPUSBRAIN_TEST_FISH ?? 'fish', ['--no-config', '-i'], 'hooks/fish.fish'],
];

for (const [name, executable, args, hook] of shells) {
  const available = process.platform === 'linux' && spawnSync(executable, ['--version']).status === 0;
  test.runIf(available)(`captures an interactive ${name} command`, async () => {
    const database = join(directory, 'record.db');
    const binary = join(process.cwd(), 'target/debug/corpusbrain');
    const extra = name === 'zsh' && process.env.CORPUSBRAIN_TEST_ZSH_MODULES
      ? 'module_path=("$CORPUSBRAIN_TEST_ZSH_MODULES" $module_path)\n'
      : '';
    const launcher = join(directory, 'launch-shell');
    writeFileSync(launcher, `#!/bin/sh\nexec "$FIXTURE_EXECUTABLE" ${args.join(' ')}\n`, { mode: 0o700 });
    const shell = spawn('script', ['-qec', 'exec "$FIXTURE_LAUNCHER"', '/dev/null'], {
      timeout: 4_000,
      env: {
        ...process.env,
        HISTFILE: '/dev/null',
        XDG_DATA_HOME: directory,
        XDG_CONFIG_HOME: directory,
        TERM: 'dumb',
        SHELL: '/bin/sh',
        FIXTURE_LAUNCHER: launcher,
        FIXTURE_EXECUTABLE: executable,
        FIXTURE_HOOK: join(process.cwd(), hook),
        CORPUSBRAIN_DB: database,
        CORPUSBRAIN_BIN: binary,
      },
    });
    let output = '';
    shell.stdout.on('data', (chunk) => { output += chunk; });
    shell.stderr.on('data', (chunk) => { output += chunk; });
    const exited = new Promise((resolve, reject) => {
      shell.on('error', reject);
      shell.on('close', (code) => resolve(code));
    });
    for (const line of [extra.trim(), 'source "$FIXTURE_HOOK"', 'printf "%s\\n" shellhookmarker', 'exit']) {
      if (!line) continue;
      await new Promise((resolve) => setTimeout(resolve, 250));
      shell.stdin.write(`${line}\n`);
    }
    shell.stdin.end();
    expect(await exited, output).toBe(0);
    const ids = execFileSync(binary, [database, 'shellhookmarker'], { encoding: 'utf8' }).trim();
    expect(ids, output).toMatch(/^\d+$/);
  });
}

test.runIf(process.platform === 'linux')('Git post-commit hook records a new commit', () => {
  const database = join(directory, 'record.db');
  const binary = join(process.cwd(), 'target/debug/corpusbrain');
  const git = (...args) => execFileSync('git', ['-C', directory, ...args], {
    env: { ...process.env, CORPUSBRAIN_DB: database, CORPUSBRAIN_BIN: binary },
    encoding: 'utf8',
  });
  git('init', '-b', 'main');
  git('config', 'user.name', 'Fixture');
  git('config', 'user.email', 'fixture@example.invalid');
  git('config', 'core.hooksPath', '.git/hooks');
  writeFileSync(join(directory, '.git/hooks/post-commit'), readFileSync('hooks/git-post-commit.sh'), { mode: 0o700 });
  git('commit', '--allow-empty', '-m', 'postcommitmarker');
  expect(execFileSync(binary, [database, 'postcommitmarker'], { encoding: 'utf8' }).trim()).toMatch(/^\d+$/);
});

test('renders an empty local day ribbon as hourly bins', () => {
  const database = join(directory, 'record.db');
  const output = execFileSync('./target/debug/corpusbrain',
    [database, '--day-ribbon', '0', '82800'], { encoding: 'utf8' });
  const hours = JSON.parse(output);
  expect(hours).toHaveLength(23);
  expect(hours[22]).toEqual({ start: 79200, authored: 0, activity: 0, ambient: 0, failures: 0, screenshots: 0 });
});

test('daily maintenance reports digest IDs and expiry counts', () => {
  const database = join(directory, 'record.db');
  const output = execFileSync('./target/debug/corpusbrain',
    [database, '--daily-maintenance', '0', '86400', '100800'], { encoding: 'utf8' });
  expect(JSON.parse(output)).toEqual({
    digest_ids: [],
    expired: { activity: 0, moments: 0, screenshots: 0 },
  });
});

test('pause status reports retained sources and changes only the selected source', () => {
  const database = join(directory, 'record.db');
  const run = (...args) => JSON.parse(execFileSync('./target/debug/corpusbrain',
    [database, ...args], { encoding: 'utf8' }));
  const paused = run('--capture-pause', 'shell-live');
  expect(paused.paused).toBe(false);
  expect(paused.sources.find((source) => source.id === 'shell-live')).toMatchObject({
    paused: true, count: 0, last_capture: null,
  });
  expect(paused.sources.find((source) => source.id === 'git').paused).toBe(false);
  expect(run('--capture-resume', 'shell-live').sources.find((source) => source.id === 'shell-live').paused).toBe(false);
});

test.runIf(process.platform === 'linux')('shell capture indexes the command but keeps a fixture secret out of the record', () => {
  const database = join(directory, 'record.db');
  const binary = './target/debug/corpusbrain';
  const fixtureSecret = 'generatedcredentialfixture';
  execFileSync(binary, [database, '--capture-shell', '0', directory, '1700000000', '1700000001'], {
    input: `API_KEY=${fixtureSecret} printf marker\n`,
  });
  const search = (term) => execFileSync(binary, [database, term], { encoding: 'utf8' }).trim();
  expect(search('marker')).toBe('1');
  expect(search('REDACTED')).toBe('1');
  expect(search(fixtureSecret)).toBe('');
  expect(readFileSync(database).includes(Buffer.from(fixtureSecret))).toBe(false);
});
