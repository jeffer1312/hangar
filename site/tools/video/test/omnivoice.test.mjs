import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import test from 'node:test';
import { cueTimes, musicLevel, spoken } from '../scripts/audio.mjs';
import { synthesize } from '../scripts/omnivoice.mjs';
import { voiceCacheDir } from '../scripts/voice-clips.mjs';
import { prepare } from '../scripts/story.mjs';

function sandbox() {
  const dir = mkdtempSync(join(tmpdir(), 'omnivoice-'));
  const jobs = [];
  // Dublê do Colab: escreve um arquivo por fala pedida, como o worker remoto.
  const generate = async (clips, job, scratch) => {
    jobs.push({ clips, job });
    const out = join(scratch, 'out');
    mkdirSync(out);
    for (const clip of clips) writeFileSync(join(out, clip.id + '.wav'), clip.text);
  };
  return { cache: join(dir, 'cache'), jobs, generate, done: () => rmSync(dir, { recursive: true, force: true }) };
}

test('só liga a GPU para falas que ainda não estão no cache', async () => {
  const box = sandbox();
  try {
    const options = { voice: 'thalia', cache: box.cache, generate: box.generate, log: () => {} };
    const first = await synthesize([
      { text: 'Abra o terminal.', style: 'calmo' },
      { text: 'Abra o terminal.', style: 'calmo' },
      { text: 'Abra o terminal.', style: 'animado' },
    ], options);
    assert.equal(box.jobs.length, 1);
    assert.equal(box.jobs[0].clips.length, 2);
    assert.equal(first[0], first[1]);
    assert.notEqual(first[0], first[2]);
    assert.ok(first.every(existsSync));
    assert.match(box.jobs[0].job.voice.url, /^https:\/\//);

    const again = await synthesize([{ text: 'Abra o terminal.', style: 'calmo' }], options);
    assert.equal(box.jobs.length, 1);
    assert.equal(again[0], first[0]);
  } finally {
    box.done();
  }
});

test('falha no meio guarda no cache as falas que ficaram prontas', async () => {
  const box = sandbox();
  try {
    const options = { voice: 'thalia', cache: box.cache, log: () => {} };
    const partial = async (clips, job, scratch) => {
      const out = join(scratch, 'out');
      mkdirSync(out);
      writeFileSync(join(out, clips[0].id + '.wav'), clips[0].text);
      throw new Error('CUDA sem memória');
    };
    const requests = [{ text: 'Primeira.', style: 'animado' }, { text: 'Segunda.', style: 'animado' }];
    await assert.rejects(synthesize(requests, { ...options, generate: partial }), /CUDA/);
    await synthesize(requests, { ...options, generate: box.generate });
    assert.deepEqual(box.jobs[0].clips.map(c => c.text), ['Segunda.']);
  } finally {
    box.done();
  }
});

test('o estilo calmo fala as exclamações com ponto e o animado mantém', async () => {
  const box = sandbox();
  try {
    const files = await synthesize([
      { text: 'Pronto! Funciona!!', style: 'calmo' },
      { text: 'Pronto! Funciona!!', style: 'animado' },
    ], { voice: 'thalia', cache: box.cache, generate: box.generate, log: () => {} });
    assert.equal(readFileSync(files[0], 'utf8'), 'Pronto. Funciona.');
    assert.equal(readFileSync(files[1], 'utf8'), 'Pronto! Funciona!!');
  } finally {
    box.done();
  }
});

test('estilo ou voz inexistente falha antes de ligar a GPU', async () => {
  const box = sandbox();
  try {
    const options = { voice: 'thalia', cache: box.cache, generate: box.generate, log: () => {} };
    await assert.rejects(synthesize([{ text: 'Oi.', style: 'sussurro' }], options), /calmo/);
    await assert.rejects(synthesize([{ text: 'Oi.', style: 'calmo' }], { ...options, voice: 'outra' }), /thalia/);
    assert.equal(box.jobs.length, 0);
  } finally {
    box.done();
  }
});

test('a legenda troca quando a fala anterior termina, com respiro maior no fim da frase', () => {
  const { starts, end } = cueTimes(['No Hangar, acompanhe as alterações', 'e confira os testes.', 'Pronto.'], [2, 1.5, 1]);
  assert.deepEqual(starts, [0, 2.12, 3.97]);
  assert.equal(end, 4.97);
});

test('a pronúncia aprovada entra na fala, não na legenda', () => {
  assert.equal(spoken('Hangar com Claude Code'), 'angar com Cloud Code');
});

test('a música fica 12 dB abaixo da voz por padrão e aceita outro nível', () => {
  assert.equal(musicLevel(), -29);
  assert.equal(musicLevel(6), -23);
  assert.throws(() => musicLevel(-3), /music-below/);
  assert.throws(() => musicLevel(NaN), /music-below/);
});

test('o roteiro aceita estilo de voz por cena', () => {
  const catalog = { demo: { file: 'demo.mp4', safe: [0, 0, 100, 100], duration: 10 } };
  const scene = { clip: 'demo', start: 0, duration: 2, title: ['A'], captions: ['B'], horizontal: [0, 0, 100, 100], vertical: [0, 0, 50, 100] };
  const probe = () => ({ width: 100, height: 100, duration: 10 });
  assert.equal(prepare([{ ...scene, style: 'animado' }], catalog, probe)[0].style, 'animado');
  assert.throws(() => prepare([{ ...scene, style: '' }], catalog, probe), /estilo/);
});

test('guarda ao lado de cada fala o texto falado, também nas que já estavam no cache', async () => {
  const box = sandbox();
  try {
    const options = { voice: 'thalia', cache: box.cache, generate: box.generate, log: () => {} };
    const [wav] = await synthesize([{ text: 'Abra o terminal!', style: 'calmo' }], options);
    const sidecar = wav.replace(/\.wav$/, '.json');
    assert.deepEqual(JSON.parse(readFileSync(sidecar, 'utf8')), { text: 'Abra o terminal.', style: 'calmo', engine: 'OmniVoice' });

    rmSync(sidecar);
    await synthesize([{ text: 'Abra o terminal!', style: 'calmo' }], options);
    assert.equal(box.jobs.length, 1);
    assert.equal(JSON.parse(readFileSync(sidecar, 'utf8')).text, 'Abra o terminal.');
  } finally {
    box.done();
  }
});

test('o cache de falas fica fora do checkout, sob XDG_CACHE_HOME absoluto', () => {
  const xdg = join(tmpdir(), 'xdg');
  assert.equal(voiceCacheDir({ XDG_CACHE_HOME: xdg }), join(xdg, 'hangar', 'video', 'voice-cache'));
  assert.ok(isAbsolute(voiceCacheDir({ XDG_CACHE_HOME: 'relativo' })));
});
