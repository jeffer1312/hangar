import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { runRemote, withGpu } from './colab.mjs';

// Fora do checkout: apagar uma cópia de trabalho não leva junto as falas já pagas no Colab.
export function voiceCacheDir(env = process.env) {
  const base = isAbsolute(env.XDG_CACHE_HOME || '') ? env.XDG_CACHE_HOME : join(homedir(), '.cache');
  return join(base, 'hangar', 'video', 'voice-cache');
}

export const cacheDir = voiceCacheDir();

// O texto ao lado do áudio deixa o histórico de falas legível sem refazer a síntese.
// É só consulta: falhar aqui não pode derrubar um render com a fala já paga.
function writeText(cache, clip, engine, log) {
  const partial = join(cache, `${clip.id}.json.${process.pid}.tmp`);
  try {
    writeFileSync(partial, JSON.stringify({ text: clip.text, style: clip.style, engine }));
    renameSync(partial, join(cache, clip.id + '.json'));
  } catch (error) {
    // O aviso abaixo já conta a falha; um .tmp que sobrar não atrapalha o render.
    try {
      rmSync(partial, { force: true });
    } catch {}
    log(`Aviso: não gravei o texto da fala ${clip.id} (${error.code ?? 'erro'})`);
  }
}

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
    }), { log });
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
    } catch {
      if (failure) log('Resultado parcial descartado na extração dos áudios');
      failure ??= new Error('Não foi possível extrair os áudios baixados do Colab');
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
    else if (!existsSync(join(cache, clip.id + '.json'))) writeText(cache, clip, engine, log);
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
      writeText(cache, missing.get(id), engine, log);
    }
    if (failure) throw failure;
  } finally {
    process.off('exit', cleanup);
    cleanup();
  }
  return files;
}
