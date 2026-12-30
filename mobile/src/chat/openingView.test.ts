import { describe, expect, it } from 'vitest';
import { pendingAskFromEvents, subagentCalls, type ChatEvent } from '@hangar/core';
import { projectConversation } from './conversationProjection';
import { openingView } from './openingView';

const said = (id: string): ChatEvent => ({ id, kind: 'assistant_msg', text: id });
const asked = (id: string, text = id): ChatEvent => ({ id, kind: 'user_msg', text });
const base = { pending: [], serverQueue: null, provider: 'claude' as const, hiddenChildren: null };

describe('openingView', () => {
  it('a mensagem na fila vai para o painel, e o envio que a conversa já mostra não aparece em dobro', () => {
    const waiting: ChatEvent = { id: 'queued-1', kind: 'user_msg', text: 'depois', queued_delivered: false };
    const view = openingView([asked('u1', 'oi'), said('a1'), waiting], { ...base, pending: [{ id: 'p1', text: 'oi' }, { id: 'p2', text: 'outra' }] })!;
    expect(view.queuePanel.entries.map((entry) => entry.id)).toEqual(['1']);
    expect(view.pending.map((p) => p.id)).toEqual(['p2']);
  });

  it('o agente sem resultado conta como rodando, e o terminado não', () => {
    const call = (id: string): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: 'Agent', tool_input: { description: id, prompt: id } });
    const view = openingView([call('open'), call('done'), { id: 'r', kind: 'tool_result', tool_use_id: 'done', result: 'ok' }], base)!;
    expect(view.agentesRodando.map((agent) => agent.id)).toEqual(['open']);
    expect(view.agentRuns.map((agent) => agent.id).sort()).toEqual(['done', 'open']);
  });

  it('fila, pergunta, subagente e página ficam iguais com a cauda cortada', () => {
    const call = (id: string, tool_name: string, tool_input: Record<string, unknown> = {}): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name, tool_input });
    const done = (id: string, extra: Partial<ChatEvent>): ChatEvent => ({ id: `r-${id}`, kind: 'tool_result', tool_use_id: id, ...extra });
    // O que o corte alcança é só a saída da ferramenta comum; o resto da cauda é o mesmo.
    const tail = (output: Partial<ChatEvent>) => [asked('u1', 'oi'), call('b1', 'Bash', { command: 'npm run build' }), done('b1', output),
      call('agent', 'Agent', { description: 'olha', prompt: 'olha' }), done('agent', { result: 'pronto' }), call('agent-2', 'Agent', { description: 'confere', prompt: 'confere' }),
      call('html', 'mcp__hangar__html_render', { title: 'x' }), done('html', { result: JSON.stringify({ hangar_page: { id: 'p', title: 'relatório' } }) }),
      call('b2', 'Bash', { command: 'npm test' }), done('b2', output), said('a1'),
      { id: 'queued-1', kind: 'user_msg', text: 'depois', queued_delivered: false } as ChatEvent,
      call('ask', 'AskUserQuestion', { questions: [{ question: 'Sigo?', header: 'Rumo', multiSelect: false, options: [{ label: 'Sim' }, { label: 'Não' }] }] })];
    const read = (events: ChatEvent[]) => {
      const view = openingView(events, base)!;
      const rows = projectConversation(null, { events, eventsRevision: 0, pref: 'busca', merge: true, tasksEnabled: false, pagesEnabled: true, running: new Set(), queuePanel: view.queuePanel }).data;
      return { rows: rows.map((row) => [row.type, row.id]), queue: view.queuePanel.entries, agents: view.agentRuns, running: view.agentesRodando,
        ask: pendingAskFromEvents(events, 'kimi'), calls: subagentCalls(events) };
    };
    const whole = read(tail({ result: 'linha\n'.repeat(200) }));
    expect(whole.rows.map(([type]) => type)).toEqual(expect.arrayContaining(['agents', 'page', 'fold']));
    expect(whole.queue).toHaveLength(1);
    expect(whole.ask).toBeTruthy();
    expect(read(tail({ result: null, lite: { result_lines: 200 } }))).toEqual(whole);
  });

  it('com as falas internas escondidas, um recado no fim da conversa faz começar na primeira mensagem do dono', () => {
    const events = [said('a0'), { ...asked('queued-1'), queued_delivered: false }, asked('c1', '[de: api] [filha] terminei'), said('a'), asked('u1'), said('a1')];
    expect(openingView(events, { ...base, hiddenChildren: new Set<string>() })?.events.map((ev) => ev.id)).toEqual(['u1', 'a1']);
    expect(openingView([said('a0'), asked('c1', '[de: api] [filha] terminei'), said('a')], { ...base, hiddenChildren: new Set<string>() })).toBeNull();
    expect(openingView(events, base)?.events).toBe(events);
    expect(openingView([], base)).toBeNull();
  });

  it('com as falas internas escondidas, turno longo sem recado nenhum aparece inteiro, com ou sem a mensagem que o abriu', () => {
    const work = [said('a0'), said('a1')];
    expect(openingView(work, { ...base, hiddenChildren: new Set<string>() })?.events).toBe(work);
    const group = [said('a0'), asked('g1', '[grupo: api] parte 1 pronta'), said('a1')];
    expect(openingView(group, { ...base, hiddenChildren: new Set(['api']) })).toBeNull();
    const later = [said('a0'), asked('u1'), said('a1')];
    expect(openingView(later, { ...base, hiddenChildren: new Set<string>() })?.events).toBe(later);
  });
});
