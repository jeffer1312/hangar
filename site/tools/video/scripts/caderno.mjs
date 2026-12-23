import { existsSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { asset, directory, ffmpeg, root } from './media.mjs';

const { values } = parseArgs({
  options: {
    story: { type: 'string', default: 'examples/caderno-ordens-contrarias.jsx' },
    frames: { type: 'string' }, draft: { type: 'boolean' }, music: { type: 'string' },
    sounds: { type: 'string', default: join(homedir(), '.claude/skills/media-use/audio/assets/sfx') },
    'no-sounds': { type: 'boolean' },
  },
});
const times = values.frames?.split(',').map(Number);
if (times?.some(t => !Number.isFinite(t) || t < 0)) throw new Error('--frames recebe segundos separados por vírgula, como 0,2.5,8');

const base = join(directory, 'out');
mkdirSync(base, { recursive: true });
const output = mkdtempSync(join(base, 'caderno-'));
const work = mkdtempSync(join(output, 'work-'));
const { bundle } = await import('@remotion/bundler');
const { renderMedia, renderStill, selectComposition } = await import('@remotion/renderer');

try {
  // O registro da composição fica em play(), no modelo, e não no arquivo da história.
  const serveUrl = await bundle({ entryPoint: resolve(directory, values.story), outDir: join(work, 'bundle'), ignoreRegisterRootWarning: true });
  const settings = { serveUrl, browserExecutable: process.env.VIDEO_BROWSER };
  const composition = await selectComposition({ ...settings, id: 'Caderno' });
  const { fps, durationInFrames } = composition;
  if (times) {
    const late = times.filter(t => t * fps >= durationInFrames);
    if (late.length) throw new Error('O vídeo tem ' + durationInFrames / fps + ' s. Fora dele: ' + late.join(', '));
    for (const [i, t] of times.entries()) {
      const frame = Math.min(durationInFrames - 1, Math.round(t * fps));
      await renderStill({ ...settings, composition, frame, scale: 0.3, output: join(work, i + '.png') });
    }
    const sheet = join(output, 'quadros.png');
    ffmpeg(['-i', join(work, '%d.png'), '-vf', 'tile=6x' + Math.ceil(times.length / 6), '-frames:v', '1', sheet]);
    console.log(sheet);
  } else {
    const cues = values['no-sounds'] ? [] : composition.props.sounds;
    const files = cues.map(([name]) => join(resolve(root, values.sounds), name + '.mp3'));
    const missing = [...new Set(files.filter(file => !existsSync(file)))];
    if (missing.length) throw new Error('Faltam efeitos. Indique a pasta em --sounds ou use --no-sounds:\n' + missing.join('\n'));
    if (values.music) files.push(asset(values.music));

    const silent = join(work, 'mudo.mp4');
    let shown = 0;
    await renderMedia({
      ...settings, composition, codec: 'h264', muted: true, concurrency: 2,
      scale: values.draft ? 0.5 : 1, crf: values.draft ? 26 : 17, outputLocation: silent,
      onProgress: ({ progress }) => { if (progress >= shown + 0.1) { shown = progress; console.log(Math.round(progress * 100) + '%'); } },
    });

    const seconds = durationInFrames / fps, stereo = 'aformat=sample_rates=48000:channel_layouts=stereo';
    const filters = cues.map(([, at, volume], i) => '[' + (i + 1) + ':a]' + stereo + ',volume=' + volume + ',adelay=' + Math.round(at * 1000) + ':all=1[a' + i + ']');
    if (values.music) filters.push('[' + files.length + ':a]loudnorm=I=-20:TP=-3,' + stereo + ',atrim=duration=' + seconds + ',afade=t=out:st=' + (seconds - 1.5) + ':d=1.5[a' + cues.length + ']');
    const audio = files.length ? ['-filter_complex', filters.join(';') + ';' + files.map((_, i) => '[a' + i + ']').join('') + 'amix=inputs=' + files.length + ':normalize=0:duration=longest,alimiter=limit=0.84:level=false[o]', '-map', '[o]', '-c:a', 'aac', '-b:a', '192k'] : [];
    const file = join(output, values.draft ? 'previa.mp4' : 'caderno.mp4');
    ffmpeg(['-i', silent, ...files.flatMap((f, i) => i < cues.length ? ['-i', f] : ['-stream_loop', '-1', '-i', f]), ...audio, '-map', '0:v', '-c:v', 'libx264', '-crf', values.draft ? '26' : '17',
      '-pix_fmt', 'yuv420p', '-r', '30', '-t', String(seconds), '-movflags', '+faststart', file]);
    console.log(file);
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
