import { execFileSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { isAbsolute, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const directory = fileURLToPath(new URL('../', import.meta.url));
export const root = resolve(directory, '../../..');

export function asset(file) {
  const path = realpathSync(resolve(root, file));
  const rel = relative(root, path);
  if (isAbsolute(file) || isAbsolute(rel) || rel === '..' || rel.startsWith('..' + sep)) {
    throw new Error('Use mídia local dentro do checkout');
  }
  return path;
}

export function ffmpeg(args) {
  execFileSync('ffmpeg', ['-nostdin', '-n', '-v', 'error', ...args]);
}

export function probe(path, stream = 'v:0') {
  const raw = execFileSync('ffprobe', [
    '-v', 'error', '-select_streams', stream, '-show_entries',
    'stream=width,height,duration:format=duration', '-of', 'json', path,
  ]);
  const { streams, format } = JSON.parse(raw);
  if (!streams.length) throw new Error(`Faixa ${stream} ausente em ${path}`);
  const { width, height, duration } = streams[0];
  return { width, height, duration: Number(duration ?? format.duration) };
}
