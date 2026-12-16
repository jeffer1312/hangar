import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { directory } from './media.mjs';
import { runRemote, withGpu } from './colab.mjs';

export const cacheDir = join(directory, 'out/voice-cache');

async function remote(clips, job, scratch, log, worker, reference) {
  const jobFile = join(scratch, 'job.json');
  writeFileSync(jobFile, JSON.stringify({ ...job, clips }));
  const files = { 'job.py': worker, 'job.json': jobFile };
  if (reference) {
    files['reference.wav'] = join(scratch, 'reference.wav');
    writeFileSync(files['reference.wav'], reference, { mode: 0o600 });
  }
  const tar = join(scratch, 'result.tar');
  let failure;
  try {
    await withGpu(session => runRemote(session, {
      files,
      script: 'job.py', result: 'result.tar', local: tar, scratch, log,
    }), { log, ownSessionOnly: Boolean(reference) });
  } catch (error) {
    failure = error;
  }
  // Resultado já baixado (parcial, ou completo com falha só no desligamento) ainda vai para o cache,
  // mas um tar cortado no download não pode deixar fala pela metade.
  if (existsSync(tar)) {
    const unpacked = join(scratch, 'unpacked');
    mkdirSync(unpacked);
    try {
      execFileSync('tar', ['-xf', tar, '-C', unpacked], { stdio: 'pipe' });
      renameSync(join(unpacked, 'out'), join(scratch, 'out'));
    } catch (error) {
      const detail = String(error.stderr ?? error.message).trim();
      if (failure) log('Resultado parcial descartado: ' + detail);
      failure ??= new Error('O resultado baixado do Colab veio incompleto: ' + detail);
    }
  }
  if (failure) throw failure;
}

export async function cachedClips(clips, job, {
  engine, worker, reference, cache = cacheDir, generate = remote, log = console.log, cacheOnly = false,
}) {
  const missing = new Map();
  const files = clips.map(clip => {
    const file = join(cache, clip.id + '.wav');
    if (!existsSync(file)) missing.set(clip.id, clip);
    return file;
  });
  log(`${engine}: novas falas ${missing.size}, reaproveitadas ${clips.length - missing.size}`);
  if (!missing.size) return files;
  if (cacheOnly) throw new Error(`Falas ausentes no cache: ${missing.size}. O Colab não foi acionado.`);
  mkdirSync(cache, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), 'hangar-voz-'));
  // O desligamento por sinal no Colab usa process.exit e não passa pelo finally.
  const cleanup = () => rmSync(scratch, { recursive: true, force: true });
  process.once('exit', cleanup);
  try {
    let failure;
    try {
      await generate([...missing.values()], job, scratch, log, worker, reference);
    } catch (error) {
      failure = error;
    }
    const out = join(scratch, 'out');
    for (const id of missing.keys()) {
      const source = join(out, id + '.wav');
      if (!existsSync(source)) {
        if (failure) continue;
        throw new Error('O Colab não devolveu a fala ' + id);
      }
      // Cópia interrompida não pode virar fala válida no cache.
      const partial = join(cache, `${id}.wav.${process.pid}.tmp`);
      copyFileSync(source, partial);
      renameSync(partial, join(cache, id + '.wav'));
    }
    if (failure) throw failure;
  } finally {
    process.off('exit', cleanup);
    cleanup();
  }
  return files;
}
