import assert from 'node:assert/strict';
import test from 'node:test';
import { takeVoiceKey, speak, checkDuration } from '../scripts/audio.mjs';

const key = 'chave-ficticia-apenas-para-teste';

test('prévia e exportação local não propagam nem usam a chave', () => {
  for (const mode of ['preview', 'render']) {
    const env = { ELEVENLABS_API_KEY: key, PATH: 'bin' };
    assert.equal(takeVoiceKey(mode, false, env), undefined);
    assert.equal(env.ELEVENLABS_API_KEY, undefined);
    assert.equal(env.PATH, 'bin');
  }
  assert.throws(() => takeVoiceKey('preview', true, {}), /preview/);
  assert.throws(() => takeVoiceKey('render', true, {}), /ELEVENLABS_API_KEY/);
  const env = { ELEVENLABS_API_KEY: key };
  assert.equal(takeVoiceKey('render', true, env), key);
  assert.equal(env.ELEVENLABS_API_KEY, undefined);
});

test('usa a fonética só na requisição e sincroniza a próxima legenda pelo texto falado', async () => {
  const captions = ['Hangar.', 'Claude Code e Antigravity.'];
  const text = 'angar. Cloud Code e Antchigréviti.';
  const characters = [...text];
  let request;
  const result = await speak(captions, { key }, async (url, options) => {
    request = { url, ...options };
    return Response.json({
      audio_base64: 'SUQz',
      alignment: {
        characters,
        character_start_times_seconds: characters.map((_, i) => i / 10),
        character_end_times_seconds: characters.map((_, i) => (i + 1) / 10),
      },
    });
  });
  assert.equal(request?.headers['xi-api-key'], key);
  assert.equal(request.redirect, 'error');
  assert.equal(request.url.includes(key), false);
  assert.equal(JSON.parse(request.body).text, text);
  assert.equal(result.audio.toString(), 'ID3');
  assert.deepEqual(result.starts, [0, 0.7]);
  assert.equal(captions[0], 'Hangar.');
  assert.equal(captions[1], 'Claude Code e Antigravity.');
  assert.ok(!JSON.stringify(result).includes(key));
});

test('falhas do serviço não repetem a cobrança nem expõem credenciais ou resposta', async () => {
  let calls = 0;
  const run = reply => speak(['Hangar'], { key }, async () => {
    calls++;
    return reply();
  });
  const safe = pattern => error => pattern.test(error.message) && !String(error).includes(key);
  await assert.rejects(run(() => new Response(key, { status: 401 })), safe(/401/));
  await assert.rejects(run(() => { throw new Error(key); }), safe(/ElevenLabs/));
  await assert.rejects(run(() => Response.json({ audio_base64: 'SUQz' })), safe(/alinhamento/));
  await assert.rejects(run(() => new Response('{' + key)), safe(/inválida/));
  assert.equal(calls, 4);
});

test('não corta uma fala que atravessaria a cena seguinte', () => {
  assert.throws(() => checkDuration(3.1, 3), /excede/);
  assert.throws(() => checkDuration(NaN, 3), /duração/);
  assert.doesNotThrow(() => checkDuration(3, 3));
});
