/**
 * @vitest-environment happy-dom
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Clock = { stoppedAt: number; fileAt: number; durationMs?: number };
const { core, recorder, stored, disk, copy, prefsFail, style } = vi.hoisted(() => ({
  style: { current: { pronto: false } as { pronto: boolean; valor?: string } },
  core: { transcribe: vi.fn(), relimpar: vi.fn(), diag: vi.fn(), offline: new WeakSet<object>() },
  recorder: {
    onFim: null as null | ((file: File, motivo: string, uri: string, clock: Clock, pieces: PiecesHandle | null) => void),
    pieces: undefined as boolean | undefined,
    onLeftover: null as null | ((audio: { uri: string; name: string; mime: string }) => void),
    onStart: null as null | ((audio: { uri: string; name: string; mime: string }) => void),
  },
  stored: new Map<string, string>(),
  disk: new Map<string, string>(),
  copy: { fails: false, registered: '', held: null as Promise<void> | null },
  prefsFail: { on: false },
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  transcribeDictationForServer: core.transcribe,
  relimparDitado: core.relimpar,
  registrarDiag: core.diag,
  isNoResponse: (e: object) => core.offline.has(e),
}));
vi.mock('../ditado/useDitado', () => ({
  useDitado: (opts: { onFim: NonNullable<typeof recorder.onFim>; onLeftover: NonNullable<typeof recorder.onLeftover>;
    onStart: NonNullable<typeof recorder.onStart>; pieces?: boolean }) => {
    recorder.onFim = opts.onFim;
    recorder.pieces = opts.pieces;
    recorder.onLeftover = opts.onLeftover;
    recorder.onStart = opts.onStart;
    return { gravando: false, rms: { value: 0 }, iniciar: vi.fn(), parar: vi.fn() };
  },
}));
vi.mock('../ditado/ditadoEstiloStore', () => ({ dictationStyleStore: () => ({ getState: () => style.current }) }));
vi.mock('../../stores/prefs', () => ({ prefs: {
  getBoolean: () => undefined, getString: (key: string) => stored.get(key), remove: (key: string) => { stored.delete(key); },
  set: (key: string, value: string) => {
    if (prefsFail.on) throw new Error('disco cheio');
    stored.set(key, value);
  },
  getAllKeys: () => [...stored.keys()],
} }));
// O disco do aparelho: endereço → conteúdo, um byte por letra.
vi.mock('expo-file-system', () => {
  const join = (parts: (string | { uri: string })[]) => parts.map((p) => (typeof p === 'string' ? p : p.uri)).join('/');
  class Directory {
    readonly uri: string;
    constructor(...parts: (string | { uri: string })[]) { this.uri = join(parts); }
    create() {}
    get exists() { return true; }
    list() { return [...disk.keys()].filter((uri) => uri.startsWith(`${this.uri}/`)).map((uri) => ({ uri })); }
  }
  class File {
    readonly uri: string;
    constructor(...parts: (string | { uri: string })[]) { this.uri = join(parts); }
    get exists() { return disk.has(this.uri); }
    async copy(to: File) {
      copy.registered = stored.get('dictation.pending.v1') ?? '';
      await copy.held;
      if (copy.fails) throw new Error('sem espaço');
      disk.set(to.uri, disk.get(this.uri)!);
    }
    delete() { disk.delete(this.uri); }
    open() {
      const uri = this.uri;
      return {
        offset: 0,
        get size() { return disk.get(uri)!.length; },
        readBytes(length: number) { return Uint8Array.from(disk.get(uri)!.slice(this.offset, this.offset + length), (c) => c.charCodeAt(0)); },
        writeBytes(bytes: Uint8Array) {
          const now = disk.get(uri)!;
          disk.set(uri, now.slice(0, this.offset) + String.fromCharCode(...bytes) + now.slice(this.offset + bytes.length));
        },
        close() {},
      };
    }
  }
  return { Directory, File, FileMode: { ReadWrite: 'rw' }, Paths: { document: 'file:///doc' } };
});

import * as m from '@hangar/core/src/paraglide/messages';
import { DISCARD_UNDO_MS, _reloadPendingForTests, usePendingDictations, type DictationScreen } from '../../stores/pendingDictations';
import { recoverPending } from '../ditado/dictationAudio';
import { pieceWav, type PiecesHandle } from '../ditado/livePieces';
import { useHomeDictation } from './useHomeDictation';

const server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' };
const other = { id: 's2', label: 'B', baseUrl: 'https://b.test', token: 't' };
type Hook = ReturnType<typeof useHomeDictation>;
type Mounted = { hook: () => Hook; heard: [string, string][]; render: (at: typeof server) => Promise<void>; unmount: () => Promise<void> };

const open: Mounted[] = [];
async function mount(opts: { at?: typeof server; screen?: DictationScreen; deliverAfterUnmount?: boolean; keepAudio?: boolean; onText?: () => boolean | void } = {}): Promise<Mounted> {
  const root = createRoot(document.createElement('div'));
  const heard: [string, string][] = [];
  let hook!: Hook;
  function Probe({ at }: { at: typeof server }) {
    hook = useHomeDictation(at, (text, serverId) => {
      if (opts.onText?.() === false) return false;
      heard.push([text, serverId]);
    }, { screen: opts.screen ?? 'create', deliverAfterUnmount: opts.deliverAfterUnmount, keepAudio: opts.keepAudio });
    return null;
  }
  const render = (at: typeof server) => act(async () => { root.render(React.createElement(Probe, { at })); });
  await render(opts.at ?? server);
  const screen: Mounted = { hook: () => hook, heard, render, unmount: async () => {
    open.splice(open.indexOf(screen), 1);
    await act(async () => { root.unmount(); });
  } };
  open.push(screen);
  return screen;
}
/** O gravador acabou de parar e deixou o arquivo no cache. */
const record = (content: string, motivo = 'botao', clock: Clock = { stoppedAt: 0, fileAt: 0 }, pieces: PiecesHandle | null = null) => act(async () => {
  disk.set(`cache/${content}`, content);
  recorder.onFim!(new File([content], 'ditado.m4a', { type: 'audio/m4a' }), motivo, `cache/${content}`, clock, pieces);
});
/** O que está guardado na pasta do app. */
const kept = () => [...disk].filter(([uri]) => uri.startsWith('file:///doc/')).map(([, content]) => content);
const refuse = () => { core.transcribe.mockRejectedValue(new Error('400: formato recusado')); };
/** O app foi encerrado e aberto de novo. */
const reopen = async () => { _reloadPendingForTests(); await recoverPending(); };
const heldInDisk = () => JSON.parse(stored.get('dictation.pending.v1') ?? '[]');

beforeEach(() => {
  core.transcribe.mockReset(); core.relimpar.mockReset(); core.diag.mockReset();
  style.current = { pronto: false };
  stored.clear(); disk.clear(); copy.fails = false; copy.held = null; prefsFail.on = false;
  _reloadPendingForTests();
  vi.stubGlobal('fetch', async (uri: string) => ({ blob: async () => new Blob([disk.get(uri)!]) }));
});
afterEach(async () => {
  for (const screen of [...open]) await screen.unmount();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('useHomeDictation: dictation.client_timing', () => {
  beforeEach(async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(10_000);
    await mount({ onText: () => { vi.setSystemTime(11_040); } });
  });

  it('o ditado da tela inicial mede como o da conversa: arquivo, transcrição, fechamento e motivo', async () => {
    core.transcribe.mockImplementationOnce(async () => { vi.setSystemTime(11_000); return { text: 'olá', aviso: null }; });
    await record('a', 'teto', { stoppedAt: 9_800, fileAt: 9_900 });
    expect(core.diag).toHaveBeenCalledExactlyOnceWith({ evento: 'dictation.client_timing', nivel: 'ok', ms: 1240, motivo: 'teto',
      detalhe: 'stop_to_file_ms=100 prepare_ms=100 check_ms=0 upload_ms=0 save_ms=0 transcribe_ms=1000 finish_ms=40 total_ms=1240' },
    'https://a.test');
  });

  it('a falha leva o código, a etapa e que houve repetição', async () => {
    core.transcribe.mockImplementation(async () => { vi.setSystemTime(10_300); throw new Error('503: fora'); });
    await record('a', 'botao', { stoppedAt: 10_000, fileAt: 10_000 });
    expect(core.diag).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ nivel: 'erro', codigo: '503', etapa: 'transcribe', ms: 300,
      detalhe: expect.stringContaining('repeated=1') }), 'https://a.test');
  });
});

describe('useHomeDictation: o áudio falado não se perde', () => {
  it('guarda no disco e registra antes da rede, e o texto entregue apaga', async () => {
    const atRequest: unknown[] = [];
    core.transcribe.mockImplementationOnce(async () => {
      atRequest.push(kept(), JSON.parse(stored.get('dictation.pending.v1')!));
      return { text: ' olá ' };
    });
    const screen = await mount();
    await record('fala', 'botao', { stoppedAt: 0, fileAt: 0, durationMs: 2000 });
    expect(atRequest).toEqual([['fala'], [expect.objectContaining({ screen: 'create', serverId: 's1', durationMs: 2000 })]]);
    expect(screen.heard).toEqual([['olá', 's1']]);
    expect(kept()).toEqual([]);
    expect(screen.hook()).toMatchObject({ pending: [], voices: [], busyText: null, error: '' });
  });

  it('com `keepAudio`, o texto entregue deixa o áudio guardado, fora da linha dos que esperam e da mensagem, também com o app reaberto', async () => {
    core.transcribe.mockResolvedValue({ text: 'olá' });
    const screen = await mount({ keepAudio: true });
    await record('fala', 'botao', { stoppedAt: 0, fileAt: 0, durationMs: 2000 });
    expect(screen.heard).toEqual([['olá', 's1']]);
    expect(kept()).toEqual(['fala']);
    expect(screen.hook()).toMatchObject({ pending: [], voices: [], attachments: [], busyText: null });
    await screen.unmount();
    await reopen();
    expect(heldInDisk()).toEqual([expect.objectContaining({ delivered: true, serverId: 's1', durationMs: 2000 })]);
    expect((await mount({ keepAudio: true })).hook()).toMatchObject({ pending: [], voices: [], attachments: [] });
    expect(kept()).toEqual(['fala']);
  });

  it('falhou: repete uma vez sozinho, com o áudio à vista, e a segunda que dá certo entrega o texto', async () => {
    let answer!: (value: { text: string }) => void;
    core.transcribe.mockRejectedValueOnce(new Error('502: caiu')).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const screen = await mount();
    await record('fala');
    expect(core.transcribe).toHaveBeenCalledTimes(2);
    expect(screen.hook()).toMatchObject({ busyText: m.dictation_retrying(), voices: [{ name: 'ditado.m4a' }], attachments: [] });
    await act(async () => answer({ text: 'olá' }));
    expect(screen.heard).toEqual([['olá', 's1']]);
    expect(screen.hook()).toMatchObject({ error: '', busyText: null, voices: [] });
  });

  it('apagar no meio da repetição libera o microfone na hora: o texto que chega não entra, e o Desfazer devolve o áudio', async () => {
    let answer!: (value: { text: string }) => void;
    core.transcribe.mockRejectedValueOnce(new Error('502: caiu')).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const screen = await mount();
    await record('fala');
    await act(async () => screen.hook().discardPending(screen.hook().voices[0].id));
    expect(screen.hook()).toMatchObject({ transcribing: false, busyText: null });
    // Outra fala já pode ser transcrita antes de a resposta velha chegar.
    core.transcribe.mockResolvedValueOnce({ text: 'nova' });
    await record('outra');
    await act(async () => answer({ text: 'tarde' }));
    expect(screen.heard).toEqual([['nova', 's1']]);
    await act(async () => screen.hook().undo!());
    expect(screen.hook().voices).toHaveLength(1);
    expect(kept()).toEqual(['fala']);
  });

  it('sem fala não repete nem vira anexo: fica guardada, com o aviso, e dá para apagar', async () => {
    core.transcribe.mockRejectedValue(Object.assign(new Error('502: sem fala'), { code: 'transcription_empty' }));
    const screen = await mount();
    await record('silêncio');
    expect(core.transcribe).toHaveBeenCalledTimes(1);
    expect(screen.hook()).toMatchObject({ silent: true, attachments: [], voices: [{ silent: true }] });
    expect(kept()).toEqual(['silêncio']);
    await screen.unmount();
    await reopen();
    const again = await mount();
    expect(again.hook()).toMatchObject({ silent: true, attachments: [] });
    // A repetição que cai antes de transcrever não prova que há fala.
    core.transcribe.mockRejectedValueOnce(new Error('502: caiu'));
    await act(async () => again.hook().retry());
    expect(again.hook()).toMatchObject({ silent: true, attachments: [] });
    await act(async () => again.hook().discardPending(again.hook().voices[0].id));
    expect(again.hook().voices).toEqual([]);
  });

  it('sem resposta da rede não repete: o áudio já fica como anexo', async () => {
    const failure = new Error('rede');
    core.offline.add(failure);
    core.transcribe.mockRejectedValue(failure);
    const screen = await mount();
    await record('fala', 'botao', { stoppedAt: 0, fileAt: 0, durationMs: 134_000 });
    expect(core.transcribe).toHaveBeenCalledTimes(1);
    const [item] = screen.hook().pending;
    expect(screen.hook().attachments).toEqual([{ uri: item.uri, name: 'ditado.m4a', mime: 'audio/m4a', kind: 'file', voiceId: item.id, durationMs: 134_000 }]);
  });

  it('a falha mantém o áudio, e ele volta com o app reaberto; outra máquina o transcreve', async () => {
    refuse();
    const first = await mount();
    await record('fala');
    expect(core.transcribe).toHaveBeenCalledTimes(2);
    // A tela não mostra o motivo: só o código dele vai ao diário.
    expect(first.hook().error).toBe('');
    expect(first.hook().pending).toHaveLength(1);
    await first.unmount();
    await reopen();

    const again = await mount({ at: other });
    expect(again.hook().voices).toHaveLength(1);
    let sent = '';
    core.transcribe.mockReset().mockImplementationOnce(async (_server: unknown, file: File) => { sent = await file.text(); return { text: 'agora foi' }; });
    await act(async () => again.hook().retry());
    expect(core.transcribe.mock.calls[0][0]).toBe(other);
    expect(sent).toBe('fala');
    expect(again.heard).toEqual([['agora foi', 's2']]);
    expect(kept()).toEqual([]);
  });

  it('o "de novo" manual não repete sozinho', async () => {
    refuse();
    const screen = await mount();
    await record('fala');
    core.transcribe.mockClear();
    await act(async () => screen.hook().retry());
    expect(core.transcribe).toHaveBeenCalledTimes(1);
    expect(kept()).toEqual(['fala']);
    const report = core.diag.mock.calls.map(([entry]) => entry).find((entry) => entry.codigo === 'retry_400');
    expect(report).toMatchObject({ evento: 'dictation.recording_failed', nivel: 'erro' });
    expect(report.detalhe).toBeUndefined();
  });

  it('gravar de novo não apaga o anterior; o "de novo" vai do mais antigo ao mais novo e a falha de um não perde o outro', async () => {
    refuse();
    const screen = await mount();
    await record('um');
    await record('dois');
    expect(kept()).toEqual(['um', 'dois']);
    core.transcribe.mockReset().mockRejectedValueOnce(new Error('400: não')).mockResolvedValueOnce({ text: 'segundo' });
    await act(async () => screen.hook().retry());
    expect(screen.heard).toEqual([['segundo', 's1']]);
    expect(kept()).toEqual(['um']);
    expect(screen.hook().voices).toHaveLength(1);
  });

  it('o texto que chega com a tela fechada não apaga o áudio, e a tela aberta depois o mostra', async () => {
    let answer!: (value: { text: string }) => void;
    core.transcribe.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const closed = await mount();
    await record('fala');
    await closed.unmount();
    const next = await mount();
    expect(next.hook().pending).toEqual([]);
    await act(async () => answer({ text: 'tarde' }));
    expect(closed.heard).toEqual([]);
    expect(kept()).toEqual(['fala']);
    expect(next.hook().pending).toHaveLength(1);
  });

  it('com `deliverAfterUnmount` o texto entra mesmo assim; recusado por quem recebe, o áudio fica', async () => {
    let answer!: (value: { text: string }) => void;
    const later = () => new Promise((resolve) => { answer = resolve; });
    core.transcribe.mockImplementationOnce(later);
    const closed = await mount({ screen: 'assistant', deliverAfterUnmount: true });
    await record('fala');
    await closed.unmount();
    await act(async () => answer({ text: 'tarde' }));
    expect(closed.heard).toEqual([['tarde', 's1']]);
    expect(kept()).toEqual([]);

    core.transcribe.mockResolvedValueOnce({ text: 'sem dono' });
    const refused = await mount({ screen: 'assistant', onText: () => false });
    await record('outra');
    expect(kept()).toEqual(['outra']);
    expect(refused.hook().voices).toHaveLength(1);
  });

  it('duas telas abertas não transcrevem o mesmo áudio ao mesmo tempo, e o de uma origem não aparece em outra', async () => {
    refuse();
    const under = await mount();
    const over = await mount();
    const assistant = await mount({ screen: 'assistant' });
    // O gravador do teste é o da última montada.
    await over.render(server);
    await record('fala');
    expect(assistant.hook().pending).toEqual([]);
    let answer!: (value: { text: string }) => void;
    core.transcribe.mockReset().mockImplementation(() => new Promise((resolve) => { answer = resolve; }));
    await act(async () => { over.hook().retry(); under.hook().retry(); });
    expect(core.transcribe).toHaveBeenCalledTimes(1);
    expect(under.hook().pending).toEqual([]);
    await act(async () => answer({ text: 'uma vez' }));
    expect([...under.heard, ...over.heard]).toEqual([['uma vez', 's1']]);
  });

  it('cancelar a gravação não guarda nem transcreve', async () => {
    const screen = await mount();
    await act(async () => recorder.onStart!({ uri: 'cache/fala', name: 'ditado.wav', mime: 'audio/wav' }));
    await act(async () => screen.hook().cancel());
    await record('fala');
    expect(core.transcribe).not.toHaveBeenCalled();
    expect(kept()).toEqual([]);
    expect(heldInDisk()).toEqual([]);
  });

  it('dispensar tira o aviso da organização, e o texto fica', async () => {
    core.transcribe.mockResolvedValueOnce({ text: 'cru', aviso: 'organização falhou' });
    const screen = await mount();
    await record('fala');
    expect(screen.hook().error).toBe('organização falhou');
    await act(async () => screen.hook().dismissError());
    expect(screen.hook().error).toBe('');
    expect(screen.heard).toEqual([['cru', 's1']]);
  });

  it('descartar esconde na hora, o Desfazer devolve, e o arquivo só sai quando o Desfazer deixa de valer', async () => {
    refuse();
    const screen = await mount();
    await record('fala');
    vi.useFakeTimers();
    const [{ id }] = screen.hook().pending;
    await act(async () => screen.hook().discardPending(id));
    expect(screen.hook()).toMatchObject({ pending: [], attachments: [], voices: [], error: '' });
    await act(async () => { vi.advanceTimersByTime(DISCARD_UNDO_MS - 1); });
    expect(kept()).toEqual(['fala']);
    await act(async () => screen.hook().undo!());
    await act(async () => { vi.advanceTimersByTime(DISCARD_UNDO_MS); });
    expect(screen.hook().pending).toHaveLength(1);
    expect(screen.hook().undo).toBeNull();
    expect(kept()).toEqual(['fala']);

    await act(async () => screen.hook().discardPending(id));
    // A tela pode fechar antes do prazo.
    await screen.unmount();
    vi.advanceTimersByTime(DISCARD_UNDO_MS);
    expect(kept()).toEqual([]);
    expect(usePendingDictations.getState().items).toEqual([]);
  });

  it('sem espaço para copiar, transcreve assim mesmo e a falha vai ao diário', async () => {
    copy.fails = true;
    core.transcribe.mockResolvedValueOnce({ text: 'olá' });
    const screen = await mount();
    await record('fala');
    expect(screen.heard).toEqual([['olá', 's1']]);
    expect(core.diag).toHaveBeenCalledWith(expect.objectContaining({ evento: 'dictation.recording_failed', codigo: 'local_copy_failed', detalhe: 'sem espaço' }));
  });

  it('o arquivo que uma gravação com erro deixou fica guardado, sem transcrever sozinho', async () => {
    const screen = await mount();
    disk.set('cache/pela metade', 'pela metade');
    const copied = Promise.withResolvers<void>();
    copy.held = copied.promise;
    await act(async () => recorder.onLeftover!({ uri: 'cache/pela metade', name: 'ditado.m4a', mime: 'audio/m4a' }));
    // Antes da cópia ele ainda aponta para o arquivo que o sistema pode limpar.
    expect(screen.hook().voices).toEqual([]);
    await act(async () => copied.resolve());
    expect(core.transcribe).not.toHaveBeenCalled();
    expect(kept()).toEqual(['pela metade']);
    expect(screen.hook().voices).toHaveLength(1);
  });

  it('o app que morre no meio da fala a devolve ao abrir, inteira e com a duração', async () => {
    const complete = String.fromCharCode(...pieceWav(new Uint8Array(3200).fill(7)));
    const screen = await mount();
    // O gravador só escreve os tamanhos ao fechar o arquivo.
    disk.set('cache/a.wav', `${complete.slice(0, 40)}\0\0\0\0${complete.slice(44)}`);
    await act(async () => recorder.onStart!({ uri: 'cache/a.wav', name: 'ditado.wav', mime: 'audio/wav' }));
    expect(screen.hook().voices).toEqual([]);
    await screen.unmount();
    await reopen();
    const again = await mount();
    expect(again.hook().voices).toMatchObject([{ name: 'ditado.wav', durationMs: 100 }]);
    expect(kept()).toEqual([complete]);
  });

  it('entre a parada e a cópia a fala já está registrada: ao reabrir, sai do arquivo do gravador para a pasta do app', async () => {
    copy.fails = true;
    refuse();
    const screen = await mount();
    await record('fala');
    expect(copy.registered).toContain('cache/fala');
    expect(screen.hook().voices).toHaveLength(1);
    await screen.unmount();
    copy.fails = false;
    await reopen();
    expect(kept()).toEqual(['fala']);
    expect((await mount()).hook().voices).toHaveLength(1);
  });

  it('registro ilegível não é apagado, e o áudio que ficou sem dono volta à tela', async () => {
    const [loose, owned] = ['1-1', '2-1'].map((name) => `file:///doc/draft-attachments/${name}.wav`);
    disk.set(loose, 'solto');
    disk.set(owned, 'de uma conversa');
    stored.set('draft.v1:s1::sess', JSON.stringify({ attachments: [{ uri: owned }] }));
    stored.set('dictation.pending.v1', '{torto');
    await reopen();
    const screen = await mount();
    expect(screen.hook().voices.map((x) => x.uri)).toEqual([loose]);
    await record('nova');
    expect(stored.get('dictation.unreadable.v1')).toBe('{torto');
  });

  it('sem conseguir gravar o registro, a tela avisa', async () => {
    refuse();
    const screen = await mount();
    prefsFail.on = true;
    await record('fala');
    expect(screen.hook().error).toBe(m.draft_write_error());
    expect(screen.hook().voices).toHaveLength(1);
  });
});

describe('useHomeDictation: pedaços do iPhone sem sessão', () => {
  const pieces = (result: PiecesHandle['result']): PiecesHandle => { result.catch(() => {}); return { result, abort: vi.fn<() => void>() }; };
  const timing = () => core.diag.mock.calls.map(([entry]) => entry).find((entry) => entry.evento === 'dictation.client_timing');

  it('os pedaços já transcritos vão só à organização, e o texto entra organizado', async () => {
    style.current = { pronto: true, valor: 'prosa' };
    core.relimpar.mockResolvedValueOnce({ text: ' Olá. ', aviso: null });
    const screen = await mount();
    expect(recorder.pieces).toBe(true);
    await record('fala', 'botao', undefined, pieces(Promise.resolve({ raw: 'olá', aviso: '', count: 2 })));
    expect(core.transcribe).not.toHaveBeenCalled();
    expect(core.relimpar.mock.calls[0].slice(0, 3)).toEqual(['olá', 'prosa', server]);
    expect(screen.heard).toEqual([['Olá.', 's1']]);
    expect(kept()).toEqual([]);
    expect(timing().detalhe).toContain('path=pieces pieces=2');
  });

  it('organização que falha entrega o cru com o aviso, sem transcrever de novo', async () => {
    style.current = { pronto: true, valor: 'prosa' };
    core.relimpar.mockRejectedValueOnce(new Error('caiu'));
    const screen = await mount();
    await record('fala', 'botao', undefined, pieces(Promise.resolve({ raw: 'olá', aviso: '', count: 1 })));
    expect(core.transcribe).not.toHaveBeenCalled();
    expect(screen.heard).toEqual([['olá', 's1']]);
    expect(screen.hook().error).toContain(m.native_dictation_organization_failed());
  });

  it('pedaço que falha volta ao arquivo inteiro, que ainda repete uma vez', async () => {
    style.current = { pronto: true, valor: 'prosa' };
    core.transcribe.mockRejectedValueOnce(new Error('502: caiu')).mockResolvedValueOnce({ text: 'inteiro' });
    const screen = await mount();
    await record('fala', 'botao', undefined, pieces(Promise.reject(new Error('503: fora'))));
    expect(core.transcribe).toHaveBeenCalledTimes(2);
    expect(screen.heard).toEqual([['inteiro', 's1']]);
    expect(timing().detalhe).toContain('path=pieces_fallback repeated=1');
  });
});
