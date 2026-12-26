import { afterEach, describe, expect, it } from 'vitest';
import { getLocale, overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { voiceRequest, voiceRequestOf, voiceToSend } from './voiceRequest';

const original = getLocale;
afterEach(() => overwriteGetLocale(original));

// Por extenso: é por esta frase que a conversa reconhece a fala nas mensagens já enviadas.
describe.each([
  ['pt', 'Este é o áudio (2:14) do que eu falei: transcreva e trate como o meu pedido.', 'Este é o áudio do que eu falei: transcreva e trate como o meu pedido.'],
  ['en', 'This is a recording (2:14) of what I said: transcribe it and treat it as my request.', 'This is a recording of what I said: transcribe it and treat it as my request.'],
] as const)('pedido que acompanha a fala em %s', (locale, timed, plain) => {
  it('é a frase combinada, com e sem a duração', () => {
    overwriteGetLocale(() => locale);
    expect(voiceRequest(134_000)).toBe(timed);
    expect(voiceRequest()).toBe(plain);
  });

  it('é reconhecido por um aparelho no outro idioma, só no arquivo que ele segue', () => {
    overwriteGetLocale(() => (locale === 'pt' ? 'en' : 'pt'));
    const message = `📎 arquivo: /up/1-musica.m4a 📎 arquivo: /up/2-ditado.wav ${timed}`;
    expect(voiceRequestOf(message, '2-ditado.wav')).toEqual({ durationMs: 134_000 });
    expect(voiceRequestOf(message, '1-musica.m4a')).toBeNull();
    expect(voiceRequestOf(`/up/2-ditado.wav ${plain}`, '2-ditado.wav')).toEqual({});
  });
});

it('a fala que ainda não saiu diz a duração, e sem ela só que há áudio', () => {
  overwriteGetLocale(() => 'pt');
  expect(voiceToSend(134_000)).toBe('Áudio de 2:14 para enviar');
  expect(voiceToSend()).toBe('Áudio para enviar');
});
