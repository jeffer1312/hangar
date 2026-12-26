import { beforeEach, expect, test, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { _resetAiConsentForTests, answerAiConsent, currentAiConsentRequest, ensureAiConsent, hasAiConsent, registerAiConsentHost, requireAiConsent, subscribeAiConsent } from './aiConsent';

import { DEMO_BASE_URL } from '../../net/demo';

// O testSetup troca o portão por um que sempre aceita; aqui vale o de verdade.
vi.unmock('./aiConsent');

const disk = vi.hoisted(() => ({ values: new Map<string, boolean>() }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getBoolean: (key: string) => disk.values.get(key),
  set: (key: string, value: boolean) => { disk.values.set(key, value); },
}) }));

beforeEach(() => {
  disk.values.clear();
  _resetAiConsentForTests();
  // A folha montada na raiz, como no app.
  registerAiConsentHost();
});

// Um envio como os do app: só sai depois do portão.
async function send(sent: string[], text: string) {
  if (await ensureAiConsent()) sent.push(text);
}

test('Continuar grava o aceite no aparelho e o próximo envio não pergunta de novo', async () => {
  const sent: string[] = [];
  const first = send(sent, 'oi');
  const request = currentAiConsentRequest();
  expect(request).not.toBeNull();
  answerAiConsent(request!, true);
  await first;
  expect(sent).toEqual(['oi']);
  expect(disk.values.get('ai.consent.v1')).toBe(true);

  // Outra abertura do app: só o que ficou gravado lembra o aceite.
  _resetAiConsentForTests();
  expect(hasAiConsent()).toBe(true);
  await send(sent, 'de novo');
  expect(currentAiConsentRequest()).toBeNull();
  expect(sent).toEqual(['oi', 'de novo']);
});

test('Agora não cancela o envio, não grava nada e o próximo envio pergunta de novo', async () => {
  const sent: string[] = [];
  const first = send(sent, 'oi');
  answerAiConsent(currentAiConsentRequest()!, false);
  await first;
  expect(sent).toEqual([]);
  expect(disk.values.has('ai.consent.v1')).toBe(false);
  expect(hasAiConsent()).toBe(false);

  const second = send(sent, 'oi');
  expect(currentAiConsentRequest()).not.toBeNull();
  answerAiConsent(currentAiConsentRequest()!, false);
  await second;
  expect(sent).toEqual([]);
});

test('toque repetido com a folha aberta não envia de novo: só o primeiro segue', async () => {
  const shown = vi.fn();
  subscribeAiConsent(shown);
  const sent: string[] = [];
  const first = send(sent, 'oi');
  const second = send(sent, 'oi');
  expect(shown).toHaveBeenCalledTimes(1);
  answerAiConsent(currentAiConsentRequest()!, true);
  await Promise.all([first, second]);
  expect(sent).toEqual(['oi']);
});

test('sem a folha montada o envio volta recusado na hora, em vez de esperar para sempre', async () => {
  _resetAiConsentForTests();
  // O Composer assina as mudanças do portão, mas não é a folha: não pode contar como quem responde.
  subscribeAiConsent(() => {});
  await expect(ensureAiConsent()).resolves.toBe(false);
  expect(currentAiConsentRequest()).toBeNull();
});

test('a folha desmontada com o pedido na tela recusa o envio que esperava', async () => {
  _resetAiConsentForTests();
  const unregister = registerAiConsentHost();
  const pending = ensureAiConsent();
  expect(currentAiConsentRequest()).not.toBeNull();
  unregister();
  await expect(pending).resolves.toBe(false);
  expect(currentAiConsentRequest()).toBeNull();
});

test('resposta de uma folha já respondida não vale para a seguinte', async () => {
  const first = ensureAiConsent();
  const old = currentAiConsentRequest()!;
  answerAiConsent(old, false);
  await expect(first).resolves.toBe(false);

  const second = ensureAiConsent();
  answerAiConsent(old, true);
  expect(currentAiConsentRequest()).not.toBeNull();
  expect(hasAiConsent()).toBe(false);
  answerAiConsent(currentAiConsentRequest()!, false);
  await expect(second).resolves.toBe(false);
});

test('requireAiConsent recusado falha com o motivo, para quem relata por exceção', async () => {
  const pending = requireAiConsent();
  answerAiConsent(currentAiConsentRequest()!, false);
  await expect(pending).rejects.toThrow(m.ai_consent_declined());
});

test('a demonstração dispensa o aviso sem valer como aceite para os outros servidores', () => {
  expect(hasAiConsent(DEMO_BASE_URL)).toBe(true);
  expect(hasAiConsent('http://pc.test:8765')).toBe(false);
  expect(hasAiConsent()).toBe(false);
  expect(disk.values.has('ai.consent.v1')).toBe(false);
});
