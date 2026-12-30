// @vitest-environment happy-dom
import { act, createElement, type ComponentProps } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { Pressable } from 'react-native';
import type { ChatEvent } from '@hangar/core';
import { projectConversation, type ProjectionInput } from '../conversationProjection';
import { ToolGroup } from './ToolGroup';
import { ToolCard } from './ToolCard';
import { CallLoadContext, WorkDetailContext, workKey, type CallLoads, type WorkDetail } from './workDetail';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return { ...native, Pressable: vi.fn(native.Pressable) };
});

vi.mock('./desktopLook', async (original) => {
  const look = await original<typeof import('./desktopLook')>();
  return { ...look, desktopSummary: vi.fn(look.desktopSummary) };
});
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: () => null }));
vi.mock('expo-file-system', () => ({}));
vi.mock('expo-clipboard', () => ({}));
vi.mock('expo-sharing', () => ({}));
vi.mock('expo-intent-launcher', () => ({}));
vi.mock('expo-router', () => ({ useRouter: () => ({}) }));
vi.mock('expo-audio', () => ({}));
vi.mock('expo-secure-store', () => ({}));
vi.mock('expo-glass-effect', () => ({ isLiquidGlassAvailable: () => false }));
vi.mock('sonner-native', () => ({ toast: { error: () => {}, success: () => {} } }));
vi.mock('react-native-gifted-charts', () => ({}));
vi.mock('expo-linear-gradient', () => ({}));
vi.mock('expo-blur', () => ({}));
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: () => null }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }) }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('Terminal mantém Update e o diff numerado à vista sem abrir detalhe', () => {
  const use: ChatEvent = { id: 'edit', kind: 'tool_use', tool_use_id: 'edit', tool_name: 'Edit',
    tool_input: { file_path: '/src/app.ts', old_string: 'const old = 1;', new_string: 'const next = 2;' } };
  const result: ChatEvent = { id: 'done', kind: 'tool_result', tool_use_id: 'edit', result: 'ok',
    patch: [{ old_start: 42, new_start: 42, lines: ['-const old = 1;', '+const next = 2;'] }] };
  const container = document.createElement('div');
  const root = createRoot(container);
  const onAbrir = vi.fn();
  try {
    act(() => root.render(createElement(ToolGroup, { parts: [use], resultOf: () => result, onAbrir, look: 'terminal' })));
    expect(container.textContent).toContain('Update');
    expect(container.textContent).toContain('(app.ts)');
    expect(container.textContent).toContain('⎿');
    expect(container.textContent).toContain('42 - const old = 1;');
    expect(container.textContent).toContain('42 + const next = 2;');
    expect(container.querySelector('button')).toBeNull();
    expect(onAbrir).not.toHaveBeenCalled();
  } finally {
    act(() => root.unmount());
  }
});

it('Terminal dobra leituras mas mantém edição e falha visíveis, abrindo a saída na conversa', () => {
  const read = (id: string): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: 'Read', tool_input: { file_path: '/src/same.ts' } });
  const parts: ChatEvent[] = [read('read-1'), read('read-2'),
    { id: 'edit', kind: 'tool_use', tool_use_id: 'edit', tool_name: 'Edit', tool_input: { file_path: '/src/app.ts', old_string: 'a', new_string: 'b' } },
  ];
  const resultOf = (tool: ChatEvent): ChatEvent => ({ id: `r-${tool.id}`, kind: 'tool_result', tool_use_id: tool.id,
    result: tool.id === 'read-1' ? 'permission-denied\nmore-error-details' : 'ok', is_error: tool.id === 'read-1' });
  const container = document.createElement('div');
  const root = createRoot(container);
  const onAbrir = vi.fn(), onExpand = vi.fn();
  try {
    act(() => root.render(createElement(ToolGroup, { parts, resultOf, onAbrir, onExpand, look: 'terminal' })));
    expect(container.textContent?.toLowerCase()).toContain(m.term_dobra_leu_1().toLowerCase());
    expect(container.textContent).toContain('permission-denied');
    expect(container.textContent).toContain('Update(app.ts)');
    expect(container.textContent).not.toContain('Read(same.ts)');
    act(() => container.querySelector('button')!.click());
    expect(container.textContent).toContain('Read(same.ts)');
    const head = [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label')?.startsWith('Read:'))!;
    act(() => head.click());
    expect(container.textContent).toContain('more-error-details');
    expect(onExpand).toHaveBeenCalledTimes(2);
    expect(onAbrir).not.toHaveBeenCalled();
    act(() => head.click());
    expect(container.textContent).not.toContain('more-error-details');
    expect(container.textContent).toContain('Read(same.ts)');
  } finally { act(() => root.unmount()); }
});

it('Terminal recolhe pelo corpo sem tomar o toque longo usado para selecionar', () => {
  const use: ChatEvent = { id: 'shell', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'pwd' } };
  const result: ChatEvent = { id: 'output', kind: 'tool_result', result: '/repo\nsecond-output-line' };
  const container = document.createElement('div');
  const root = createRoot(container);
  try {
    act(() => root.render(createElement(ToolCard, { use, result, look: 'terminal', onPress: vi.fn() })));
    act(() => container.querySelector('button')!.click());
    vi.mocked(Pressable).mockClear();
    // Recolhe pelo cabeçalho e abre de novo para capturar os controles montados.
    act(() => container.querySelector('button')!.click());
    act(() => container.querySelector('button')!.click());
    const body = vi.mocked(Pressable).mock.calls.map(([props]) => props).find((props) => props.accessible === false && props.onLongPress);
    expect(body).toBeDefined();
    act(() => { body!.onPressIn?.({} as never); body!.onLongPress?.({} as never); body!.onPress?.({} as never); });
    expect(container.textContent).toContain('second-output-line');
    act(() => { body!.onPressIn?.({} as never); body!.onPress?.({} as never); });
    expect(container.textContent).not.toContain('second-output-line');
  } finally { act(() => root.unmount()); }
});

it('Terminal aberto mostra o código de saída acima da saída', () => {
  const use: ChatEvent = { id: 'shell', kind: 'tool_use', tool_name: 'Bash', tool_input: { command: 'false' } };
  const result: ChatEvent = { id: 'output', kind: 'tool_result', result: 'Exit code 1\nboom', is_error: true };
  const container = document.createElement('div');
  const root = createRoot(container);
  try {
    act(() => root.render(createElement(ToolCard, { use, result, look: 'terminal', onPress: vi.fn() })));
    act(() => container.querySelector('button')!.click());
    // Em inglês a etiqueta repete a primeira linha da saída: a prova é ela logo antes do texto cru.
    expect(container.textContent).toContain(`${m.ferr_desktop_codigo_saida({ n: 1 })}${result.result}`);
  } finally { act(() => root.unmount()); }
});

it('Terminal corta Write em dez linhas, limita a expansão e permite ver o restante separado', () => {
  const use: ChatEvent = { id: 'write', kind: 'tool_use', tool_name: 'Write', tool_input: { file_path: '/repo/large.ts',
    content: Array.from({ length: 450 }, (_, i) => `line-${i + 1}`).join('\n') } };
  const result: ChatEvent = { id: 'written', kind: 'tool_result', result: 'ok' };
  const container = document.createElement('div');
  const root = createRoot(container);
  const onPress = vi.fn(), onExpand = vi.fn();
  try {
    act(() => root.render(createElement(ToolCard, { use, result, look: 'terminal', onPress, onExpand })));
    expect(container.textContent).toContain('10 + line-10');
    expect(container.textContent).not.toContain('11 + line-11');
    act(() => container.querySelector('button')!.click());
    expect(container.textContent).toContain('400 + line-400');
    expect(container.textContent).not.toContain('401 + line-401');
    expect(container.textContent).toContain(m.native_side_diff_truncated());
    const detail = [...container.querySelectorAll('button')].find((b) => b.textContent === m.tool_ver_separado())!;
    act(() => detail.click());
    expect(onPress).toHaveBeenCalledExactlyOnceWith(use);
    expect(onExpand).toHaveBeenCalledTimes(1);
  } finally { act(() => root.unmount()); }
});

it('Terminal desenha só o começo de uma linha gigante, no diff e na saída', () => {
  const line = 'x'.repeat(300_000);
  const cases: [ChatEvent, ChatEvent][] = [
    [{ id: 'w', kind: 'tool_use', tool_use_id: 'w', tool_name: 'Write', tool_input: { file_path: '/src/dados.json', content: line } },
      { id: 'rw', kind: 'tool_result', tool_use_id: 'w', result: 'ok', patch: [{ old_start: 1, new_start: 1, lines: [`-${line}`, `+${line}y`] }] }],
    [{ id: 'b', kind: 'tool_use', tool_use_id: 'b', tool_name: 'Bash', tool_input: { command: 'cat dados.json' } },
      { id: 'rb', kind: 'tool_result', tool_use_id: 'b', result: line, is_error: true }],
  ];
  for (const [use, result] of cases) {
    const container = document.createElement('div');
    const root = createRoot(container);
    try {
      act(() => root.render(createElement(ToolCard, { use, result, look: 'terminal', onPress: vi.fn() })));
      // A saída de comando nasce recolhida; o diff já nasce à vista.
      if (use.tool_name === 'Bash') act(() => { container.querySelector('button')!.click(); });
      expect(container.textContent).toContain('x'.repeat(100));
      expect(container.textContent!.length).toBeLessThan(10_000);
      expect(container.textContent).toContain(m.tool_ver_separado());
    } finally {
      act(() => root.unmount());
    }
  }
});

const numbered = (count: number) => Array.from({ length: count }, (_, i) => `line-${i + 1}`);
// Cada par é a mesma chamada: inteira, e como a cauda cortada a manda.
const ran: ChatEvent = { id: 'c', kind: 'tool_use', tool_use_id: 'c', tool_name: 'Bash', tool_input: { command: 'npm run build' } };
const output: ChatEvent = { id: 'r', kind: 'tool_result', tool_use_id: 'c', result: numbered(90).join('\n') };
const wholeRun: [ChatEvent, ChatEvent] = [ran, output];
const cutRun: [ChatEvent, ChatEvent] = [ran, { ...output, result: null, lite: { result_lines: 90 } }];
const edited: ChatEvent = { ...ran, tool_name: 'Edit', tool_input: { file_path: '/src/app.ts', old_string: 'old text', new_string: 'new' } };
const patched: ChatEvent = { ...output, result: 'ok', patch: [{ old_start: 1, new_start: 1, lines: numbered(60).map((line) => `+${line}`) }] };
const cutEdit: ChatEvent = { ...edited, tool_input: { ...edited.tool_input, old_string: 'old' }, lite: {} };

function terminalCall() {
  const container = document.createElement('div');
  const root = createRoot(container);
  const load = vi.fn(), onExpand = vi.fn();
  return { container, load, onExpand, close: () => act(() => root.unmount()),
    show: ([use, result]: [ChatEvent, ChatEvent], loads: CallLoads = {}) => act(() => root.render(createElement(CallLoadContext.Provider, { value: { loads, load } },
      createElement(ToolCard, { use, result, look: 'terminal', onPress: vi.fn(), onExpand })))),
    toggle: () => act(() => container.querySelector('button')!.click()),
    retry: () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.mobile_work_failed()) };
}

it('Terminal busca a chamada cortada ao abrir, mostra a falha e o conteúdo que chega', () => {
  const { container, load, onExpand, close, show, toggle, retry } = terminalCall();
  try {
    show(wholeRun);
    const closed = container.textContent;
    show(cutRun);
    expect(container.textContent).toBe(closed);
    expect(load).not.toHaveBeenCalled();
    toggle();
    expect(load).toHaveBeenCalledExactlyOnceWith(ran);
    show(cutRun, { c: 'loading' });
    expect(retry()).toBeUndefined();
    show(cutRun, { c: 'failed' });
    expect(load).toHaveBeenCalledTimes(1);
    act(() => retry()!.click());
    expect(load).toHaveBeenCalledTimes(2);
    onExpand.mockClear();
    show(wholeRun);
    expect(retry()).toBeUndefined();
    expect(container.textContent).toContain('line-90');
    expect(onExpand, 'o conteúdo que chega segura a lista de novo').toHaveBeenCalledTimes(1);
  } finally { close(); }
});

it('Terminal abre a diferença de uma edição cortada sem pedir nada', () => {
  const { container, load, close, show, toggle } = terminalCall();
  try {
    show([edited, patched]);
    const closed = container.textContent;
    show([cutEdit, patched]);
    expect(container.textContent).toBe(closed);
    expect(closed).not.toContain('line-60');
    toggle();
    expect(container.textContent).toContain('line-60');
    expect(load).not.toHaveBeenCalled();
  } finally { close(); }
});

it('Terminal mantém expostas as ferramentas dentro de um pensamento', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  const parts: ChatEvent[] = [{ id: 'think', kind: 'thinking', text: 'why' },
    { id: 'search', kind: 'tool_use', tool_name: 'WebSearch', tool_input: { query: 'native-appearance' } }];
  try {
    act(() => root.render(createElement(ToolGroup, { parts, resultOf: (): ChatEvent => ({ id: 'done', kind: 'tool_result', result: 'ok' }), onAbrir: vi.fn(), look: 'terminal' })));
    expect(container.textContent).toContain('WebSearch(native-appearance)');
  } finally { act(() => root.unmount()); }
});

it('avisa antes de expandir o grupo real, mas não ao recolher', () => {
  const parts: ChatEvent[] = [
    { id: 'first', kind: 'thinking', text: 'first-thought' },
    { id: 'second', kind: 'thinking', text: 'second-thought' },
  ];
  const container = document.createElement('div');
  const root = createRoot(container);
  const onExpand = vi.fn(() => expect(container.textContent).not.toContain('first-thought'));
  try {
    act(() => root.render(createElement(ToolGroup, { parts, resultOf: () => null, onAbrir: () => {}, onExpand })));
    const head = container.querySelector('button')!;
    const inset = head.style.marginLeft;
    expect(parseFloat(head.style.minHeight)).toBeGreaterThanOrEqual(44);
    act(() => head.click());
    expect(head.style.marginLeft).toBe(inset);
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('first-thought');
    act(() => head.click());
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(container.textContent).not.toContain('first-thought');
  } finally {
    act(() => root.unmount());
  }
});

it('avisa antes de Mostrar todas no grupo real', () => {
  const parts: ChatEvent[] = Array.from({ length: 41 }, (_, i) => ({ id: `thought-${i}`, kind: 'thinking', text: `thought-${i}-text` }));
  const container = document.createElement('div');
  const root = createRoot(container);
  const onExpand = vi.fn(() => expect(container.textContent).not.toContain('thought-40-text'));
  try {
    act(() => root.render(createElement(ToolGroup, { parts, resultOf: () => null, onAbrir: () => {}, onExpand })));
    act(() => container.querySelector('button')!.click());
    onExpand.mockClear();
    const showAll = [...container.querySelectorAll('button')].find(button => button.textContent === m.tool_mostrar_todas({ n: 41 }))!;
    expect(container.textContent).not.toContain('thought-40-text');
    act(() => showAll.click());
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('thought-40-text');
  } finally {
    act(() => root.unmount());
  }
});

it('trecho recolhido com 5000 chamadas e 200 appends não reconta o histórico', () => {
  let reads = 0;
  const counted = (ev: ChatEvent) => new Proxy(ev, { get(target, key, receiver) {
    if (typeof key === 'string') reads++;
    return Reflect.get(target, key, receiver);
  } });
  const pair = (n: number): ChatEvent[] => [
    counted({ id: `t${n}`, kind: 'tool_use', tool_use_id: `t${n}`, tool_name: 'Bash', tool_input: { command: 'pwd' } }),
    counted({ id: `r${n}`, kind: 'tool_result', tool_use_id: `t${n}`, result: 'ok' }),
  ];
  let events = Array.from({ length: 5000 }, (_, i) => pair(i)).flat();
  const options = (events: ChatEvent[]): ProjectionInput => ({ events, eventsRevision: 0, merge: true, pref: 'busca', tasksEnabled: false, pagesEnabled: true, running: new Set() });
  let projection = projectConversation(null, options(events));
  const container = document.createElement('div');
  const root = createRoot(container);
  const render = () => {
    const row = projection.data[0];
    if (row.type !== 'fold') throw new Error('expected fold');
    act(() => root.render(createElement(ToolGroup, { parts: row.parts, resultOf: row.resultOf!, summary: row.summary, onAbrir: () => {} } as ComponentProps<typeof ToolGroup>)));
  };
  try {
    render();
    reads = 0;
    for (let i = 0; i < 200; i++) {
      events = [...events, ...pair(5000 + i)];
      projection = projectConversation(projection, options(events));
      render();
    }
    const deltaReads = reads;
    expect(container.querySelectorAll('button')).toHaveLength(1);
    expect(container.textContent).toContain('5200');
    expect(deltaReads).toBeLessThan(200 * 100);
  } finally {
    act(() => root.unmount());
  }
});

it('Claude Desktop nasce recolhido e abre cartão, falha e código de saída', () => {
  const bash = (id: string): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: 'Bash', tool_input: { command: `run-${id}` } });
  const results: Record<string, ChatEvent> = {
    ok: { id: 'r-ok', kind: 'tool_result', tool_use_id: 'ok', result: 'done' },
    bad: { id: 'r-bad', kind: 'tool_result', tool_use_id: 'bad', result: 'Exit code 1\nboom', is_error: true },
  };
  const container = document.createElement('div');
  const root = createRoot(container);
  const onExpand = vi.fn();
  try {
    act(() => root.render(createElement(ToolGroup, { parts: [bash('ok'), bash('bad')], resultOf: (t) => results[t.id] ?? null, onAbrir: () => {}, onExpand, look: 'claudeDesktop' })));
    expect(container.textContent).toBe(`${m.ferr_desktop_rodou({ n: 2 })} ${m.ferr_desktop_falhas_1()}`);
    act(() => container.querySelector('button')!.click());
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain('run-ok');
    expect(container.textContent).toContain(m.formato_tool_falhou());
    const failed = [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label')?.includes('run-bad'))!;
    act(() => failed.click());
    expect(container.textContent).toContain(m.ferr_desktop_codigo_saida({ n: 1 }));
    expect(container.textContent).toContain('boom');
  } finally {
    act(() => root.unmount());
  }
});

it('Claude Desktop abre o detalhe da chamada, no grupo e solta, para ver a saída ao vivo', () => {
  const use: ChatEvent = { id: 'live', kind: 'tool_use', tool_use_id: 'live', tool_name: 'Bash', tool_input: { command: 'npm run build' } };
  const openCall = (container: HTMLElement) => {
    act(() => container.querySelector('button')!.click());
    act(() => [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label')?.includes('npm run build'))!.click());
    const detail = [...container.querySelectorAll('button')].find((b) => b.textContent === m.tool_ver_separado());
    expect(detail).toBeDefined();
    act(() => detail!.click());
  };
  const container = document.createElement('div');
  const root = createRoot(container);
  const onAbrir = vi.fn(), onPress = vi.fn();
  try {
    act(() => root.render(createElement(ToolGroup, { parts: [use], resultOf: () => null, onAbrir, look: 'claudeDesktop' })));
    openCall(container);
    expect(onAbrir).toHaveBeenCalledExactlyOnceWith(use);
    act(() => root.render(createElement(ToolCard, { use, result: null, onPress, look: 'claudeDesktop' })));
    openCall(container);
    expect(onPress).toHaveBeenCalledExactlyOnceWith(use);
  } finally {
    act(() => root.unmount());
  }
});

it('Claude Desktop corta a saída aberta no limite do Terminal e deixa o resto para ver separado', () => {
  const use: ChatEvent = { id: 'big', kind: 'tool_use', tool_use_id: 'big', tool_name: 'Bash', tool_input: { command: 'seq 450' } };
  const result: ChatEvent = { id: 'r-big', kind: 'tool_result', tool_use_id: 'big', result: Array.from({ length: 450 }, (_, i) => `<out-${i + 1}>`).join('\n') };
  const container = document.createElement('div');
  const root = createRoot(container);
  const onAbrir = vi.fn();
  try {
    act(() => root.render(createElement(ToolGroup, { parts: [use], resultOf: () => result, onAbrir, look: 'claudeDesktop' })));
    act(() => container.querySelector('button')!.click());
    act(() => [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label')?.includes('seq 450'))!.click());
    expect(container.textContent).toContain('<out-400>');
    expect(container.textContent).not.toContain('<out-401>');
    expect(container.textContent).toContain(m.term_mais_linhas({ n: 50 }));
    act(() => [...container.querySelectorAll('button')].find((b) => b.textContent === m.tool_ver_separado())!.click());
    expect(onAbrir).toHaveBeenCalledExactlyOnceWith(use);
  } finally {
    act(() => root.unmount());
  }
});

it('Claude Desktop: render descartado não publica o cache das sequências', async () => {
  const { startTransition, Suspense } = await import('react');
  const { desktopSummary } = await import('./desktopLook');
  const bash = (id: string): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: 'Bash', tool_input: { command: id } });
  const [one, two] = [bash('one'), bash('two')];
  const resultOf = () => null, onAbrir = () => {};
  const never = new Promise<never>(() => {});
  const Suspends = () => { throw never; };
  const view = (parts: ChatEvent[], suspend: boolean) => createElement(Suspense, { fallback: null },
    createElement(ToolGroup, { parts, resultOf, onAbrir, look: 'claudeDesktop' }), suspend ? createElement(Suspends) : null);
  const container = document.createElement('div');
  const root = createRoot(container);
  try {
    await act(async () => root.render(view([one, two], false)));
    // Transição que suspende é descartada: o cache de [one] não pode substituir o de [one, two].
    await act(async () => startTransition(() => root.render(view([one], true))));
    vi.mocked(desktopSummary).mockClear();
    await act(async () => root.render(view([one, two], false)));
    expect(desktopSummary).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
  }
});

it('Claude Desktop: chamada solta sendo escrita diz escrevendo, não em execução', () => {
  const use: ChatEvent = { id: 'w', kind: 'tool_use', tool_use_id: 'w', tool_name: 'Bash', tool_input: { command: 'ls' } };
  const container = document.createElement('div');
  const root = createRoot(container);
  try {
    act(() => root.render(createElement(ToolCard, { use, result: null, onPress: () => {}, look: 'claudeDesktop', escrevendo: true })));
    expect(container.textContent).toContain(m.ferr_desktop_escrevendo({ n: 1 }));
    expect(container.textContent).not.toContain(m.ferr_desktop_executando({ n: 1 }));
  } finally {
    act(() => root.unmount());
  }
});


it('grupo fechado não ganha linha da chamada em voo, na Árvore, nos Chips e no Terminal', () => {
  // Script do Code Mode: o REPL e as chamadas de dentro dele chegam e terminam em sequência.
  const repl: ChatEvent = { id: 'repl', kind: 'tool_use', tool_use_id: 'repl', tool_name: 'REPL', tool_input: { code: 'await $`ls`', description: 'lista' } };
  const inner: ChatEvent = { id: 'inner', kind: 'tool_use', tool_use_id: 'inner', tool_name: 'Bash', tool_input: { command: 'cargo-em-voo' } };
  const done: ChatEvent = { id: 'r-repl', kind: 'tool_result', tool_use_id: 'repl', result: 'ok' };
  const container = document.createElement('div');
  const root = createRoot(container);
  try {
    for (const look of ['tree', 'chips', 'terminal'] as const) {
      // Seis chamadas: até cinco os Chips nascem abertos.
      const inners = [1, 2, 3, 4, 5].map((n) => ({ ...inner, id: `inner${n}`, tool_use_id: `inner${n}` }));
      const props = { parts: [repl, ...inners], onAbrir: () => {}, look };
      act(() => root.render(createElement(ToolGroup, { ...props, resultOf: (t) => (t.id === 'repl' ? done : null) })));
      expect(container.textContent).not.toContain('cargo-em-voo');
      const inFlight = container.textContent;
      act(() => root.render(createElement(ToolGroup, { ...props, resultOf: (t) => ({ ...done, id: `r-${t.id}`, tool_use_id: t.tool_use_id }) })));
      expect(container.textContent).not.toContain('cargo-em-voo');
      expect(container.textContent?.length).toBeGreaterThan(0);
      expect(inFlight?.length).toBeGreaterThan(0);
    }
  } finally {
    act(() => root.unmount());
  }
});

it.each(['tree', 'chips', 'terminal', 'claudeDesktop'] as const)('trecho resumido é uma linha e busca as chamadas ao abrir, estilo %s', (look) => {
  const summary: ChatEvent = { id: 'w', kind: 'work', work: {
    to: 'w9', thoughts: 1, read: 0, searched: 0, edited: 0, created: 0, ran: 60, other: 0, failures: 1, memories: 0 } };
  const load = vi.fn(), onExpand = vi.fn();
  const container = document.createElement('div');
  const root = createRoot(container);
  const draw = (detail?: WorkDetail) => act(() => root.render(createElement(WorkDetailContext.Provider,
    { value: { details: detail ? { [workKey(summary)]: detail } : {}, load } },
    createElement(ToolGroup, { parts: [summary], resultOf: () => null, onAbrir: () => {}, onExpand, look }))));
  try {
    draw();
    expect(container.textContent).toContain(`${m.native_capsule_thought_times_1()} · ${m.native_capsule_commands({ n: 60 })}`);
    expect(container.textContent).toContain(m.native_tools_failed_1());
    expect(load).not.toHaveBeenCalled();
    act(() => container.querySelector('button')!.click());
    expect(load).toHaveBeenCalledExactlyOnceWith(summary);

    draw({ state: 'failed', events: [] });
    act(() => [...container.querySelectorAll('button')].find((button) => button.textContent === m.mobile_work_failed())!.click());
    expect(load).toHaveBeenCalledTimes(2);

    onExpand.mockClear();
    draw({ state: 'ready', events: [
      { id: 'c', kind: 'tool_use', tool_use_id: 'c', tool_name: 'Bash', tool_input: { command: 'cargo check' } },
      { id: 'r', kind: 'tool_result', tool_use_id: 'c', result: 'ok' },
    ] });
    expect(container.textContent).toContain('cargo check');
    // As linhas que chegam não levam a conversa ao fim.
    expect(onExpand).toHaveBeenCalled();
    act(() => [...container.querySelectorAll('button')].find((button) => button.textContent === m.native_show_more())!.click());
    expect(load).toHaveBeenLastCalledWith(summary, true);
    act(() => container.querySelector('button')!.click());
    expect(container.textContent).not.toContain('cargo check');
  } finally {
    act(() => root.unmount());
  }
});
