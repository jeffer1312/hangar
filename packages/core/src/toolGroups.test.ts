import { describe, it, expect } from 'vitest';
import { agruparConversa } from './toolGroups';
import type { ChatEvent } from './types';

const ev = (kind: ChatEvent['kind'], id: string, extra: Partial<ChatEvent> = {}): ChatEvent => ({ kind, id, ...extra });
const tool = (id: string, name = 'Bash') => ev('tool_use', id, { tool_name: name, tool_use_id: id });
const semPensamento = () => false;
const soBusca = (n?: string | null) => n === 'WebSearch' || n === 'WebFetch' || n === 'ToolSearch';

describe('agruparConversa', () => {
  it('1 ou 2 ferramentas seguidas ficam soltas; 3+ viram grupo', () => {
    const a = agruparConversa([tool('a'), tool('b'), ev('assistant_msg', 'm', { text: 'x' })], { entraNoPensamento: semPensamento });
    expect(a.map((i) => i.type)).toEqual(['tool', 'tool', 'event']);
    const b = agruparConversa([tool('a'), tool('b'), tool('c')], { entraNoPensamento: semPensamento });
    expect(b).toEqual([{ type: 'group', id: 'g-a', tools: [tool('a'), tool('b'), tool('c')] }]);
  });

  it('o agente fica fora do grupo e parte a sequência', () => {
    const r = agruparConversa([tool('a'), tool('g', 'Agent'), tool('b')], { entraNoPensamento: semPensamento, groupMin: 1 });
    expect(r.map((i) => `${i.type}:${i.id}`)).toEqual(['group:g-a', 'tool:g', 'group:g-b']);
  });

  it('a página publicada fica fora do grupo e parte a sequência', () => {
    const r = agruparConversa([tool('a'), tool('h', 'mcp__hangar__html_render'), tool('b')], { entraNoPensamento: semPensamento, groupMin: 1 });
    expect(r.map((i) => `${i.type}:${i.id}`)).toEqual(['group:g-a', 'tool:h', 'group:g-b']);
  });

  it('a página publicada nunca some dentro do pensamento, nem quando tudo entra nele', () => {
    const r = agruparConversa([ev('thinking', 'p1'), tool('h', 'mcp__hangar__html_render')], { entraNoPensamento: () => true });
    expect(r.map((i) => `${i.type}:${i.id}`)).toEqual(['pensamento:p-p1', 'tool:h']);
  });

  it('o Computer Use fica fora do grupo e do pensamento e parte a sequência', () => {
    const run = ev('tool_use', 'c', { tool_name: 'mcp__hangar-computer-control__objetivo', tool_use_id: 'toolu_c' });
    const r = agruparConversa([tool('a'), run, tool('b')], { entraNoPensamento: semPensamento, groupMin: 1 });
    expect(r.map((i) => `${i.type}:${i.id}`)).toEqual(['group:g-a', 'tool:c', 'group:g-b']);
    const thought = agruparConversa([ev('thinking', 'p1'), run], { entraNoPensamento: () => true });
    expect(thought.map((i) => `${i.type}:${i.id}`)).toEqual(['pensamento:p-p1', 'tool:c']);
  });

  it('tool_result nunca vira item', () => {
    const r = agruparConversa([tool('a'), ev('tool_result', 'r', { tool_use_id: 'a' })], { entraNoPensamento: semPensamento });
    expect(r.map((i) => i.id)).toEqual(['a']);
  });

  it('pensamentos consecutivos e a busca entre eles viram um bloco; Bash fecha o bloco', () => {
    const r = agruparConversa(
      [ev('thinking', 'p1', { text: 'hm' }), tool('s', 'WebSearch'), ev('thinking', 'p2'), tool('b'), ev('thinking', 'p3')],
      { entraNoPensamento: soBusca },
    );
    expect(r.map((i) => [i.type, i.id])).toEqual([['pensamento', 'p-p1'], ['tool', 'b'], ['pensamento', 'p-p3']]);
    expect((r[0] as { eventos: ChatEvent[] }).eventos.map((e) => e.id)).toEqual(['p1', 's', 'p2']);
  });

  it('a frase de andamento do Claude é fala: sai do bloco e o parte; vazia, segue pensamento', () => {
    const r = agruparConversa([ev('thinking', 'p1', { text: 'hm' }), ev('thinking', 'u', { text: 'Publicado.', progress_update: true }),
      ev('thinking', 'p2', { text: ' ', progress_update: true })], { entraNoPensamento: soBusca });
    expect(r.map((i) => `${i.type}:${i.id}`)).toEqual(['pensamento:p-p1', 'event:u', 'pensamento:p-p2']);
  });

  it('busca sem pensamento aberto antes continua card solto', () => {
    const r = agruparConversa([tool('s', 'WebSearch')], { entraNoPensamento: soBusca });
    expect(r[0].type).toBe('tool');
  });

  it('ids repetidos ganham sufixo em vez de derrubar a lista', () => {
    const r = agruparConversa([ev('user_msg', 'q', { text: 'a' }), ev('user_msg', 'q', { text: 'b' })], { entraNoPensamento: semPensamento });
    expect(new Set(r.map((i) => i.id)).size).toBe(2);
  });
});
