import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { _limparEsfriamentoParaTestes, ASSISTANT_AGENDA_API, configureApi, moveLookPiece, toggleLookPiece, type AssistantLookView, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';

const phone = vi.hoisted(() => new Map<string, string>());
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => phone.get(key), set: (key: string, value: string) => { phone.set(key, value); },
}) }));

import {
  changeAssistantLook, deleteOwnCharacter, forgetAssistantLooks, keepAssistantLooks, keepLookApi, readAssistantLook, resetAssistantLook, retryAssistantLook, undoLookReset, useAssistantLook, wearDrawing,
} from './look';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' } as Server;
const API = ASSISTANT_AGENDA_API;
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
/** O `POST /drawing/use` e o `DELETE` de uma imagem. */
let draw: (body: Record<string, unknown>) => Response;
let drop: (path: string) => Response;
/** Uma volta inteira da fila: o que a resposta já lida ainda ia gravar, gravou. */
const settle = () => new Promise<void>((resolve) => setImmediate(resolve));
const down = () => json({ detail: { code: 'look_unavailable', msg: 'x' } }, 500);

beforeEach(async () => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  phone.clear();
  sent = [];
  patch = save;
  read = () => json(file);
  file = { rev: 'r', error: null, characters: ['orb', 'owl'], images: [], undo: null,
    look: { version: 1, character: 'orb', accent: '#7c87e8', surface: 'auto', background: null, personality: 'direct', pieces: [piece('needs_you'), piece('to_open'), piece('reply')] } };
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    if (!init?.method || init.method === 'GET') return read();
    if (init.method === 'DELETE') return drop(new URL(String(url)).pathname);
    const body = JSON.parse(String(init.body)) as Record<string, unknown>;
    if (String(url).endsWith('/drawing/use')) { sent.push(body); return draw(body); }
    if (String(url).endsWith('/look/undo')) return undo(body);
    sent.push(body);
    return patch(body);
  });
  useAssistantLook.setState({ owner: null, byServer: {} });
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry()?.view?.rev).toBe('r'));
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); });

it('toques seguidos gravam na ordem, cada um sobre o anterior', async () => {
  for (const accent of ['#ff7a59', '#2ec4b6', '#f0b429']) changeAssistantLook(casa, 'accent', () => ({ accent }));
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
  changeAssistantLook(casa, 'place:reply', (look) => ({ pieces: moveLookPiece(look.pieces, 'reply', 0, API) }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent[1].rev).toBe('outro');
  expect(entry().view?.look.pieces.map((p) => p.id)).toEqual(['reply', 'to_open', 'needs_you']);
  expect(entry().view?.look.accent).toBe('#e86aa6');
});

const switchedOff = () => {
  file = { ...file, rev: 'outro', look: { ...file.look, pieces: file.look.pieces.map((p) => (p.id === 'to_open' ? { ...p, on: false } : p)) } };
};
const moveReplyUp = () => changeAssistantLook(casa, 'place:reply', (look) => ({ pieces: moveLookPiece(look.pieces, 'reply', 0, API) }));
const shownPieces = () => entry().view?.look.pieces.map((p) => [p.id, p.on]);

it('a peça que outro aparelho desliga com a mudança daqui na fila continua desligada', async () => {
  let open!: () => void;
  const gate = new Promise<void>((resolve) => { open = resolve; });
  // Como o servidor: só grava com o rev do que está no arquivo.
  patch = async (body) => { await gate; return body.rev === file.rev ? save(body) : changed(); };
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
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
  changeAssistantLook(casa, 'character', () => ({ character: 'owl' }));
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  expect(sent).toHaveLength(2);
  expect(entry().view?.look.character).toBe('orb');
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.look.character).toBe('owl'));
  expect(entry().failed).toBeNull();
});

it('a cor que outra da fila já trocou não volta no Tentar de novo', async () => {
  patch = (body) => (body.accent === '#2ec4b6' ? save(body) : down());
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  changeAssistantLook(casa, 'character', () => ({ character: 'owl' }));
  changeAssistantLook(casa, 'accent', () => ({ accent: '#2ec4b6' }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().failed?.text).toBeTruthy();
  sent = [];
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent.map(({ rev: _, ...change }) => change)).toEqual([{ character: 'owl' }]);
  expect(entry().view?.look).toMatchObject({ character: 'owl', accent: '#2ec4b6' });
});

it('a falha da escolha que outra já trocou não fica na tela', async () => {
  patch = (body) => (body.accent === '#2ec4b6' ? save(body) : down());
  for (const accent of ['#ff7a59', '#2ec4b6']) changeAssistantLook(casa, 'accent', () => ({ accent }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().view?.look.accent).toBe('#2ec4b6');
  expect(entry().failed).toBeNull();
});

it('o Voltar ao padrão repetido mantém o que se escolheu depois dele', async () => {
  file = { ...file, rev: 'pintada', look: { ...file.look, character: 'owl' } };
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('pintada'));
  patch = (body) => (body.character ? down() : save(body));
  resetAssistantLook(casa);
  changeAssistantLook(casa, 'accent', () => ({ accent: '#2ec4b6' }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.look.character).toBe('orb'));
  expect(entry().view?.look.accent).toBe('#2ec4b6');
});

it('a peça movida que falhou se refaz por baixo da que foi movida depois', async () => {
  patch = (body) => (sent.length === 1 ? down() : save(body));
  moveReplyUp();
  changeAssistantLook(casa, 'place:to_open', (look) => ({ pieces: moveLookPiece(look.pieces, 'to_open', 0, API) }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().view?.look.pieces.map((p) => p.id)).toEqual(['to_open', 'reply', 'needs_you']);
});

const elsewhere: [string, () => void, Partial<AssistantLookView['look']>][] = [
  ['a cor', () => changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' })), { accent: '#e86aa6' }],
  ['o personagem', () => changeAssistantLook(casa, 'character', () => ({ character: 'owl' })), { character: 'robot' }],
  ['a personalidade', () => changeAssistantLook(casa, 'personality', () => ({ personality: 'calm' })), { personality: 'cheerful' }],
  ['o lugar da peça', moveReplyUp, { pieces: [piece('needs_you'), piece('reply'), piece('to_open')] }],
  ['uma cor antes do Voltar ao padrão', () => resetAssistantLook(casa), { accent: '#e86aa6' }],
];
const chosenThere = (look: Partial<AssistantLookView['look']>) => { file = { ...file, rev: 'outro', look: { ...file.look, ...look } }; };

it.each(elsewhere)('outro aparelho escolheu %s depois da falha: a leitura tira o aviso e a mudança daqui', async (_, change, there) => {
  patch = down;
  change();
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  chosenThere(there);
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('outro'));
  expect(entry().failed).toBeNull();
  expect(entry().view?.look).toMatchObject(there);
});

it.each(elsewhere)('outro aparelho escolheu %s: o Tentar de novo não cobre', async (_, change, there) => {
  patch = down;
  change();
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  chosenThere(there);
  sent = [];
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('outro'));
  expect(entry()).toMatchObject({ jobs: [], failed: null, view: { look: there } });
  // A próxima mudança grava só o que ela pede.
  changeAssistantLook(casa, 'on:to_open', (look) => ({ pieces: toggleLookPiece(look.pieces, 'to_open', false) }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent.map((x) => Object.keys(x).sort())).toEqual([['pieces', 'rev']]);
});

it('a cor que outro aparelho gravou no meio do envio fica; a mudança seguinte da fila segue', async () => {
  patch = (body) => {
    if (sent.length > 1) return save(body);
    chosenThere({ accent: '#e86aa6' });
    return changed();
  };
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  changeAssistantLook(casa, 'character', () => ({ character: 'owl' }));
  await vi.waitFor(() => expect(entry().view?.look.character).toBe('owl'));
  expect(entry()).toMatchObject({ jobs: [], failed: null, view: { look: { accent: '#e86aa6' } } });
  expect(sent).toHaveLength(2);
});

it.each([
  ['outra cor', () => changeAssistantLook(casa, 'accent', () => ({ accent: '#2ec4b6' })), () => changeAssistantLook(casa, 'accent', () => ({ accent: '#f0b429' })), '#f0b429'],
  ['o personagem', () => changeAssistantLook(casa, 'character', () => ({ character: 'owl' })), () => changeAssistantLook(casa, 'accent', () => ({ accent: '#f0b429' })), '#f0b429'],
  ['o personagem, antes do Voltar ao padrão', () => changeAssistantLook(casa, 'character', () => ({ character: 'owl' })), () => resetAssistantLook(casa), '#7c87e8'],
])('a cor que gravou sem resposta não derruba a mudança seguinte, mesmo falhando no meio %s', async (_, between, last, accent) => {
  const failed = () => vi.waitFor(() => { expect(entry().jobs).toEqual([]); expect(entry().failed?.text).toBeTruthy(); });
  patch = (body) => { save(body); return down(); };
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  await failed();
  read = down;
  between();
  await failed();
  expect(sent).toHaveLength(1);
  read = () => json(file);
  patch = save;
  last();
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent).toHaveLength(2);
  expect(entry().view?.look.accent).toBe(accent);
});

it('outra peça movida em outro aparelho não derruba a mudança de lugar daqui', async () => {
  patch = down;
  moveReplyUp();
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  chosenThere({ pieces: [piece('to_open'), piece('reply'), piece('needs_you')] });
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('outro'));
  expect(entry().failed?.jobs).toHaveLength(1);
  patch = save;
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().view?.look.pieces.map((p) => p.id)).toEqual(['reply', 'to_open', 'needs_you']);
});

it('a repetição não leva junto a peça que outro aparelho moveu depois de gravada', async () => {
  patch = (body) => (sent.length === 1 ? down() : save(body));
  moveReplyUp();
  changeAssistantLook(casa, 'place:to_open', (look) => ({ pieces: moveLookPiece(look.pieces, 'to_open', 0, API) }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  chosenThere({ pieces: [piece('needs_you'), piece('reply'), piece('to_open')] });
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('outro'));
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().view?.look.pieces.map((p) => p.id)).toEqual(['reply', 'needs_you', 'to_open']);
});

it('o Desfazer que gravou sem resposta não derruba a cor escolhida depois dele', async () => {
  const painted = file = { ...file, look: { ...file.look, accent: '#2ec4b6' } };
  undo = () => { file = { ...painted, rev: 'r-volta' }; return down(); };
  patch = (body) => { save(body); file = { ...file, undo: `u${sent.length}` }; return json(file); };
  resetAssistantLook(casa);
  await vi.waitFor(() => expect(entry().undo).toBe('u1'));
  undoLookReset(casa, 'u1');
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(sent.at(-1)).toEqual({ rev: 'r-volta', accent: '#ff7a59' });
  expect(entry().view?.look.accent).toBe('#ff7a59');
});

it.each([
  ['gravou sem resposta oferece o Desfazer dele', 'u1', 'u1'],
  ['já estava no padrão não oferece o de uma mudança anterior', 'velho', null],
])('o Voltar ao padrão repetido que %s', async (_, left, offered) => {
  file = { ...file, undo: 'velho' };
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.undo).toBe('velho'));
  patch = () => { file = { ...file, undo: left }; return down(); };
  resetAssistantLook(casa);
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  // Como o servidor: repetir o que já está lá não muda o arquivo.
  patch = () => json(file);
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().jobs).toEqual([]));
  expect(entry().failed).toBeNull();
  expect(entry().undo).toBe(offered);
});

it('a releitura automática que falha não avisa nem apaga a falha de gravação; a pedida pela pessoa avisa', async () => {
  const reread = async (asked?: boolean) => {
    const reads = vi.fn(down);
    read = reads;
    readAssistantLook(casa, asked);
    await vi.waitFor(() => expect(reads).toHaveBeenCalled());
    await settle();
  };
  await reread();
  expect(entry().failed).toBeNull();
  patch = down;
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  read = () => json(file);
  await vi.waitFor(() => expect(entry().failed?.jobs).toHaveLength(1));
  const before = entry().failed;
  await reread();
  expect(entry().failed).toBe(before);
  useAssistantLook.setState({ byServer: { casa: { view: entry().view, jobs: [], failed: null } } });
  await reread(true);
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
});

it('sem aparência nenhuma na tela, a leitura que falha avisa', async () => {
  forgetAssistantLooks(['casa']);
  read = down;
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry()?.failed?.text).toBeTruthy());
});

it('o Voltar ao padrão só mexe na Agenda da máquina que a lê', async () => {
  file = { ...file, look: { ...file.look, pieces: [{ ...piece('agenda'), on: false }, piece('reply')] } };
  const agenda = () => entry().view?.look.pieces.find((p) => p.id === 'agenda')?.on;
  readAssistantLook(casa);
  await vi.waitFor(() => expect(agenda()).toBe(false));
  for (const [api, on] of [[API - 1, false], [API, true]] as const) {
    keepLookApi('casa', api);
    resetAssistantLook(casa);
    await vi.waitFor(() => expect(entry().jobs).toEqual([]));
    expect(agenda()).toBe(on);
  }
});

it('o app reaberto traz a última aparência, a versão da máquina e de quem ela é; a máquina removida some', async () => {
  keepLookApi('casa', API);
  vi.resetModules();
  const reopened = await import('./look');
  expect(reopened.useAssistantLook.getState()).toMatchObject({ owner: 'casa', byServer: { casa: { view: { rev: 'r' }, jobs: [], api: API } } });
  forgetAssistantLooks(['casa']);
  expect(useAssistantLook.getState()).toEqual({ owner: null, byServer: {} });
  expect(onDisk()).toEqual({ owner: null, views: {}, apis: {} });
});

it('a resposta que chega depois de a máquina sair não a traz de volta, na memória nem no disco', async () => {
  let answer!: (r: Response) => void;
  const gate = new Promise<Response>((resolve) => { answer = resolve; });
  patch = () => gate;
  changeAssistantLook(casa, 'accent', () => ({ accent: '#ff7a59' }));
  await vi.waitFor(() => expect(sent).toHaveLength(1));
  forgetAssistantLooks(['casa']);
  const late = json({ ...file, rev: 'tarde' });
  const parsed = vi.spyOn(late, 'json');
  answer(late);
  await vi.waitFor(() => expect(parsed).toHaveBeenCalled());
  await parsed.mock.results[0].value;
  await settle();
  expect(entry()).toBeUndefined();
  expect(onDisk().views.casa).toBeUndefined();
  // A máquina que volta com o mesmo id lê a dela.
  file = { ...file, rev: 'nova' };
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry()?.view?.rev).toBe('nova'));
  expect(onDisk().views.casa.rev).toBe('nova');
});

it('o que estava no disco de uma máquina que não existe mais é descartado', () => {
  keepAssistantLooks(['casa']);
  expect(onDisk().owner).toBe('casa');
  keepAssistantLooks(['outra']);
  expect(onDisk()).toEqual({ owner: null, views: {}, apis: {} });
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
  changeAssistantLook(casa, 'accent', () => ({ accent: '#e86aa6' }));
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

const drawn = ({ rev }: Record<string, unknown>) => {
  if (rev !== file.rev) return changed();
  file = { ...file, rev: `${file.rev}+`, undo: 'u1', own_characters: ['character-a.png'], look: { ...file.look, character: 'own:character-a.png' } };
  return json(file);
};

it('o desenho pronto entra em uso sobre a aparência de agora, com o Desfazer do personagem', async () => {
  draw = drawn;
  // Outro aparelho mudou a cor: a recusa relê e repete.
  file = { ...file, rev: 'outro', look: { ...file.look, accent: '#e86aa6' } };
  await wearDrawing(casa, 'd1');
  expect(sent).toEqual([{ id: 'd1', rev: 'r' }, { id: 'd1', rev: 'outro' }]);
  expect(entry()).toMatchObject({ undo: 'u1', undoOf: 'character', failed: null, view: { look: { character: 'own:character-a.png', accent: '#e86aa6' } } });
});

const offline = () => { throw new TypeError('sem rede'); };

it('o uso que entrou sem resposta se repete igual uma vez e traz o Desfazer', async () => {
  draw = (body) => { if (sent.length > 1) return json(file); drawn(body); return offline(); };
  await wearDrawing(casa, 'd1');
  expect(sent).toEqual(Array(2).fill({ id: 'd1', rev: 'r' }));
  expect(entry()).toMatchObject({ undo: 'u1', undoOf: 'character', failed: null, view: { look: { character: 'own:character-a.png' } } });
});

it('o uso sem resposta nas duas vezes volta o erro a quem pediu', async () => {
  draw = offline;
  await expect(wearDrawing(casa, 'd1')).rejects.toThrow();
  expect(sent).toEqual(Array(2).fill({ id: 'd1', rev: 'r' }));
  expect(entry()).toMatchObject({ jobs: [], view: { look: { character: 'orb' } } });
});

it('o desenho que não existe mais volta o motivo a quem pediu, e não fica mudança por gravar', async () => {
  draw = () => json({ detail: { code: 'look_drawing_gone', msg: 'x' } }, 404);
  await expect(wearDrawing(casa, 'd1')).rejects.toMatchObject({ code: 'look_drawing_gone' });
  await settle();
  expect(entry()).toMatchObject({ jobs: [], failed: null });
});

it('apagar o personagem em uso volta ao orbe; a falha avisa e o Tentar de novo só relê', async () => {
  file = { ...file, rev: 'meu', own_characters: ['character-a.png'], look: { ...file.look, character: 'own:character-a.png' } };
  readAssistantLook(casa);
  await vi.waitFor(() => expect(entry().view?.rev).toBe('meu'));
  const drops: string[] = [];
  drop = (path) => { drops.push(path); return down(); };
  deleteOwnCharacter(casa, 'character-a.png');
  await vi.waitFor(() => expect(entry().failed?.text).toBeTruthy());
  expect(entry().view?.look.character).toBe('own:character-a.png');
  retryAssistantLook(casa);
  await vi.waitFor(() => expect(entry().failed).toBeNull());
  drop = (path) => { drops.push(path); file = { ...file, rev: 'sem', own_characters: [], look: { ...file.look, character: 'orb' } }; return json(file); };
  deleteOwnCharacter(casa, 'character-a.png');
  await vi.waitFor(() => expect(entry().view?.rev).toBe('sem'));
  expect(drops).toEqual(Array(2).fill('/api/assistant/look/images/character-a.png'));
  expect(entry().view?.look.character).toBe('orb');
});
