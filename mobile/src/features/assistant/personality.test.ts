import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ASSISTANT_PERSONALITY_MAX, configureApi, type AssistantPersonalityText, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';

vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn() } }));

import { toast } from '../../ui/Toast';
import { inLine } from './look';
import { DEBOUNCE_MS } from './model';
import {
  forgetPersonalities, keepMyPersonality, readPersonality, retryPersonality, showPersonality, takeTheirPersonality, usePersonality, writePersonality,
} from './personality';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' } as Server;
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
const down = () => json({ detail: { code: 'look_unavailable', msg: 'x' } }, 500);
let file: AssistantPersonalityText;
let sent: AssistantPersonalityText[];
let put: (body: AssistantPersonalityText) => Response | Promise<Response>;
let get: () => Response;
/** Como o servidor: só grava com o rev do que está no arquivo, e o rev sai do conteúdo. */
const save = ({ text, rev }: AssistantPersonalityText) => {
  if (rev !== file.rev) return json({ detail: { code: 'look_changed', msg: 'mudou' } }, 409);
  file = { text, rev: `rev:${text}` };
  return json(file);
};
const entry = () => usePersonality.getState().casa;
/** Passa a pausa da digitação e espera a fila inteira responder. */
const pause = async () => {
  await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
  await new Promise<void>((resolve) => inLine('casa', async () => resolve()));
};
let hide: () => void;

beforeEach(async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  vi.mocked(toast.erro).mockClear();
  file = { text: 'Fale pouco.', rev: 'r' };
  sent = [];
  put = save;
  get = () => json(file);
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
    if (init?.method !== 'PUT') return get();
    const body = JSON.parse(String(init.body)) as AssistantPersonalityText;
    sent.push(body);
    return put(body);
  });
  usePersonality.setState({}, true);
  hide = showPersonality('casa');
  readPersonality(casa);
  await vi.waitFor(() => expect(entry()?.saved?.text).toBe('Fale pouco.'));
});
afterEach(() => { hide(); forgetPersonalities(['casa']); vi.useRealTimers(); vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('grava uma vez na pausa, com o rev do que foi lido', async () => {
  for (const text of ['F', 'Fa', 'Fale muito.']) writePersonality(casa, text);
  expect(sent).toEqual([]);
  await pause();
  expect(sent).toEqual([{ rev: 'r', text: 'Fale muito.' }]);
  expect(entry()).toMatchObject({ saved: { text: 'Fale muito.' }, draft: null, saving: false, error: '' });
});

it('a falha mantém o texto digitado, e o Tentar de novo o grava', async () => {
  put = down;
  writePersonality(casa, 'Com humor.');
  await pause();
  expect(entry()).toMatchObject({ draft: { text: 'Com humor.' }, saving: false });
  expect(entry().error).toBeTruthy();
  readPersonality(casa);
  await pause();
  expect(entry().draft?.text).toBe('Com humor.');
  put = save;
  retryPersonality(casa);
  await pause();
  expect(file.text).toBe('Com humor.');
  expect(entry()).toMatchObject({ draft: null, error: '' });
});

it('a releitura automática que falha não avisa nem tira o texto da tela', async () => {
  get = down;
  readPersonality(casa);
  await pause();
  expect(entry()).toMatchObject({ saved: { text: 'Fale pouco.' }, error: '' });
});

it('a releitura que falha não troca a falha de gravação à vista', async () => {
  put = () => json({ detail: 'disco cheio' }, 500);
  writePersonality(casa, 'Com humor.');
  await pause();
  const { error } = entry();
  expect(error).toBeTruthy();
  get = down;
  readPersonality(casa);
  await pause();
  expect(entry()).toMatchObject({ error, draft: { text: 'Com humor.' } });
});

it('a primeira leitura que falha avisa, e o Tentar de novo também, até o texto chegar', async () => {
  usePersonality.setState({}, true);
  get = down;
  readPersonality(casa);
  await pause();
  expect(entry().error).toBeTruthy();
  retryPersonality(casa);
  await pause();
  expect(entry().error).toBeTruthy();
  get = () => json(file);
  retryPersonality(casa);
  await pause();
  expect(entry()).toMatchObject({ saved: file, error: '' });
});

it('o que foi digitado durante o envio grava depois, sobre o que acabou de entrar', async () => {
  let open!: () => void;
  const gate = new Promise<void>((resolve) => { open = resolve; });
  put = async (body) => { await gate; return save(body); };
  writePersonality(casa, 'Um');
  await vi.advanceTimersByTimeAsync(DEBOUNCE_MS);
  await vi.waitFor(() => expect(sent).toHaveLength(1));
  writePersonality(casa, 'Um dois');
  open();
  await pause();
  expect(sent.map((x) => x.rev)).toEqual(['r', 'rev:Um']);
  expect(file.text).toBe('Um dois');
});

it('o envio que gravou sem resposta não vira mudança de outro lugar', async () => {
  put = (body) => { save(body); return down(); };
  writePersonality(casa, 'Um');
  await pause();
  put = save;
  writePersonality(casa, 'Um dois');
  await pause();
  expect(file.text).toBe('Um dois');
  expect(entry()).toMatchObject({ theirs: null, draft: null });
});

it.each([
  ['gravar o meu', keepMyPersonality, 'O meu e mais'],
  ['ficar com o outro', takeTheirPersonality, 'O do editor.'],
])('mudou em outro lugar: nada é coberto até a pessoa escolher %s', async (_, choose, left) => {
  file = { text: 'O do editor.', rev: 'outro' };
  writePersonality(casa, 'O meu');
  await pause();
  writePersonality(casa, 'O meu e mais');
  await pause();
  expect(file.text).toBe('O do editor.');
  expect(entry()).toMatchObject({ theirs: { text: 'O do editor.' }, draft: { text: 'O meu e mais' } });
  choose(casa);
  await pause();
  expect(file.text).toBe(left);
  expect(entry()).toMatchObject({ theirs: null, draft: null, saved: { text: left } });
});

it('com a escolha aberta, a releitura traz o texto de agora do outro lugar', async () => {
  file = { text: 'O do editor.', rev: 'outro' };
  writePersonality(casa, 'O meu');
  await pause();
  file = { text: 'O do editor, mudado.', rev: 'outro2' };
  readPersonality(casa);
  await pause();
  expect(entry()).toMatchObject({ theirs: file, draft: { text: 'O meu' } });
  takeTheirPersonality(casa);
  expect(entry()).toMatchObject({ theirs: null, draft: null, saved: file });
});

it('acima do limite nada é enviado, e o texto fica', async () => {
  const long = 'é'.repeat(ASSISTANT_PERSONALITY_MAX + 1);
  writePersonality(casa, long);
  await pause();
  expect(sent).toEqual([]);
  expect(entry().draft?.text).toBe(long);
  writePersonality(casa, long.slice(1));
  await pause();
  expect(sent).toHaveLength(1);
});

it('com a folha já fechada, a falha vira aviso do app', async () => {
  put = down;
  writePersonality(casa, 'Com humor.');
  hide();
  await pause();
  expect(toast.erro).toHaveBeenCalledTimes(1);
  expect(entry().draft?.text).toBe('Com humor.');
});
