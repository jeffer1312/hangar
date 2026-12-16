import { createHash } from 'node:crypto';
import { readFileSync, realpathSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, sep } from 'node:path';
import { spoken } from './audio.mjs';
import { colabHome } from './colab.mjs';
import { directory } from './media.mjs';
import { cachedClips } from './voice-clips.mjs';

const worker = join(directory, 'colab/voxcpm_job.py');
const setting = 'voz-padrao.json';

function localFile(base, file) {
  if (typeof file !== 'string' || !file || isAbsolute(file)) throw new Error('O perfil da Lia exige caminhos relativos');
  const path = realpathSync(join(base, file));
  const rel = relative(realpathSync(base), path);
  if (isAbsolute(rel) || rel === '..' || rel.startsWith('..' + sep)) throw new Error('Arquivo fora da pasta da voz');
  return path;
}

function validReference(wav) {
  if (wav.length <= 44 || wav.toString('ascii', 0, 4) !== 'RIFF' ||
      wav.toString('ascii', 8, 12) !== 'WAVE' || wav.readUInt32LE(4) + 8 !== wav.length) return false;
  // O FFmpeg pode intercalar metadados entre fmt e data.
  let frameSize = 0;
  for (let i = 12; i + 8 <= wav.length;) {
    const tag = wav.toString('ascii', i, i + 4);
    const size = wav.readUInt32LE(i + 4);
    const end = i + 8 + size;
    if (end > wav.length) return false;
    if (tag === 'fmt ' && size >= 16) frameSize = wav.readUInt16LE(i + 20);
    if (tag === 'data') return frameSize > 0 && size > 0 && size % frameSize === 0 && wav.subarray(i + 8, end).some(Boolean);
    i = end + size % 2;
  }
  return false;
}

export function loadLia({ home = dirname(colabHome()), required = true } = {}) {
  let config;
  try {
    config = JSON.parse(readFileSync(join(home, setting), 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT' && !required) return;
    throw new Error(`Não foi possível ler ${join(home, setting)}. Confira o perfil local da Lia.`, { cause: error });
  }
  const path = localFile(home, config.perfil);
  const profile = JSON.parse(readFileSync(path, 'utf8'));
  const opts = profile.opcoes;
  if (config.nome !== 'Lia natural' || profile.nome !== config.nome || profile.motor !== 'VoxCPM2' ||
      profile.modelo !== 'openbmb/VoxCPM2' || profile.pacote !== 'voxcpm==2.0.3' ||
      !/^[0-9a-f]{40}$/.test(profile.revisao) || !opts?.prompt_text?.trim() ||
      opts.reference_wav_path !== opts.prompt_wav_path || opts.normalize !== false || opts.denoise !== false ||
      !Number.isFinite(opts.cfg_value) || !Number.isSafeInteger(opts.inference_timesteps) || !Number.isSafeInteger(opts.max_len)) {
    throw new Error('Perfil incompatível com a Lia natural (VoxCPM2). Confira perfil.json.');
  }
  const reference = readFileSync(localFile(dirname(path), opts.reference_wav_path));
  if (!validReference(reference)) {
    throw new Error('A referência da Lia precisa ser um WAV válido');
  }
  const job = {
    revision: profile.revisao,
    sha256: createHash('sha256').update(reference).digest('hex'),
    prompt: opts.prompt_text, cfg: opts.cfg_value, steps: opts.inference_timesteps, maxLength: opts.max_len,
  };
  const hash = createHash('sha256').update(readFileSync(worker)).update(JSON.stringify(job));
  return {
    async synthesize(requests, { cache, generate, log, cacheOnly } = {}) {
      const clips = requests.map(({ text }) => {
        const line = spoken(text, profile.pronuncia);
        const id = hash.copy().update(line).digest('hex').slice(0, 32);
        return { id, text: line };
      });
      return cachedClips(clips, job, { engine: 'Lia natural (VoxCPM2)', worker, reference, cache, generate, log, cacheOnly });
    },
  };
}
