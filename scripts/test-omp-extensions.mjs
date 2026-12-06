// Provas de extensões no OMP real, sem credenciais nem chamadas a modelos.
// Substitui backend/tests/{omp_runtime,test_claude_bridge_omp,test_git_checkpoint_omp}.py
// rodando direto em Node (`node --test`), sem Python nem compilação Rust.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const BRIDGE_DRIVER = path.join(REPO, 'scripts/tests/claude-bridge-driver.ts');
const CHECKPOINT_DRIVER = path.join(REPO, 'scripts/tests/git-checkpoint-driver.ts');

function findBinary(name) {
  const pathEnv = process.env.PATH || '';
  const exts = process.platform === 'win32' ? (process.env.PATHEXT || '.EXE;.CMD;.BAT').split(';') : [''];
  for (const dir of pathEnv.split(path.delimiter)) {
    if (!dir) continue;
    for (const ext of exts) {
      const candidate = path.join(dir, name + ext);
      try {
        fs.accessSync(candidate, fs.constants.X_OK);
        if (fs.statSync(candidate).isFile()) return candidate;
      } catch {}
    }
  }
  return null;
}

function reuseNatives(home) {
  // Aponta o addon nativo da HOME de teste para o da máquina quando já foi pré-extraído,
  // evitando reextrair ~344 MB por caso de teste.
  const real = path.join(os.homedir(), '.omp', 'natives');
  if (!fs.existsSync(real) || !fs.statSync(real).isDirectory()) return;
  const linkType = process.platform === 'win32' ? 'junction' : 'dir';
  for (const target of [path.join(home, '.omp', 'natives'), path.join(home, '.cache', 'omp', 'natives')]) {
    try {
      fs.lstatSync(target);
      continue;
    } catch {}
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.symlinkSync(real, target, linkType);
  }
}

async function runOmpDriver(driver, home, extraEnv = {}, { cwd = null, loadRules = false } = {}) {
  const binary = process.env.OMP_TEST_BIN || findBinary('omp');
  assert.ok(binary, 'OMP ausente: instale o binário oficial ou defina OMP_TEST_BIN');
  const resolvedHome = path.resolve(home);
  fs.mkdirSync(resolvedHome, { recursive: true });
  const agentDir = path.join(resolvedHome, '.omp', 'agent');
  fs.mkdirSync(agentDir, { recursive: true });
  const configPath = path.join(agentDir, 'config.yml');
  if (!fs.existsSync(configPath)) fs.writeFileSync(configPath, 'setupVersion: 2\n', 'utf8');
  reuseNatives(resolvedHome);

  const runId = randomUUID().replaceAll('-', '');
  const proof = path.join(resolvedHome, 'provas', runId);
  fs.mkdirSync(proof, { recursive: true });
  const resultPath = path.join(proof, 'resultado.json');

  // Allowlist: nem credenciais, Git, plugins ou tmux do chamador entram no processo.
  const processEnv = {};
  for (const key of ['PATH', 'SYSTEMROOT', 'WINDIR', 'LANG']) {
    if (process.env[key] !== undefined) processEnv[key] = process.env[key];
  }
  Object.assign(processEnv, extraEnv, {
    HOME: resolvedHome,
    USERPROFILE: resolvedHome,
    XDG_CONFIG_HOME: path.join(resolvedHome, '.config'),
    XDG_DATA_HOME: path.join(resolvedHome, '.local', 'share'),
    XDG_CACHE_HOME: path.join(resolvedHome, '.cache'),
    PI_CODING_AGENT_DIR: agentDir,
    CLAUDE_CONFIG_DIR: path.join(resolvedHome, '.claude'),
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null',
    OMP_DRIVER_RESULT: resultPath,
    OMP_DRIVER_RUN: runId,
  });

  const args = [
    '--no-extensions', '--no-skills', '--no-session', '--print',
    '--model', 'openai-codex/gpt-6-astra', '--api-key', 'fixture-sem-credencial',
    '--extension', path.resolve(driver),
  ];
  if (!loadRules) args.push('--no-rules');

  const { code, stdout, stderr, timedOut } = await new Promise((resolve, reject) => {
    const child = spawn(binary, args, {
      cwd: cwd || resolvedHome,
      env: processEnv,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const out = [];
    const err = [];
    let timedOut = false;
    child.stdout.on('data', (chunk) => out.push(chunk));
    child.stderr.on('data', (chunk) => err.push(chunk));
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill('SIGKILL');
    }, 60_000);
    child.on('error', (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      resolve({
        code,
        stdout: Buffer.concat(out).toString('utf8'),
        stderr: Buffer.concat(err).toString('utf8'),
        timedOut,
      });
    });
  });

  fs.writeFileSync(path.join(proof, 'stdout.log'), stdout, 'utf8');
  fs.writeFileSync(path.join(proof, 'stderr.log'), stderr, 'utf8');
  assert.ok(!timedOut, `OMP excedeu o prazo; logs: ${proof}`);
  assert.equal(code, 0, `OMP falhou (${code}); logs: ${proof}\n${stderr}`);
  assert.ok(fs.existsSync(resultPath), `Driver não concluiu; logs: ${proof}\n${stderr}`);
  const payload = JSON.parse(fs.readFileSync(resultPath, 'utf8'));
  assert.ok(payload.run === runId && payload.ok === true, `Driver falhou; logs: ${proof}\n${JSON.stringify(payload)}`);
}

const BRIDGE_SCENARIOS = ['discovery', 'conversion', 'ownership', 'memory', 'disabled', 'context', 'legacy'];
const CHECKPOINT_SCENARIOS = [
  'capture_deadline',
  'capture_restore', 'resume_fork', 'before_branch', 'branch_scope', 'late_capture',
  'subagent', 'invalid_reference', 'selection_and_partial', 'legacy_pi', 'directory_replaced',
  'native_timeout',
];

test('claude-bridge no OMP real', { concurrency: 4 }, async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'hangar-omp-bridge-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  await Promise.all(
    BRIDGE_SCENARIOS.map((scenario) =>
      t.test(scenario, async () => {
        await runOmpDriver(BRIDGE_DRIVER, path.join(root, scenario), { BRIDGE_SCENARIO: scenario });
      }),
    ),
  );
  await t.test('recusa extensão que não conclui', async () => {
    const broken = path.join(root, 'broken.ts');
    fs.writeFileSync(broken, 'export default function () { throw new Error("fixture-load-failure"); }', 'utf8');
    await assert.rejects(
      () => runOmpDriver(broken, path.join(root, 'broken-home')),
      /Driver não concluiu|OMP falhou/,
    );
  });
});

test('git-checkpoint no OMP real com git', { concurrency: 4 }, async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'hangar-omp-checkpoint-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  await Promise.all(
    CHECKPOINT_SCENARIOS.map((scenario) =>
      t.test(scenario, async () => {
        await runOmpDriver(CHECKPOINT_DRIVER, path.join(root, scenario), { CHECKPOINT_SCENARIO: scenario });
      }),
    ),
  );
});
