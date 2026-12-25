import { describe, expect, it } from 'vitest';
import { agruparConversa, type ChatEvent, type WorkSummary } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { appendFoldSummary, callTarget, failedLabel, foldConversation, memoriesLabel, summaryTitle, updateFoldSummary } from './fold';

const ev = (id: string, kind: ChatEvent['kind'], extra: Partial<ChatEvent> = {}): ChatEvent => ({ id, kind, ...extra });
const bash = (id: string) => ev(id, 'tool_use', { tool_name: 'Bash', tool_input: { command: 'ls' } });

describe('foldConversation', () => {
  it('junta pensamento, chamada solta e grupo seguidos num trecho só, entre mensagens', () => {
    const eventos = [
      ev('u1', 'user_msg', { text: 'oi' }),
      ev('t1', 'thinking', { text: 'pensando.' }),
      bash('b1'),
      bash('b2'),
      bash('b3'),
      ev('a1', 'assistant_msg', { text: 'feito' }),
      bash('b4'),
    ];
    const rows = foldConversation(agruparConversa(eventos, { entraNoPensamento: () => false }));
    expect(rows.map((r) => r.type)).toEqual(['event', 'fold', 'event', 'fold']);
    const fold = rows[1];
    expect(fold.type === 'fold' && fold.parts.map((p) => p.id)).toEqual(['t1', 'b1', 'b2', 'b3']);
    expect(fold.id).toBe('f-p-t1');
  });

  it('5000 itens copiam as partes uma vez, sem concatenação quadrática nem mutar entrada', () => {
    const items = Array.from({ length: 5000 }, (_, i) => ({ type: 'tool' as const, id: `b${i}`, ev: bash(`b${i}`) }));
    const iterator = Array.prototype[Symbol.iterator];
    let copies = 0;
    Array.prototype[Symbol.iterator] = function* () {
      for (const value of iterator.call(this)) { copies++; yield value; }
      return undefined;
    };
    let rows;
    try { rows = foldConversation(items); } finally { Array.prototype[Symbol.iterator] = iterator; }
    expect(rows[0].type === 'fold' && rows[0].parts).toHaveLength(5000);
    expect(items).toHaveLength(5000);
    expect(copies).toBeLessThan(5000 * 4);
  });

  it('id do trecho não muda quando ele cresce na cauda', () => {
    const base = [ev('t1', 'thinking', { text: 'x' }), bash('b1')];
    const antes = foldConversation(agruparConversa(base, { entraNoPensamento: () => false }));
    const depois = foldConversation(agruparConversa([...base, bash('b2'), bash('b3')], { entraNoPensamento: () => false }));
    expect(depois[0].id).toBe(antes[0].id);
  });

  it('página publicada sai do trecho e corta a junção; sem página, segue linha comum', () => {
    const page = { id: 'pg', title: 'T', height: null, heights: {}, ownTheme: false };
    const render = ev('h1', 'tool_use', { tool_name: 'mcp__hangar__html_render', tool_use_id: 'h1' });
    const eventos = [bash('b1'), render, bash('b2')];
    const items = agruparConversa(eventos, { entraNoPensamento: () => false });
    const rows = foldConversation(items, true, (e) => (e.id === 'h1' ? page : null));
    expect(rows.map((r) => r.type)).toEqual(['fold', 'page', 'fold']);
    expect(rows[1].type === 'page' && rows[1].page).toBe(page);
    expect(foldConversation(items, true).map((r) => r.type)).toEqual(['fold']);
  });
});

const work = (id: string, counts: Partial<WorkSummary> = {}): ChatEvent => ev(id, 'work', { work: {
  to: `${id}-end`, thoughts: 0, read: 0, searched: 0, edited: 0, created: 0, ran: 0, other: 0, failures: 0, memories: 0, ...counts } });

describe('summaryTitle', () => {
  const title = (parts: ChatEvent[]) => summaryTitle(appendFoldSummary(undefined, parts, () => null));

  it('raciocínio primeiro, depois a contagem por família', () => {
    expect(title([ev('t1', 'thinking'), ev('t2', 'thinking'), bash('b1'), bash('b2')]))
      .toBe(`${m.native_capsule_thought_times({ n: 2 })} · ${m.native_capsule_commands({ n: 2 })}`);
    expect(title([ev('t1', 'thinking')])).toBe(m.native_capsule_thought_times_1());
  });

  it('o description do Bash não vira título e o ToolSearch não conta', () => {
    expect(title([
      ev('s', 'tool_use', { tool_name: 'ToolSearch' }),
      ev('b', 'tool_use', { tool_name: 'Bash', tool_input: { command: 'ls', description: 'Lista' } }),
    ])).toBe(m.native_capsule_commands_1());
  });

  it('o trecho resumido no servidor soma com as chamadas que a conversa já tinha', () => {
    const parts = [work('w', { thoughts: 4, read: 12, edited: 3, created: 2, ran: 33, failures: 1, memories: 2 }), ev('t', 'thinking'), bash('b')];
    const summary = appendFoldSummary(undefined, parts, () => null);
    expect(summaryTitle(summary)).toBe([m.native_capsule_thought_times({ n: 5 }), m.native_capsule_files({ n: 12 }),
      m.native_capsule_edits({ n: 5 }), m.native_capsule_commands({ n: 34 })].join(' · '));
    expect([summary.failures, summary.memories, summary.summarized]).toEqual([1, 2, true]);
  });
});

it('o trecho resumido entra no trabalho entre as mensagens, sem virar mensagem', () => {
  const items = agruparConversa([ev('u', 'user_msg', { text: 'oi' }), work('w'), bash('b'), ev('a', 'assistant_msg', { text: 'feito' })],
    { entraNoPensamento: () => false });
  const rows = foldConversation(items);
  expect(rows.map((row) => row.type)).toEqual(['event', 'fold', 'event']);
  expect(rows[1].type === 'fold' && rows[1].parts.map((part) => part.id)).toEqual(['w', 'b']);
  expect(foldConversation(items, false).map((row) => row.type)).toEqual(['event', 'fold', 'fold', 'event']);
});

describe('memórias guardadas no resumo', () => {
  const save = (id: string) => ev(id, 'tool_use', { tool_name: 'mcp__hangar__memory_save', tool_use_id: id });
  const note = JSON.stringify({ note: { id: 'x', title: 'X', body: '' }, related: [] });
  const ok = (id: string): ChatEvent => ev(`r-${id}`, 'tool_result', { tool_use_id: id, result: note });

  it('conta só o memory_save que virou nota, e o resultado que chega depois soma', () => {
    const parts = [save('a'), save('b'), save('c'), bash('d')];
    const results = new Map<string, ChatEvent>([['a', ok('a')], ['b', { ...ok('b'), is_error: true }]]);
    const summary = appendFoldSummary(undefined, parts, (e) => results.get(e.id) ?? null);
    expect(summary.memories).toBe(1);
    const updated = updateFoldSummary(summary, [parts[2]], null, ok('c'));
    expect(updated.memories).toBe(2);
    expect(memoriesLabel(updated.memories)).toBe(m.mobile_tool_sheet_memory_saved({ n: 2 }));
    expect(summaryTitle(updated)).not.toContain(memoriesLabel(2));
    const plain = updateFoldSummary(summary, [parts[2]], null, { ...ok('c'), result: 'memory_invalid: argumentos' });
    expect(plain.memories).toBe(1);
  });

  it('singular e vazio', () => {
    expect(memoriesLabel(0)).toBe('');
    expect(memoriesLabel(1)).toBe(m.mobile_tool_sheet_memory_saved_1());
  });
});

describe('failedLabel e callTarget', () => {
  it('falha conta no singular e plural', () => {
    expect(failedLabel(0)).toBe('');
    expect(failedLabel(1)).toBe(m.native_tools_failed_1());
    expect(failedLabel(3)).toBe(m.native_tools_failed({ n: 3 }));
  });

  it('ferramenta de arquivo mostra só o nome; comando fica inteiro', () => {
    expect(callTarget('Read', '/repo/src/a.ts (offset=10)')).toBe('a.ts (offset=10)');
    expect(callTarget('Bash', 'cat /etc/hosts')).toBe('cat /etc/hosts');
  });
});
