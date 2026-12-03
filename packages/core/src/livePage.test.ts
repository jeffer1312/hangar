import { describe, expect, it } from 'vitest';
import { addLivePage, parseLivePage, unseenLivePages, type LivePage } from './htmlPage';
import type { ChatEvent } from './types';

const TOOL = 'mcp__hangar__html_render';
const frame = (id: string, ts = 100) => JSON.stringify({ tool: TOOL, hangar_page: { id, title: 'Mock ' + id, height: null, heights: {}, own_theme: false }, ts });
const live = (id: string, ts = 100) => parseLivePage(frame(id, ts))!;
const call = (useId: string, ts = 50): ChatEvent => ({ kind: 'tool_use', id: 'u' + useId, tool_name: TOOL, tool_use_id: useId, ts });
const result = (useId: string, pageId: string, extra: Partial<ChatEvent> = {}): ChatEvent => ({
  kind: 'tool_result', id: 'r' + useId, tool_use_id: useId, ts: 120,
  result: JSON.stringify({ hangar_page: { id: pageId, title: 'Mock' } }), ...extra,
});

describe('página ao vivo (SSE page)', () => {
  it('lê o quadro do evento com o ts', () => {
    expect(live('p1', 12.5)).toEqual({ page: { id: 'p1', title: 'Mock p1', height: null, heights: {}, ownTheme: false }, ts: 12.5 });
    expect(parseLivePage('{')).toBeNull();
    expect(parseLivePage(JSON.stringify({ tool: 'Bash', hangar_page: { id: 'x', title: 't' } }))).toBeNull();
  });

  it('o replay da mesma página não duplica e a ordem é a da publicação', () => {
    let list: readonly LivePage[] = [];
    list = addLivePage(list, live('a'));
    list = addLivePage(list, live('b'));
    const same = addLivePage(list, live('a'));
    expect(same).toBe(list);
    expect(list.map((p) => p.page.id)).toEqual(['a', 'b']);
  });

  it('some quando o tool_result com a mesma página chega, mesmo antes da chamada no lote', () => {
    const list = [live('a'), live('b')];
    expect(unseenLivePages(list, [call('t1')], 'working')).toBe(list);
    const after = unseenLivePages(list, [result('t1', 'a', { ts: 50 }), call('t1')], 'working');
    expect(after.map((p) => p.page.id)).toEqual(['b']);
    expect(unseenLivePages(list, [call('t1'), result('t1', 'a'), call('t2'), result('t2', 'b')], 'working')).toEqual([]);
  });

  it('resultado com erro ou de outra tool não tira a página', () => {
    const list = [live('a')];
    expect(unseenLivePages(list, [call('t1'), result('t1', 'a', { is_error: true })], 'working')).toBe(list);
    const bash: ChatEvent = { kind: 'tool_use', id: 'ub', tool_name: 'Bash', tool_use_id: 't9', ts: 50 };
    expect(unseenLivePages(list, [bash, result('t9', 'a')], 'working')).toBe(list);
  });

  it('página publicada antes do trecho carregado fica de fora', () => {
    const list = [live('velha', 10), live('nova', 100)];
    expect(unseenLivePages(list, [call('t1', 50)], 'working').map((p) => p.page.id)).toEqual(['nova']);
    expect(unseenLivePages(list, [], 'working')).toBe(list);
  });

  it('página de um turno anterior (script interrompido) fica de fora; mensagem na fila não abre turno', () => {
    const list = [live('anterior', 180), live('atual', 210)];
    const user = (id: string, ts: number): ChatEvent => ({ kind: 'user_msg', id, ts });
    const events = [call('t1', 50), user('m2', 200), user('queued-x', 300)];
    expect(unseenLivePages(list, events, 'working').map((p) => p.page.id)).toEqual(['atual']);
  });

  it('só num turno: parada, o transcript manda; estado ainda não lido não decide', () => {
    const list = [live('a')];
    expect(unseenLivePages(list, [call('t1')], 'awaiting_input')).toBe(list);
    expect(unseenLivePages(list, [call('t1')], 'idle')).toEqual([]);
    expect(unseenLivePages(list, [call('t1')], 'dead')).toEqual([]);
    expect(unseenLivePages(list, [call('t1')], null)).toBe(list);
  });
});
