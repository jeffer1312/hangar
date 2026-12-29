import { describe, expect, it } from 'vitest';
import { agruparConversa, entraNoPensamento, htmlPageFromResult, parseVisualPair, type ChatEvent, type VisualPair } from '@hangar/core';
import { appendFoldSummary, foldConversation, summaryTitle } from './tools/fold';
import { internalReplyFilter, placeVisualRows, projectConversation, toolFilter, type ConversationProjection, type ProjectionInput } from './conversationProjection';

const tool = (id: string, name = 'Bash', input = {}): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: name, tool_input: input });
const result = (id: string, text = 'ok', error = false): ChatEvent => ({ id: `r-${id}`, kind: 'tool_result', tool_use_id: id, result: text, is_error: error });
const message = (id: string): ChatEvent => ({ id, kind: 'assistant_msg', text: id });
const input = (events: ChatEvent[], patch: Partial<ProjectionInput> = {}): ProjectionInput => ({
  events, eventsRevision: 0, pref: 'busca', merge: true, tasksEnabled: false, pagesEnabled: true, running: new Set(), ...patch,
});

const pageResult = (id: string) => result(id, JSON.stringify({ hangar_page: { id: 'page', title: 'report' } }));
const plainRows = (rows: ConversationProjection['data']) => rows.map((row) => {
  const { resultOf: _resultOf, summary: _summary, ...plain } = row;
  return plain;
});

describe.each([[true, false], [false, false], [false, true]])('contrato do agrupamento, árvore=%s, toda sequência=%s', (merge, everyRun) => {
  it.each(['nada', 'busca', 'tudo'] as const)('preserva cada prefixo com preferência %s', (pref) => {
    const events: ChatEvent[] = [
      message('a'), { id: 'thought', kind: 'thinking', text: 'reason' }, tool('load', 'ToolSearch'),
      tool('search', 'WebSearch'), { id: 'update', kind: 'thinking', text: 'Publicado.', progress_update: true }, tool('t1'), tool('t2'), tool('t3'),
      tool('agent', 'Agent'), tool('html', 'mcp__hangar__html_render'), tool('read', 'Read'),
      tool('toolu_run', 'mcp__hangar-computer-control__act'), result('toolu_run'), tool('glob', 'Glob'), pageResult('html'), message('b'), tool('after'), result('t2', 'failed', true),
    ];
    let state: ConversationProjection | null = null;
    for (let n = 1; n <= events.length; n++) {
      const prefix = events.slice(0, n);
      state = projectConversation(state, input(prefix, { merge, pref, everyRun }));
      const results = new Map(prefix.filter((ev) => ev.kind === 'tool_result').map((ev) => [ev.tool_use_id, ev]));
      const expected = foldConversation(agruparConversa(prefix, { entraNoPensamento: (name) => entraNoPensamento(pref, name), groupMin: everyRun ? 1 : 3 }), merge,
        (ev) => { const r = results.get(ev.tool_use_id); return r && !r.is_error ? htmlPageFromResult(ev.tool_name, r.result) : null; });
      expect(plainRows(state.data), `prefix=${n}`).toEqual(expected);
      for (const row of state.data) if (row.type === 'fold') expect(summaryTitle(row.summary!)).toBe(summaryTitle(appendFoldSummary(undefined, row.parts, row.resultOf!)));
    }
  });
});

const summary = (id: string, ran = 3): ChatEvent => ({ id, kind: 'work', work: {
  to: `${id}-end`, thoughts: 0, read: 0, searched: 0, edited: 0, created: 0, ran, other: 0, failures: 0, memories: 0 } });

it('o trecho resumido da página antiga se junta às chamadas seguintes e a cauda continua crescendo', () => {
  const old = [message('a'), summary('w'), tool('t1')];
  const first = projectConversation(null, input(old));
  expect(first.data.map((row) => row.id)).toEqual(['a', 'f-w-w']);
  const next = projectConversation(first, input([...old, tool('t2'), message('b')]));
  expect(next.data.map((row) => row.id)).toEqual(['a', 'f-w-w', 'b']);
  const fold = next.data[1];
  expect(fold.type === 'fold' && fold.summary?.counts[4]).toBe(5);
  // Fora da Árvore o resumo é uma linha própria, antes das chamadas recentes.
  expect(projectConversation(null, input(old, { merge: false })).data.map((row) => row.type)).toEqual(['event', 'fold', 'fold']);
});

it.each([true, false])('a página antiga inteira que emenda no trecho do começo não troca a chave dele, Árvore=%s', (merge) => {
  const run = [tool('t1'), tool('t2'), tool('t3')];
  const opened = projectConversation(null, input(run, { merge }));
  const id = opened.data[0].id;
  const joined = projectConversation(opened, input([message('a'), tool('t0'), ...run], { merge, eventsRevision: 1 }));
  expect(joined.data.map((row) => row.id)).toEqual(['a', id]);
  expect(joined.data[1].type === 'fold' && joined.data[1].parts.map((part) => part.id)).toEqual(['t0', 't1', 't2', 't3']);
  // Ela fica com o trecho crescendo e com outra troca no meio da lista.
  const grown = projectConversation(joined, input([message('a'), tool('t0'), ...run, tool('t4')], { merge, eventsRevision: 1 }));
  const replaced = projectConversation(grown, input([message('b'), message('a'), tool('t0'), ...run, tool('t4')], { merge, eventsRevision: 2 }));
  expect(replaced.data.map((row) => row.id)).toEqual(['b', 'a', id]);
});

it('a página que termina dentro do trecho que herdou a chave não o troca de chave', () => {
  const run = [tool('t1'), tool('t2'), tool('t3'), tool('html', 'mcp__hangar__html_render'), tool('t4')];
  const opened = projectConversation(null, input(run));
  const older = [message('a'), tool('t0'), ...run];
  const joined = projectConversation(opened, input(older, { eventsRevision: 1 }));
  const cut = projectConversation(joined, input([...older, pageResult('html')], { eventsRevision: 1 }));
  expect(cut.data.map((row) => row.type)).toEqual(['event', 'fold', 'page', 'fold']);
  expect(cut.data[1].id).toBe(opened.data[0].id);
  expect(new Set(cut.data.map((row) => row.id)).size).toBe(4);
});

it.each([true, false])('fora da Árvore as chamadas recentes não dividem a linha com o resumo, toda sequência=%s', (everyRun) => {
  const run = [tool('t1'), tool('t2'), tool('t3')];
  const opened = projectConversation(null, input(run, { merge: false, everyRun }));
  const joined = projectConversation(opened, input([summary('w'), ...run], { merge: false, everyRun, eventsRevision: 1 }));
  expect(joined.data.map((row) => row.type === 'fold' && row.parts.map((part) => part.id))).toEqual([['w'], ['t1', 't2', 't3']]);
  expect(joined.data[1].id).toBe(opened.data[0].id);
});

it('com as ferramentas escondidas sobra a conversa e o que ela desenha por conta própria', () => {
  const events: ChatEvent[] = [
    message('a'), summary('w'), { id: 'thought', kind: 'thinking', text: 'x' }, tool('t1'), result('t1'),
    { id: 'update', kind: 'thinking', text: 'Publicado.', progress_update: true }, tool('agent', 'Agent'),
    tool('html', 'mcp__hangar__html_render'), pageResult('html'), tool('file', 'SendUserFile', { files: ['/a.png'] }),
    tool('child', 'mcp__hangar__new_session', { nome: 'x', subagent: true }), tool('task', 'TaskCreate', { subject: 'x' }),
    tool('question', 'AskUserQuestion'), tool('plan', 'ExitPlanMode'),
  ];
  const kept = (tasks: boolean) => toolFilter(tasks)(events, 0).filter((ev) => ev.kind !== 'tool_result').map((ev) => ev.id);
  expect(kept(false)).toEqual(['a', 'update', 'agent', 'html', 'file', 'child', 'question', 'plan']);
  expect(kept(true)).toEqual(['a', 'update', 'agent', 'html', 'file', 'child', 'task', 'question', 'plan']);
});

it('tira a resposta interna lendo só a cauda e relê tudo quando o meio muda', () => {
  const internal: ChatEvent = { id: 'internal', kind: 'assistant_msg', text: '[coord-interno] conferido' };
  const filter = internalReplyFilter();
  const first = [message('a')];
  expect(filter(first, 0)).toBe(first);
  const second = [...first, internal];
  expect(filter(second, 0)).toEqual(first);
  expect(filter([...second, message('b')], 0).map((ev) => ev.id)).toEqual(['a', 'b']);
  expect(filter([message('older'), ...second], 1).map((ev) => ev.id)).toEqual(['older', 'a']);
});

describe('subagentes lançados juntos', () => {
  const agents = [tool('a1', 'Agent'), tool('a2', 'Agent'), result('a1')];
  const shape = (state: ConversationProjection) => state.data.map((row) => (row.type === 'agents' ? row.parts.map((ev) => ev.id) : row.id));

  it.each([true, false])('esperam inteiros fora da conversa e entram numa linha só quando o último termina, árvore=%s', (merge) => {
    const events = [tool('t'), ...agents];
    const live = projectConversation(null, input(events, { merge, running: new Set(['a2']) }));
    expect(shape(live)).toEqual(['f-t']);
    expect(live.held.map((call) => call.id)).toEqual(['a1', 'a2']);

    const done = projectConversation(live, input([...events, result('a2')], { merge }));
    expect(shape(done)).toEqual(['f-t', ['a1', 'a2']]);
    expect(done.held).toEqual([]);
    const next = projectConversation(done, input([...events, result('a2'), message('fim')], { merge }));
    expect(next.data[1]).toBe(done.data[1]);
    expect(shape(next)).toEqual(['f-t', ['a1', 'a2'], 'fim']);
  });

  it('um que chega depois entra no lote, e o que aparece entre dois os separa', () => {
    const before = projectConversation(null, input(agents));
    expect(shape(projectConversation(before, input([...agents, tool('a3', 'Agent')])))).toEqual([['a1', 'a2', 'a3']]);
    expect(shape(projectConversation(before, input([...agents, message('m'), tool('a3', 'Agent')])))).toEqual([['a1', 'a2'], 'm', 'f-a3']);
  });

  it('o lote fica junto depois de um pensamento que absorve tudo e numa conversa com chave repetida', () => {
    const thought: ChatEvent = { id: 'p', kind: 'thinking', text: 'reason' };
    expect(shape(projectConversation(null, input([thought, ...agents], { pref: 'tudo' })))).toEqual(['f-p-p', ['a1', 'a2']]);
    const repeated = [message('same'), ...agents, message('same')];
    const state = projectConversation(null, input(repeated));
    expect(shape(state)).toEqual(['same', ['a1', 'a2'], 'same#2']);
    const live = projectConversation(null, input(repeated, { running: new Set(['a2']) }));
    expect(shape(live)).toEqual(['same', 'same#2']);
    expect(live.held.map((call) => call.id)).toEqual(['a1', 'a2']);
    expect(shape(projectConversation(state, input([...repeated, message('same')])))).toEqual(['same', ['a1', 'a2'], 'same#2', 'same#3']);
  });

  it('sozinho, o subagente continua com a linha dele', () => {
    expect(shape(projectConversation(null, input([tool('a1', 'Agent'), result('a1')])))).toEqual(['f-a1']);
  });
});

describe('subagentes com sessão própria', () => {
  const opens = (id: string) => tool(id, 'mcp__hangar__new_session', { nome: id, subagent: true });
  const opened = (id: string, name = id) => result(id, JSON.stringify({ name }));
  const shape = (state: ConversationProjection) => state.data.map((row) =>
    (row.type === 'agents' ? { calls: row.calls?.map((call) => [call.name, call.opened]) } : row.id));

  it('a sequência de chamadas vira um cartão desde a primeira, e a volta troca o nome sem perder o lugar', () => {
    let state = projectConversation(null, input([message('m'), opens('s1')]));
    expect(shape(state)).toEqual(['m', { calls: [['s1', false]] }]);
    const id = state.data[1].id;
    state = projectConversation(state, input([message('m'), opens('s1'), opened('s1', 's1-2'), opens('s2')]));
    expect(shape(state)).toEqual(['m', { calls: [['s1-2', true], ['s2', false]] }]);
    expect(state.data[1].id).toBe(id);
    const next = projectConversation(state, input([message('m'), opens('s1'), opened('s1', 's1-2'), opens('s2'), message('fim')]));
    expect(next.data[1]).toBe(state.data[1]);
  });

  it('o aberto pelo comando do hangar-send tem o mesmo cartão, também quando chega na cauda', () => {
    const shell = tool('sh', 'Bash', { command: 'hangar-send --new furos /tmp --como-subagente' });
    const before = projectConversation(null, input([opens('s1')]));
    const asked = projectConversation(before, input([opens('s1'), shell]));
    expect(shape(asked)).toEqual([{ calls: [['s1', false], ['furos', false]] }]);
    const answered = projectConversation(asked, input([opens('s1'), shell, result('sh', 'sessão criada: furos-2 (/tmp)')]));
    expect(shape(answered)).toEqual([{ calls: [['s1', false], ['furos-2', true]] }]);
    // Recusada sem erro no comando: volta a ser uma chamada comum.
    const refused = projectConversation(asked, input([opens('s1'), shell, result('sh', 'recusada')]));
    expect(shape(refused)).toEqual([{ calls: [['s1', false]] }, 'f-sh']);
  });

  it('o nome reusado mais adiante refaz o cartão de antes', () => {
    const events = [opens('s1'), opened('s1'), message('m')];
    const before = projectConversation(null, input(events));
    const again = projectConversation(before, input([...events, tool('s2', 'mcp__hangar__new_session', { nome: 's1', subagent: true })]));
    expect(again.data.flatMap((row) => (row.type === 'agents' ? row.calls?.map((call) => call.later) : []))).toEqual([1, 0]);
  });

  it('não se mistura com os do próprio agente; filha comum e chamada recusada seguem no grupo comum', () => {
    const events = [opens('s1'), opened('s1'), tool('a1', 'Agent'), tool('a2', 'Agent'), result('a1'), result('a2'),
      message('m'), tool('child', 'mcp__hangar__new_session', { nome: 'filha' }), message('n'), opens('s2')];
    const state = projectConversation(null, input(events));
    expect(shape(state)).toEqual([{ calls: [['s1', true]] }, { calls: undefined }, 'm', 'f-child', 'n', { calls: [['s2', false]] }]);
    expect(shape(projectConversation(state, input([...events, result('s2', 'recusada', true)]))).at(-1)).toBe('f-s2');
  });
});

it('a frase de andamento do Claude fica aberta, fora do trecho recolhido', () => {
  const events: ChatEvent[] = [
    { id: 'thought', kind: 'thinking', text: 'reason' }, { id: 'update', kind: 'thinking', text: 'Publicado.', progress_update: true }, tool('one'),
  ];
  const rows = projectConversation(null, input(events)).data;
  expect(rows.map((row) => row.type === 'fold' ? row.parts.map((p) => p.id) : row.id)).toEqual([['thought'], 'update', ['one']]);
});

it('Claude Desktop agrupa sequência de uma chamada e o Agent corta o grupo', () => {
  const events = [message('a'), tool('one'), message('b'), tool('t1'), tool('agent', 'Agent'), tool('t2'), tool('t3')];
  const rows = projectConversation(null, input(events, { merge: false, everyRun: true })).data;
  expect(rows.map((row) => row.type === 'fold' ? row.parts.map((p) => p.id) : row.id)).toEqual([
    'a', ['one'], 'b', ['t1'], ['agent'], ['t2', 't3'],
  ]);
  expect(projectConversation(null, input(events, { merge: false })).config)
    .not.toBe(projectConversation(null, input(events, { merge: false, everyRun: true })).config);
});

it('chaves duplicadas continuam únicas inclusive quando um sufixo existe no transcript', () => {
  const events = [message('same'), message('same'), message('same#2')];
  const state = projectConversation(null, input(events));
  expect(state.data.map((row) => row.id)).toEqual(['same', 'same#3', 'same#2']);
  const appended = projectConversation(state, input([...events, message('tail')]));
  expect(appended.data.map((row) => row.id)).toEqual(['same', 'same#3', 'same#2', 'tail']);
});

it('reativar tarefas recompõe a lista e oculta as chamadas sem novos eventos', () => {
  const events = [tool('create', 'TaskCreate', { subject: 'Fix chat' }), result('create', 'Task #1 created successfully: Fix chat')];
  const before = projectConversation(null, input(events, { tasksEnabled: false }));
  expect(before.tasks).toEqual([]);
  expect(before.data.map((row) => row.type)).toEqual(['fold']);

  const after = projectConversation(before, input(events, { tasksEnabled: true }));
  expect(after.data.map((row) => row.type)).toEqual(['tasks']);
  expect(after.data[0]).toMatchObject({ type: 'tasks', tasks: [{ id: '1', subject: 'Fix chat', status: 'pending' }] });
  expect(before.tasks).toEqual([]);
});

it('TodoWrite com passos abertos fica no fim abaixo de ações e páginas e assenta quando tudo conclui', () => {
  const todo = (id: string, todos: { content: string; status: string }[]) => tool(id, 'TodoWrite', { todos });
  const events = [
    message('m1'),
    todo('td1', [{ content: 'Passo 1', status: 'completed' }, { content: 'Passo 2', status: 'in_progress' }]),
    result('td1'),
    tool('b1', 'Read'), result('b1'),
    message('m2'),
    tool('b2', 'Read'), result('b2'),
    tool('b3', 'Bash'), result('b3'),
  ];
  const open = projectConversation(null, input(events, { tasksEnabled: true, everyRun: true }));
  expect(open.data.map((row) => row.type)).toEqual(['event', 'fold', 'event', 'fold', 'tasks']);

  const done = projectConversation(open, input([
    ...events,
    todo('td2', [{ content: 'Passo 1', status: 'completed' }, { content: 'Passo 2', status: 'completed' }]),
    result('td2'),
    message('fim'),
  ], { tasksEnabled: true, everyRun: true }));
  expect(done.data.map((row) => row.type)).toEqual(['event', 'fold', 'event', 'fold', 'tasks', 'event']);

  // Página publicada no fim da conversa também aparece acima da lista de tarefas em aberto.
  const withPage = projectConversation(null, input([
    message('m1'),
    todo('td1', [{ content: 'Passo 1', status: 'in_progress' }]),
    result('td1'),
    tool('html', 'mcp__hangar__html_render'),
    pageResult('html'),
  ], { tasksEnabled: true, pagesEnabled: true }));
  expect(withPage.data.map((row) => row.type)).toEqual(['event', 'page', 'tasks']);
});

it('resultado tardio atualiza todas as ocorrências da mesma chamada sem tocar vizinhas', () => {
  const first = { ...tool('first'), tool_use_id: 'shared' };
  const second = { ...tool('second'), tool_use_id: 'shared' };
  const events = [first, message('separator'), second, message('end')];
  const before = projectConversation(null, input(events));
  const after = projectConversation(before, input([...events, result('shared', 'failed', true)]));
  expect(after.data.filter((r) => r.type === 'fold').map((r) => r.summary?.failures)).toEqual([1, 1]);
  expect(after.data[1]).toBe(before.data[1]);
  expect(after.data[3]).toBe(before.data[3]);
  expect(before.data.filter((r) => r.type === 'fold').map((r) => r.summary?.failures)).toEqual([0, 0]);
});

it.each([false, true])('promoção em lote conta o erro da segunda uma vez, resultado da terceira=%s', (thirdResolved) => {
  const events = [tool('first'), tool('second')];
  const before = projectConversation(null, input(events, { merge: false }));
  const third = tool('third');
  const after = projectConversation(before, input([
    ...events, third, result('second', 'failed', true), ...(thirdResolved ? [result('third')] : []),
  ], { merge: false }));

  expect(after.data).toHaveLength(1);
  expect(after.data[0]).toMatchObject({ type: 'fold', summary: {
    lines: [...events, third], counts: [0, 0, 0, 0, 3, 0], calls: 3, thoughts: 0, failures: 1,
  } });
  expect(after.data[0].summary?.live).toEqual(new Set(thirdResolved ? [events[0]] : [events[0], third]));
  expect(before.data.map((row) => row.summary?.failures)).toEqual([0, 0]);
  expect(before.data.map((row) => [...row.summary!.live])).toEqual([[events[0]], [events[1]]]);
});

it.each([true, false])('lote frio de 400 ferramentas mantém trabalho linear, árvore=%s', (merge) => {
  const events = Array.from({ length: 400 }, (_, i) => tool(`t${i}`));
  const original = structuredClone(events);
  for (const ev of events) { Object.freeze(ev.tool_input); Object.freeze(ev); }
  Object.freeze(events);
  const options = input(events, { merge });
  const arrayIterator = Array.prototype[Symbol.iterator];
  const slice = Array.prototype.slice;
  const setIterator = Set.prototype[Symbol.iterator];
  const work = { array: 0, slice: 0, set: 0 };
  let state: ConversationProjection;
  try {
    Array.prototype[Symbol.iterator] = function* () {
      for (const value of arrayIterator.call(this)) { work.array++; yield value; }
      return undefined;
    };
    Array.prototype.slice = function (start?: number, end?: number) {
      const copied = slice.call(this, start, end);
      work.slice += copied.length;
      return copied;
    };
    Set.prototype[Symbol.iterator] = function* () {
      for (const value of setIterator.call(this)) { work.set++; yield value; }
      return undefined;
    };
    state = projectConversation(null, options);
  } finally {
    Array.prototype[Symbol.iterator] = arrayIterator;
    Array.prototype.slice = slice;
    Set.prototype[Symbol.iterator] = setIterator;
  }
  const total = work.array + work.slice + work.set;
  process.stdout.write(`lote frio árvore=${merge}: ${JSON.stringify({ ...work, total })}\n`);
  expect(state.data.map((row) => row.id)).toEqual(['f-g-t0']);
  const row = state.data[0];
  if (row.type !== 'fold') throw new Error('expected fold');
  const ids = Array.from({ length: 400 }, (_, i) => `t${i}`);
  expect(row.parts.map((ev) => ev.id)).toEqual(ids);
  expect(row.parts.every((ev, i) => ev === events[i])).toBe(true);
  expect(row.summary).toMatchObject({ calls: 400, thoughts: 0, failures: 0, counts: [0, 0, 0, 0, 400, 0] });
  expect(row.summary!.lines.map((ev) => ev.id)).toEqual(ids);
  expect([...row.summary!.live].map((ev) => ev.id)).toEqual(ids);
  expect(events).toEqual(original);
  expect(total, JSON.stringify(work)).toBeLessThanOrEqual(events.length * 12);
});

it.each([true, false])('lote appended preserva snapshots na promoção e no resultado tardio, árvore=%s', (merge) => {
  const calls = Array.from({ length: 400 }, (_, i) => tool(`t${i}`));
  for (const ev of calls) { Object.freeze(ev.tool_input); Object.freeze(ev); }
  const events = [message('start'), ...calls.slice(0, 2)];
  Object.freeze(events[0]);
  Object.freeze(events);
  const capture = (state: ConversationProjection) => state.rows.map((row) => {
    const { resultOf: _resultOf, ...plain } = row;
    return structuredClone(plain);
  });
  const before = projectConversation(null, input(events, { merge }));
  const originalRows = before.rows.slice();
  const original = capture(before);
  expect(before.data.map((row) => row.id)).toEqual(merge ? ['start', 'f-t0'] : ['start', 'f-t0', 'f-t1']);

  const appended = [...events, ...calls.slice(2)];
  const grown = projectConversation(before, input(appended, { merge }));
  const grownRows = grown.rows.slice();
  const grownSnapshot = capture(grown);
  expect(grown.data.map((row) => row.id)).toEqual(['start', 'f-g-t0']);
  const row = grown.data[1];
  if (row.type !== 'fold') throw new Error('expected fold');
  expect(row.parts).toEqual(calls);
  expect(row.summary).toMatchObject({ lines: calls, calls: 400, thoughts: 0, failures: 0, counts: [0, 0, 0, 0, 400, 0] });
  expect([...row.summary!.live]).toEqual(calls);
  expect(grown.data[0]).toBe(before.data[0]);

  const tail = tool('tail');
  const failed = result('t1', 'failed', true);
  const after = projectConversation(grown, input([...appended, tail, failed], { merge }));
  expect(after.data.map((row) => row.id)).toEqual(['start', 'f-g-t0']);
  const finalRow = after.data[1];
  if (finalRow.type !== 'fold') throw new Error('expected fold');
  expect(finalRow.parts).toEqual([...calls, tail]);
  expect(finalRow.summary).toMatchObject({ lines: [...calls, tail], calls: 401, thoughts: 0, failures: 1, counts: [0, 0, 0, 0, 401, 0] });
  expect([...finalRow.summary!.live].map((ev) => ev.id)).toEqual(['t0', ...Array.from({ length: 398 }, (_, i) => `t${i + 2}`), 'tail']);
  expect(finalRow.resultOf!(calls[1])).toBe(failed);
  expect(row.resultOf!(calls[1])).toBeNull();
  expect(after.data[0]).toBe(before.data[0]);
  expect(capture(before)).toEqual(original);
  expect(capture(grown)).toEqual(grownSnapshot);
  expect(before.rows.every((r, i) => r === originalRows[i])).toBe(true);
  expect(grown.rows.every((r, i) => r === grownRows[i])).toBe(true);
  expect(before.results.size).toBe(0);
  expect(grown.results.size).toBe(0);
  expect(events).toEqual([message('start'), calls[0], calls[1]]);
  expect(appended).toEqual([message('start'), ...calls]);
});

it('resumo de 5000 ferramentas e 200 resultados tardios não relê o trecho fechado', () => {
  let reads = 0;
  const counted = (ev: ChatEvent) => new Proxy(ev, { get(target, key, receiver) {
    if (typeof key === 'string') reads++;
    return Reflect.get(target, key, receiver);
  } });
  let events = Array.from({ length: 5000 }, (_, i) => counted(tool(`t${i}`)));
  let state = projectConversation(null, input(events));
  const before = state;
  reads = 0;
  for (let i = 0; i < 200; i++) {
    events = [...events, counted(result(`t${i}`, 'failed', true))];
    state = projectConversation(state, input(events));
  }
  const deltaReads = reads;
  const summary = (state.data[0] as { summary?: { calls: number; failures: number; live: Set<ChatEvent>; lines: ChatEvent[] } }).summary;
  expect(summary?.calls).toBe(5000);
  expect(summary?.failures).toBe(200);
  expect(summary?.live.size).toBe(4800);
  expect(summary?.lines).toHaveLength(5000);
  expect((before.data[0] as { summary?: { failures: number } }).summary?.failures).toBe(0);
  expect(before.results.size).toBe(0);
  expect(deltaReads).toBeLessThan(200 * 100);
});

describe('cartão de antes e depois no fim do turno', () => {
  const ask = (id: string, ts: number): ChatEvent => ({ id, kind: 'user_msg', text: id, ts });
  const reply = (id: string): ChatEvent => ({ id, kind: 'assistant_msg', text: id });
  const visual = (id: string, created_at: number): VisualPair => parseVisualPair({
    id, url: 'http://localhost:5173/x', source: 'auto', created_at, width: 1280, height: 800, before_bytes: 1, after_bytes: 1,
    changed: 0.1, regions: [], masks: [],
  })!;
  const ids = (rows: ReturnType<typeof placeVisualRows>) => rows.map((row) => (row.type === 'visual' ? `[${row.pairs.map((p) => p.id).join(',')}]` : row.id));

  it('vai depois da última fala do agente do turno do print, e o turno sem fala manda para o fim', () => {
    const events = [ask('u1', 100), reply('a1'), tool('t1'), reply('a2'), ask('u2', 200), tool('t2')];
    const rows = projectConversation(null, input(events)).data;
    const placed = placeVisualRows(rows, [visual('p2', 205_000), visual('p1', 150_000), visual('p0', 110_000)]);
    expect(ids(placed)).toEqual(['u1', 'a1', 'f-t1', 'a2', '[p0,p1]', 'u2', 'f-t2', '[p2]']);
  });

  it('par de antes da primeira mensagem carregada fica fora; sem pares a lista é a mesma', () => {
    const rows = projectConversation(null, input([ask('u1', 100), reply('a1')])).data;
    expect(ids(placeVisualRows(rows, [visual('old', 50_000)]))).toEqual(['u1', 'a1']);
    expect(placeVisualRows(rows, [])).toBe(rows);
  });

  it('turno antigo sem fala do agente fecha o próprio trecho, antes da mensagem seguinte', () => {
    const rows = projectConversation(null, input([ask('u1', 100), tool('t1'), ask('u2', 200), reply('a2')])).data;
    expect(ids(placeVisualRows(rows, [visual('p1', 120_000)]))).toEqual(['u1', 'f-t1', '[p1]', 'u2', 'a2']);
  });

  it('mensagem sem hora: o turno começa na primeira fala datada dele', () => {
    const plain = (id: string): ChatEvent => ({ id, kind: 'user_msg', text: id });
    const said = (id: string, ts: number): ChatEvent => ({ id, kind: 'assistant_msg', text: id, ts });
    const rows = projectConversation(null, input([plain('u1'), said('a1', 100), plain('u2'), said('a2', 200), plain('u3')])).data;
    expect(ids(placeVisualRows(rows, [visual('p1', 150_000), visual('p2', 250_000)]))).toEqual(['u1', 'a1', '[p1]', 'u2', 'a2', '[p2]', 'u3']);
  });

  it('a mesma linha volta quando os pares não mudaram', () => {
    const rows = projectConversation(null, input([ask('u1', 100), reply('a1')])).data;
    const pairs = [visual('p1', 120_000)];
    const first = placeVisualRows(rows, pairs);
    const again = placeVisualRows(rows, pairs, first);
    expect(again.find((r) => r.type === 'visual')).toBe(first.find((r) => r.type === 'visual'));
  });
});
