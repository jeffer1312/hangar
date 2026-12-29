import { describe, expect, it } from 'vitest';
import type { ChatEvent } from '@hangar/core';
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
