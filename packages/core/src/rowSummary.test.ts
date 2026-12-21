import { describe, expect, it } from 'vitest';
import * as m from './paraglide/messages';
import { freshRowSummary, keepRowSummary, pruneRowSummaries, readRowSummary, rowSummaryKey, type KeptRowSummary, type RowSummary } from './rowSummary';
import type { SessionInfo } from './types';

function session(patch: Partial<SessionInfo> = {}): Pick<SessionInfo, 'state' | 'question' | 'label' | 'last_reply' | 'current_tool'> {
  return {
    state: 'idle',
    question: null,
    label: null,
    last_reply: null,
    current_tool: null,
    ...patch,
  };
}

describe('freshRowSummary', () => {
  it('prioriza pergunta, depois atividade em working (tool ou label), depois resposta em idle', () => {
    expect(freshRowSummary(session({ state: 'working', question: 'Posso continuar?', label: 'Rodando', last_reply: 'Antiga' }), { current_tool: true }))
      .toEqual({ text: 'Posso continuar?', kind: 'question' });

    expect(freshRowSummary(session({
      state: 'working',
      label: 'Loading...',
      current_tool: { family: 'run', name: 'Bash', target: 'vitest' },
      last_reply: 'Antiga',
    }), { current_tool: true })).toEqual({ text: 'Running vitest', kind: 'working' });

    expect(freshRowSummary(session({
      state: 'working',
      label: 'Loading...',
      current_tool: { family: 'run', name: 'Bash', target: 'vitest' },
    }), { current_tool: false })).toEqual({ text: 'Loading...', kind: 'working' });

    expect(freshRowSummary(session({ state: 'idle', last_reply: 'Pronto.' }), { current_tool: true }))
      .toEqual({ text: 'Pronto.', kind: 'reply' });
  });

  it('com a Nova coordenação, limpa o marcador interno e mostra as filhas que a coordenadora espera', () => {
    const internal = session({ state: 'idle', last_reply: '[coord-interno] Conferindo a rota antes de responder.' });
    expect(freshRowSummary(internal, { current_tool: false, coordination: true }))
      .toEqual({ text: 'Conferindo a rota antes de responder.', kind: 'reply' });
    expect(freshRowSummary(internal, { current_tool: false })?.text).toBe('[coord-interno] Conferindo a rota antes de responder.');

    expect(freshRowSummary(internal, { current_tool: false, coordination: true, waitingChildren: 2 }))
      .toEqual({ text: m.coord_row_waiting_many({ n: 2 }), kind: 'working' });
    expect(freshRowSummary(internal, { current_tool: false, coordination: true, waitingChildren: 1 })?.text).toBe(m.coord_row_waiting_one());
    expect(freshRowSummary(internal, { current_tool: false, waitingChildren: 2 })?.kind).toBe('reply');
  });

  it('ignora textos vazios ou só espaços e não usa last_reply fora de idle', () => {
    expect(freshRowSummary(session({ state: 'working', label: '   ', last_reply: 'Antiga' }), { current_tool: false })).toBeNull();
    expect(freshRowSummary(session({ state: 'awaiting_input', question: '   ', last_reply: 'Antiga' }), { current_tool: false })).toBeNull();
    expect(freshRowSummary(session({ state: 'idle', last_reply: '   ' }), { current_tool: false })).toBeNull();
    expect(freshRowSummary(session({ state: 'dead', last_reply: 'Antiga' }), { current_tool: false })).toBeNull();
  });
});

describe('keepRowSummary', () => {
  it('mantém a segunda linha da mesma conversa quando a atualização vem vazia', () => {
    const cache = new Map<string, KeptRowSummary>();
    const key = rowSummaryKey({ serverId: 'casa', name: 'PM-20206' });
    const loading: RowSummary = { text: 'Loading...', kind: 'working' };
    const running: RowSummary = { text: 'Running command...', kind: 'working' };
    const reply: RowSummary = { text: 'Pronto.', kind: 'reply' };

    expect(keepRowSummary(cache, key, 'a.jsonl', null)).toBeNull();
    expect(keepRowSummary(cache, key, 'a.jsonl', loading)).toEqual(loading);
    // O rótulo some entre uma etapa e outra: o card mantém a linha anterior.
    expect(keepRowSummary(cache, key, 'a.jsonl', null)).toEqual(loading);
    // Novo rótulo substitui o anterior.
    expect(keepRowSummary(cache, key, 'a.jsonl', running)).toEqual(running);
    expect(keepRowSummary(cache, key, 'a.jsonl', null)).toEqual(running);
    // Resposta final substitui e se mantém quando novo turno começa sem rótulo.
    expect(keepRowSummary(cache, key, 'a.jsonl', reply)).toEqual(reply);
    expect(keepRowSummary(cache, key, 'a.jsonl', null)).toEqual(reply);
    // Outra sessão não herda a linha.
    expect(keepRowSummary(cache, rowSummaryKey({ serverId: 'casa', name: 'outra' }), 'a.jsonl', null)).toBeNull();
  });

  it('descarta a linha guardada quando o transcript muda (/clear)', () => {
    const cache = new Map<string, KeptRowSummary>();
    const key = rowSummaryKey({ serverId: 'casa', name: 'api' });
    const reply: RowSummary = { text: 'Resposta antiga', kind: 'reply' };

    expect(keepRowSummary(cache, key, 'a.jsonl', reply)).toEqual(reply);
    expect(keepRowSummary(cache, key, 'b.jsonl', null)).toBeNull();

    // /clear no Antigravity volta para Opening com jsonl null e tracked false.
    expect(keepRowSummary(cache, key, 'b.jsonl', reply, true)).toEqual(reply);
    expect(readRowSummary(cache, key, null, null, false)).toBeNull();
    expect(keepRowSummary(cache, key, null, null, false)).toBeNull();
    expect(cache.has(key)).toBe(false);
  });

  it('preserva a linha e o transcript conhecido quando o jsonl vem ausente por um instante', () => {
    const cache = new Map<string, KeptRowSummary>();
    const key = rowSummaryKey({ serverId: 'casa', name: 'agy' });
    const reply: RowSummary = { text: 'Pronto.', kind: 'reply' };
    const working: RowSummary = { text: 'Running command...', kind: 'working' };

    keepRowSummary(cache, key, 'a.jsonl', reply);
    expect(keepRowSummary(cache, key, null, null)).toEqual(reply);
    expect(keepRowSummary(cache, key, undefined, working)).toEqual(working);
    expect(keepRowSummary(cache, key, 'a.jsonl', null)).toEqual(working);
    expect(keepRowSummary(cache, key, 'b.jsonl', null)).toBeNull();

    // Se o resumo nasceu com jsonl ausente, vincula ao primeiro jsonl que chegar para descartar na troca.
    const lateKey = rowSummaryKey({ serverId: 'casa', name: 'agy-late' });
    expect(keepRowSummary(cache, lateKey, null, working)).toEqual(working);
    expect(keepRowSummary(cache, lateKey, 'a.jsonl', null)).toEqual(working);
    expect(keepRowSummary(cache, lateKey, 'b.jsonl', null)).toBeNull();
  });

  it('separa sessões próprias e de par externo com mesmo nome', () => {
    const cache = new Map<string, KeptRowSummary>();
    const own = rowSummaryKey({ serverId: 'casa', name: 'api' });
    const outside = rowSummaryKey({ serverId: 'casa', name: 'api', outside: { owner: 'ana' } });
    keepRowSummary(cache, own, 'a.jsonl', { text: 'Própria', kind: 'reply' });
    expect(keepRowSummary(cache, outside, 'a.jsonl', null)).toBeNull();
  });
});

describe('pruneRowSummaries', () => {
  it('remove sessões que saíram de servidores respondidos e preserva as de servidores fora do ar', () => {
    const cache = new Map<string, KeptRowSummary>();
    const alive = rowSummaryKey({ serverId: 's1', name: 'fica' });
    const closed = rowSummaryKey({ serverId: 's1', name: 'fechou' });
    const offline = rowSummaryKey({ serverId: 's2', name: 'remota' });

    keepRowSummary(cache, alive, 'a.jsonl', { text: 'A', kind: 'reply' });
    keepRowSummary(cache, closed, 'b.jsonl', { text: 'B', kind: 'reply' });
    keepRowSummary(cache, offline, 'c.jsonl', { text: 'C', kind: 'reply' });

    pruneRowSummaries(cache, [{ serverId: 's1', name: 'fica' }], new Set(['s1']), new Set(['s1', 's2']));

    expect(cache.has(alive)).toBe(true);
    expect(cache.has(closed)).toBe(false);
    expect(cache.has(offline)).toBe(true);

    // Servidor removido de knownServerIds tem suas chaves podadas mesmo sem responder.
    pruneRowSummaries(cache, [{ serverId: 's1', name: 'fica' }], new Set(['s1']), new Set(['s1']));
    expect(cache.has(offline)).toBe(false);
  });
});
