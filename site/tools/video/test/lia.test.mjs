import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { narrator } from '../scripts/narrator.mjs';
import { loadLia } from '../scripts/voxcpm.mjs';

function fixture(t) {
  const home = mkdtempSync(join(tmpdir(), 'hangar-lia-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const dir = join(home, 'vozes/lia');
  mkdirSync(dir, { recursive: true });
  const profile = {
    nome: 'Lia natural', motor: 'VoxCPM2', modelo: 'openbmb/VoxCPM2',
    pacote: 'voxcpm==2.0.3', revisao: 'a'.repeat(40),
    opcoes: {
      prompt_text: 'Uma frase de exemplo.', reference_wav_path: 'voz.wav', prompt_wav_path: 'voz.wav',
      normalize: false, denoise: false, cfg_value: 2, inference_timesteps: 18, max_len: 620,
    },
    pronuncia: { Codex: 'Códex', 'hangar.dev.br': 'angar ponto dév ponto bê érre' },
  };
  const save = () => writeFileSync(join(dir, 'perfil.json'), JSON.stringify(profile));
  const wav = Buffer.from('524946462600000057415645666d7420100000000100010080bb0000007701000200100064617461020000000100', 'hex');
  writeFileSync(join(dir, 'voz.wav'), wav);
  save();
  const enable = () => writeFileSync(join(home, 'voz-padrao.json'),
    JSON.stringify({ nome: profile.nome, perfil: 'vozes/lia/perfil.json' }));
  return { home, dir, profile, save, enable, wav };
}

test('só o render com perfil pessoal assume a Lia, sem substituir escolhas explícitas', t => {
  const { home, enable } = fixture(t);
  assert.equal(narrator('render', {}, home), undefined);
  assert.throws(() => narrator('render', { lia: true }, home), /voz-padrao/);
  enable();
  assert.equal(typeof narrator('render', {}, home).synthesize, 'function');
  assert.equal(narrator('preview', {}, home), undefined);
  for (const option of [{ voice: true }, { narration: 'voz.wav' }, { 'no-voice': true }]) {
    assert.equal(narrator('render', option, home), undefined);
    assert.throws(() => narrator('render', { ...option, lia: true }, home), /apenas uma/);
  }
  assert.match(narrator('render', { omnivoice: 'thalia' }, home).credit, /Thalia/);
  assert.throws(() => narrator('preview', { lia: true }, home), /preview/);
  assert.throws(() => narrator('render', { voice: true, 'cache-only': true }, home), /cache-only/);
  assert.throws(() => narrator('render', { style: 'calmo' }, home), /style/);
});

test('erro de leitura dos dois arquivos não expõe a transcrição no terminal', t => {
  const { home, dir, enable } = fixture(t);
  for (const [base, name] of [[home, 'voz-padrao.json'], [dir, 'perfil.json']]) {
    enable();
    writeFileSync(join(base, name), '{"prompt_text":"fala-reservada",}');
    assert.throws(() => loadLia({ home }), error =>
      error.message.includes(name) && !error.stack.includes('fala-reservada') && !error.cause);
  }
});

test('perfil inválido interrompe a seleção sem trocar de voz ou acessar o Colab', t => {
  const { home, dir, profile, save, enable, wav } = fixture(t);
  enable();
  for (const key of ['inference_timesteps', 'max_len']) {
    const previous = profile.opcoes[key];
    for (const value of [0, -1]) {
      profile.opcoes[key] = value;
      save();
      assert.throws(() => narrator('render', {}, home), /perfil.json/);
    }
    profile.opcoes[key] = previous;
  }
  save();
  writeFileSync(join(dir, 'voz.wav'), wav.subarray(0, -1));
  assert.throws(() => narrator('render', {}, home), /WAV/);
  writeFileSync(join(dir, 'voz.wav'), wav.fill(0, 44));
  assert.throws(() => narrator('render', {}, home), /WAV/);
  profile.opcoes.prompt_wav_path = profile.opcoes.reference_wav_path = '../../voz-padrao.json';
  save();
  assert.throws(() => narrator('render', {}, home), /fora da pasta/);
  assert.equal(narrator('preview', {}, home), undefined);
});

test('Lia usa referência e pronúncia pessoais, sem mudar a legenda nem o estilo da voz', async t => {
  const { home, dir, enable, wav, profile, save } = fixture(t);
  enable();
  const cache = join(home, 'cache');
  const text = 'Hangar com Codex e Claude Code em hangar.dev.br!';
  const requests = [{ text, style: 'calmo' }, { text, style: 'animado' }];
  const generate = async (clips, job, scratch, log, worker, reference) => {
    assert.equal(job.prompt, profile.opcoes.prompt_text);
    assert.equal(job.revision, profile.revisao);
    assert.equal(job.cfg, 2);
    assert.equal(job.steps, 18);
    assert.ok(reference.equals(wav));
    assert.ok(!JSON.stringify(job).includes(home));
    assert.match(worker, /voxcpm_job\.py$/);
    assert.deepEqual(clips.map(c => c.text), ['angar com Códex e Cloud Code em angar ponto dév ponto bê érre!']);
    mkdirSync(join(scratch, 'out'));
    writeFileSync(join(scratch, 'out', clips[0].id + '.wav'), wav);
  };
  const lia = loadLia({ home });
  const [first, duplicate] = await lia.synthesize(requests, { cache, generate });
  assert.equal(first, duplicate);
  assert.equal(requests[0].text, text);
  const offline = { cache, cacheOnly: true, generate: () => assert.fail('Colab acionado') };
  assert.deepEqual(await lia.synthesize([{ text }], offline), [first]);
  await assert.rejects(lia.synthesize([{ text: 'Outra fala.' }], offline), /cache/);
  profile.opcoes.cfg_value = 2.1;
  save();
  await assert.rejects(loadLia({ home }).synthesize([{ text }], offline), /cache/);
  profile.opcoes.cfg_value = 2;
  save();
  const other = Buffer.from(wav);
  other[44] = 3;
  writeFileSync(join(dir, 'voz.wav'), other);
  await assert.rejects(loadLia({ home }).synthesize([{ text }], offline), /cache/);
});
