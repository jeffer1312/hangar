import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { asset, directory, ffmpeg, probe, root } from './media.mjs';
import { formats, fps, prepare } from './story.mjs';
import { musicLevel, soundtrack, takeVoiceKey } from './audio.mjs';
import { styleSpec, synthesize, voiceSpec } from './omnivoice.mjs';

const [mode, ...args] = process.argv.slice(2);
const { values } = parseArgs({
  args,
  options: {
    story: { type: 'string', default: 'examples/desktop.json' },
    catalog: { type: 'string', default: 'catalog.json' },
    voice: { type: 'boolean' }, narration: { type: 'string' }, music: { type: 'string' },
    omnivoice: { type: 'string' }, style: { type: 'string' },
    'music-below': { type: 'string', default: '12' },
  },
});
const key = takeVoiceKey(mode, values.voice, process.env);
if (!['preview', 'render'].includes(mode)) throw new Error('Use preview ou render');
for (const option of ['omnivoice', 'style', 'narration', 'music']) {
  if (values[option] !== undefined && !values[option].trim()) throw new Error(`--${option} precisa de um valor`);
}
if (values.omnivoice !== undefined && mode !== 'render') throw new Error('preview não gera voz');
if (values.style !== undefined && values.omnivoice === undefined) throw new Error('--style só vale com --omnivoice');
const style = values.style ?? 'calmo';
if (values.omnivoice) styleSpec(voiceSpec(values.omnivoice), style);
if (!/^\s*\d+(\.\d+)?\s*$/.test(values['music-below'])) throw new Error('--music-below vai de 0 a 40 dB abaixo da voz');
const musicBelow = Number(values['music-below']);
musicLevel(musicBelow);
const preview = mode === 'preview';
const read = file => JSON.parse(readFileSync(resolve(directory, file), 'utf8'));
const scenes = prepare(read(values.story), read(values.catalog), file => probe(asset(file)));
const frames = scenes.at(-1).from + scenes.at(-1).frames + 3 * fps;
const base = join(directory, 'out');
mkdirSync(base, { recursive: true });
const output = mkdtempSync(join(base, mode + '-'));
console.log('Pasta da produção:', output);
const work = mkdtempSync(join(output, 'work-'));
const media = join(work, 'media');
mkdirSync(media);

try {
  // Só os recortes autorizados chegam ao navegador, sem áudio da captura.
  for (const [i, scene] of scenes.entries()) {
    for (const id of Object.keys(formats)) {
      const [x, y, w, h] = scene[id];
      ffmpeg(['-ss', String(scene.start), '-i', asset(scene.file), '-an',
        '-vf', `fps=${fps},crop=${w}:${h}:${x}:${y}:exact=1,pad=ceil(iw/2)*2:ceil(ih/2)*2`,
        '-frames:v', String(scene.frames), '-c:v', 'libx264', '-crf', '15',
        '-pix_fmt', 'yuv420p', join(media, `${id}-${i}.mp4`)]);
    }
  }
  copyFileSync(join(root, 'desktop-native/assets/fonts/inter/InterVariable.woff2'), join(media, 'inter.woff2'));
  const { bundle } = await import('@remotion/bundler');
  const { renderMedia, selectComposition } = await import('@remotion/renderer');
  const serveUrl = await bundle({
    entryPoint: join(directory, 'templates/film.jsx'), publicDir: media, outDir: join(work, 'bundle'),
  });
  // Um navegador ausente deve falhar antes de qualquer síntese paga.
  const settings = { serveUrl, browserExecutable: process.env.VIDEO_BROWSER };
  const jobs = [];
  for (const [id, [width, height]] of Object.entries(formats)) {
    const inputProps = { id, width, height, fps, frames, scenes };
    const composition = await selectComposition({ ...settings, inputProps, id: 'Hangar' });
    jobs.push({ id, composition, inputProps });
  }
  const mix = await soundtrack(scenes, {
    key, voice: process.env.VIDEO_VOICE_ID, model: process.env.VIDEO_VOICE_MODEL,
    music: values.music, narration: values.narration, musicBelow,
    omnivoice: values.omnivoice && {
      style,
      synthesize: requests => synthesize(requests, { voice: values.omnivoice }),
    },
  }, output, frames / fps);
  for (const { id, composition, inputProps } of jobs) {
    const file = join(output, id + '.mp4');
    const silent = join(work, id + '.mp4');
    await renderMedia({
      ...settings, inputProps,
      // A seleção do navegador copia as cenas antes de a voz definir os tempos.
      composition: { ...composition, props: { ...composition.props, scenes } },
      codec: 'h264', concurrency: 2, muted: true,
      scale: preview ? 0.5 : 1, crf: preview ? 23 : 17, outputLocation: silent,
    });
    const audio = mix ? ['-i', mix, '-map', '0:v', '-map', '1:a'] : [];
    ffmpeg(['-i', silent, ...audio, '-c', 'copy', '-movflags', '+faststart', file]);
    console.log(file);
  }
  if (values.omnivoice) console.log('Crédito obrigatório na publicação:', voiceSpec(values.omnivoice).credit);
} finally {
  rmSync(work, { recursive: true, force: true });
}
