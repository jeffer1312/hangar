import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, moveLookPiece, type AssistantLookView, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';

const phone = vi.hoisted(() => new Map<string, string>());
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => phone.get(key), set: (key: string, value: string) => { phone.set(key, value); },
}) }));

import {
  changeAssistantLook, forgetAssistantLooks, keepAssistantLooks, readAssistantLook, resetAssistantLook, retryAssistantLook, undoLookReset, useAssistantLook,
} from './look';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' } as Server;
const piece = (id: string) => ({ id, on: true, side: 'left' as const });
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
const changed = () => json({ detail: { code: 'look_changed', msg: 'mudou' } }, 409);
let file: AssistantLookView;
let sent: Record<string, unknown>[];
let patch: (body: Record<string, unknown>) => Response | Promise<Response>;
const save = ({ rev: _, ...change }: Record<string, unknown>) => {
  file = { ...file, rev: `${file.rev}+`, look: { ...file.look, ...change } };
  return json(file);
};
const entry = () => useAssistantLook.getState().byServer.casa;
const onDisk = () => JSON.parse(phone.get('assistant.look.v1') ?? '{}');
let undo: (body: Record<string, unknown>) => Response;
let read: () => Response;
const down = () => json({ detail: { code: 'look_unavailable', msg: 'x' } }, 500);

beforeEach(async () => {
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  phone.clear();
  sent = [];
  patch = save;
  read = () => json(file);
  file = { rev: 'r', error: null, characters: ['orb', 'owl'], images: [], undo: null,
    look: { version: 1, character: 'orb', accent: '#7c87e8', surface: 'auto', background: null, personality: 'direct', pieces: [piece('needs_you'), piece('to_open'), piece('reply')] } };
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    if (!init?.method || init.method === 'GET') return read();
    const body = JSON.parse(String(init.body)) as Record<string, unknown>;
    if (String(url).endsWith('/look/undo')) return undo(body);
    sent.push(body);
    return patch(body);
  });
  useAssistantLook.setState({ owner: null, byServer: {} });
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry()?.view?.rev).toBe('r'));
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('toques seguidos gravam na ordem, cada um sobre o anterior', async () => {
  for (const accent of ['#ff7a59', '#2ec4b6', '#f0b429']) changeAssistantLook(casa, () => ({ accent }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent).toEqual([{ rev: 'r', accent: '#ff7a59' }, { rev: 'r+', accent: '#2ec4b6' }, { rev: 'r++', accent: '#f0b429' }]);
  expect(entry().view?.look.accent).toBe('#f0b429');
});

it('com outra mudança no meio, relê e repete a mesma sobre a ordem nova', async () => {
  patch = (body) => {
    if (sent.length > 1) return save(body);
    file = { ...file, rev: 'outro', look: { ...file.look, accent: '#e86aa6', pieces: [piece('to_open'), piece('needs_you'), piece('reply')] } };
    return changed();
  };
  changeAssistantLook(casa, (look) => ({ pieces: moveLookPiece(look.pieces, 'reply', 0) }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent[1].rev).toBe('outro');
  expect(entry().view?.look.pieces.map((p) => p.id)).toEqual(['reply', 'to_open', 'needs_you']);
  expect(entry().view?.look.accent).toBe('#e86aa6');
});

const switchedOff = () => {
  file = { ...file, rev: 'outro', look: { ...file.look, pieces: file.look.pieces.map((p) => (p.id === 'to_open' ? { ...p, on: false } : p)) } };
};
const moveReplyUp = () => changeAssistantLook(casa, (look) => ({ pieces: moveLookPiece(look.pieces, 'reply', 0) }));
const shownPieces = () => entry().view?.look.pieces.map((p) => [p.id, p.on]);

it('a peça que outro aparelho desliga com a mudança daqui na fila continua desligada', async () => {
  let open!: () => void;
  const gate = new Promise<void>((resolve) => { open = resolve; });
  // Como o servidor: só grava com o rev do que está no arquivo.
  patch = async (body) => { await gate; return body.rev === file.rev ? save(body) : changed(); };
  changeAssistantLook(casa, () => ({ accent: '#ff7a59' }));
  moveReplyUp();
  await vi.waitFor(() => expect(sent).toHaveLength(1));
  switchedOff();
  open();
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(shownPieces()).toEqual([['reply', true], ['to_open', false], ['needs_you', true]]);
  expect(entry().view?.look.accent).toBe('#ff7a59');
});

it('o Tentar de novo relê antes e mantém o que o outro aparelho mudou durante a falha', async () => {
  patch = down;
  moveReplyUp();
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  switchedOff();
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent.at(-1)?.rev).toBe('outro');
  expect(shownPieces()).toEqual([['reply', true], ['to_open', false], ['needs_you', true]]);
});

it('com a aparência só do disco nada é gravado antes de a máquina responder a leitura', async () => {
  useAssistantLook.setState({ byServer: { casa: { view: entry().view, jobs: [], failed: null } } });
  read = down;
  moveReplyUp();
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  expect(sent).toEqual([]);
  switchedOff();
  read = () => json(file);
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent.map((x) => x.rev)).toEqual(['outro']);
});

it('mudou de novo na repetição: diz o motivo, e o Tentar de novo refaz', async () => {
  patch = changed;
  changeAssistantLook(casa, () => ({ character: 'owl' }));
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  expect(sent).toHaveLength(2);
  expect(entry().view?.look.character).toBe('orb');
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.look.character).toBe('owl'));
  expect(entry().failed).toBeNull();
});

it('o app reaberto traz a última aparência e de quem ela é; a máquina removida some', async () => {
  vi.resetModules();
  const reopened = await import('./look');
  expect(reopened.useAssistantLook.getState()).toMatchObject({ owner: 'casa', byServer: { casa: { view: { rev: 'r' }, jobs: [] } } });
  forgetAssistantLooks(['casa']);
  expect(useAssistantLook.getState()).toEqual({ owner: null, byServer: {} });
  expect(onDisk()).toEqual({ owner: null, views: {} });
});

it('a resposta que chega depois de a máquina sair não a traz de volta, na memória nem no disco', async () => {
  let answer!: (r: Response) => void;
  const gate = new Promise<Response>((resolve) => { answer = resolve; });
  patch = () => gate;
  changeAssistantLook(casa, () => ({ accent: '#ff7a59' }));
  await vi.waitFor(() => expect(sent).toHaveLength(1));
  forgetAssistantLooks(['casa']);
  answer(json({ ...file, rev: 'tarde' }));
  // A máquina que volta com o mesmo id lê a dela, depois da resposta velha.
  file = { ...file, rev: 'nova' };
  readAssistantLook(casa);
  expect(entry()).toBeUndefined();
  await vi.waitFor(() => expect(entry()?.view?.rev).toBe('nova'));
  expect(onDisk().views.casa.rev).toBe('nova');
});

it('o que estava no disco de uma máquina que não existe mais é descartado', () => {
  keepAssistantLooks(['casa']);
  expect(onDisk().owner).toBe('casa');
  keepAssistantLooks(['outra']);
  expect(onDisk()).toEqual({ owner: null, views: {} });
});

it('o Voltar ao padrão se desfaz pelo id que o servidor devolveu, até algo mudar depois', async () => {
  const painted = file = { ...file, look: { ...file.look, accent: '#2ec4b6' } };
  const undone: unknown[] = [];
  undo = (body) => { undone.push(body); return json({ ...painted, rev: 'r-volta' }); };
  patch = (body) => { save(body); file = { ...file, undo: `u${sent.length}` }; return json(file); };
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.look.accent).toBe('#2ec4b6'));
  resetAssistantLook(casa);
  await vi.waitFor(() => expect(entry().undo).toBe('u1'));
  expect(entry().view?.look.accent).toBe('#7c87e8');
  undoLookReset(casa, 'u1');
  await vi.waitFor(() => expect(entry().view?.look.accent).toBe('#2ec4b6'));
  expect(undone).toEqual([{ id: 'u1' }]);
  expect(entry().undo).toBeNull();
  resetAssistantLook(casa);
  changeAssistantLook(casa, () => ({ accent: '#e86aa6' }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().undo).toBeNull();
});

it('o Desfazer recusado diz o motivo e não fica para repetir', async () => {
  undo = changed;
  undoLookReset(casa, 'u1');
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  expect(entry().failed?.jobs).toEqual([]);
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().failed).toBeNull());
});
