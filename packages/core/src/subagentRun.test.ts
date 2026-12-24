import { describe, expect, it } from 'vitest';
import { formatDuration, groupByTitle, subagentRunTitle, subagentRunTitles, subagentSteps } from './subagentRun';
import type { ChatEvent } from './types';

const run = (prompt: string | null, patch: { agentPath?: string; nickname?: string } = {}) => ({ prompt, agentId: 'agent-1', ...patch });

describe('subagentRunTitle', () => {
  it.each([
    ['# Tarefa\n\nConferir o cabeçalho.', 'Conferir o cabeçalho'],
    ['Worktree: /srv/repo/app, branch feat/x, só leitura. Revise o diff.', 'Revise o diff'],
    ['/srv/repo/app: confira a lista', 'confira a lista'],
    ['Rode `npm test` e conte as falhas', 'Rode npm test e conte as falhas'],
    ['/comando com argumento', '/comando com argumento'],
    ['# Só um título', 'Só um título'],
  ])('%j vira %j', (prompt, title) => {
    expect(subagentRunTitle(run(prompt))).toBe(title);
  });

  it('a descrição do lançamento vence o pedido', () => {
    expect(subagentRunTitle({ ...run('Worktree: /srv/repo/app. Revise o diff.'), description: ' Revisar o PR ' })).toBe('Revisar o PR');
  });

  it('o mesmo pedido repartido entre vários leva o id; com descrição, a hora já os distingue', () => {
    const item = (agentId: string, description?: string) => ({ agentId, prompt: 'Resuma o arquivo', description });
    expect([...subagentRunTitles([item('a1'), item('a2')]).values()]).toEqual(['Resuma o arquivo · a1', 'Resuma o arquivo · a2']);
    expect([...subagentRunTitles([item('a1', 'Resumir'), item('a2', 'Resumir'), item('a3')]).values()]).toEqual(['Resumir', 'Resumir', 'Resuma o arquivo']);
  });

  it('sem pedido, vale o nome que o agente deu, e por último o id', () => {
    expect(subagentRunTitle(run(null, { agentPath: '/root/revisar-painel', nickname: 'Ada' }))).toBe('revisar-painel');
    expect(subagentRunTitle(run(null, { nickname: 'Ada' }))).toBe('Ada');
    expect(subagentRunTitle(run('  '))).toBe('agent-1');
  });
});

describe('groupByTitle', () => {
  const group = (titles: string[]) => {
    const { groups, rest } = groupByTitle(titles, (title) => title);
    return { groups: groups.map(({ title, items }) => [title, items.map(({ label }) => label)]), rest };
  };

  it('junta quem repete o começo e deixa cada um com o que o distingue', () => {
    expect(group(['Revisão do diff, ângulo: reuso', 'Conferir a lista', 'Revisão do diff, ângulo: testes']))
      .toEqual({ groups: [['Revisão do diff', ['reuso', 'testes']]], rest: ['Conferir a lista'] });
  });

  it('não faz lote de um só, nem de quem ficou sozinho num começo mais curto', () => {
    expect(group(['Revisão: reuso'])).toEqual({ groups: [], rest: ['Revisão: reuso'] });
    expect(group(['Revisão: core: títulos', 'Revisão: core: etapas', 'Revisão: textos']))
      .toEqual({ groups: [['Revisão: core', ['títulos', 'etapas']]], rest: ['Revisão: textos'] });
  });
});

describe('subagentSteps', () => {
  const events: ChatEvent[] = [
    { id: 'request', kind: 'user_msg', text: 'Conferir a lista' },
    { id: 'thought', kind: 'thinking', text: 'Vou ler o arquivo' },
    { id: 'read', kind: 'tool_use', tool_use_id: 'c1', tool_name: 'Read' },
    { id: 'read-result', kind: 'tool_result', tool_use_id: 'c1', result: 'ok' },
    { id: 'note', kind: 'assistant_msg', text: 'Achei um caso' },
    { id: 'extra', kind: 'user_msg', text: 'Olhe também o rodapé' },
    { id: 'open', kind: 'tool_use', tool_use_id: 'c2', tool_name: 'Bash' },
    { id: 'last', kind: 'assistant_msg', text: ' Tudo certo ' },
  ];
  const shape = (ended: 'finished' | 'failed' | null) => {
    const { steps, reply } = subagentSteps(events, { prompt: 'Conferir a lista', ended });
    return { steps: steps.map(({ id, kind, phase }) => [id, kind, phase]), reply };
  };
  const before = [['thought', 'thought', 'done'], ['read', 'tool', 'done'], ['note', 'speech', 'done'], ['extra', 'message', 'done']];

  it('rodando, a última fala ainda é etapa e a chamada sem resultado está em curso', () => {
    expect(shape(null)).toEqual({ steps: [...before, ['open', 'tool', 'pending'], ['last', 'speech', 'done']], reply: '' });
  });

  it.each([['finished', 'done'], ['failed', 'error']] as const)('parado (%s), a última fala vira resposta e a chamada aberta fica como %s', (ended, phase) => {
    expect(shape(ended)).toEqual({ steps: [...before, ['open', 'tool', phase]], reply: 'Tudo certo' });
  });

  it('interrompido no meio de uma chamada, o que ele disse antes dela não vira resposta', () => {
    const { steps, reply } = subagentSteps(events.slice(0, -1), { prompt: 'Conferir a lista', ended: 'failed' });
    expect(reply).toBe('');
    expect(steps.map((step) => step.id)).toContain('note');
  });

  it('nota da CLI depois da resposta não toma o lugar dela', () => {
    const note: ChatEvent = { id: 'retry', kind: 'assistant_msg', text: '⚙️ A API voltou', notice_meta: { key: 'retry-ok:1' } };
    const { steps, reply } = subagentSteps([...events, note], { prompt: 'Conferir a lista', ended: 'finished' });
    expect(reply).toBe('Tudo certo');
    expect(steps.at(-1)).toMatchObject({ id: 'retry', kind: 'notice' });
  });

  it('o pedido que trouxe imagem continua nas etapas, que é onde ela se abre', () => {
    const { steps } = subagentSteps([{ ...events[0]!, image_count: 1 }], { prompt: 'Conferir a lista', ended: null });
    expect(steps.map((step) => step.id)).toEqual(['request']);
  });
});

it.each([[-5, '0s'], [42.9, '42s'], [102, '1m 42s'], [3900, '1h 05m']])('formatDuration(%d) é %s', (seconds, text) => {
  expect(formatDuration(seconds)).toBe(text);
});
