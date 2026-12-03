import { describe, it, expect } from 'vitest';
import { foldTasks, contarTasks, hasOpenTasks, taskColumns, type Task } from './tasks';
import type { ChatEvent } from './types';

// Helpers no shape REAL medido no transcript (ver o cabeçalho de tasks.ts).
let seq = 0;
function create(subject: string, extras: Record<string, unknown> = {}): ChatEvent {
  seq += 1;
  return {
    id: `e${seq}`, kind: 'tool_use', tool_use_id: `tu${seq}`, tool_name: 'TaskCreate',
    tool_input: { subject, description: 'desc de ' + subject, activeForm: 'Fazendo ' + subject, ...extras },
  } as ChatEvent;
}
function update(taskId: string, input: Record<string, unknown>): ChatEvent {
  seq += 1;
  return {
    id: `e${seq}`, kind: 'tool_use', tool_use_id: `tu${seq}`, tool_name: 'TaskUpdate',
    tool_input: { taskId, ...input },
  } as ChatEvent;
}
/** O id da tarefa só existe no TEXTO do resultado do create. */
function resultados(pares: [string, string][]) {
  const m = new Map<string, ChatEvent>();
  for (const [toolUseId, texto] of pares) {
    m.set(toolUseId, { id: 'r', kind: 'tool_result', result: texto } as ChatEvent);
  }
  return (id: string) => m.get(id);
}

describe('foldTasks', () => {
  it('pega o id no texto do resultado, não no input do create', () => {
    const c = create('Portar Task Rows');
    const out = foldTasks([c], resultados([[c.tool_use_id!, 'Task #7 created successfully: Portar Task Rows']]));
    expect(out).toHaveLength(1);
    expect(out[0].id).toBe('7');
    expect(out[0].status).toBe('pending');
    expect(out[0].activeForm).toBe('Fazendo Portar Task Rows');
  });

  it('aplica o update de status por id', () => {
    const c = create('A');
    const evs = [c, update('3', { status: 'in_progress' }), update('3', { status: 'completed' })];
    const out = foldTasks(evs, resultados([[c.tool_use_id!, 'Task #3 created successfully: A']]));
    expect(out[0].status).toBe('completed');
  });

  it('remove a tarefa apagada', () => {
    const c1 = create('fica'); const c2 = create('some');
    const out = foldTasks([c1, c2, update('2', { status: 'deleted' })], resultados([
      [c1.tool_use_id!, 'Task #1 created successfully: fica'],
      [c2.tool_use_id!, 'Task #2 created successfully: some'],
    ]));
    expect(out.map((t: Task) => t.subject)).toEqual(['fica']);
  });

  it('ignora update de id que não existe em vez de inventar linha', () => {
    // Acontece de verdade: outra janela/sessão mexendo na mesma lista.
    const out = foldTasks([update('99', { status: 'completed' })], resultados([]));
    expect(out).toEqual([]);
  });

  it('mantém a tarefa na tela mesmo antes de o resultado chegar (id ainda vazio)', () => {
    // Sumir até o id chegar faria a tarefa piscar na tela a cada criação.
    const c = create('recem criada');
    const out = foldTasks([c], resultados([]));
    expect(out).toHaveLength(1);
    expect(out[0].id).toBe('');
    expect(out[0].status).toBe('pending');
  });

  it('respeita a ordem de criação, não a de atualização', () => {
    const c1 = create('primeira'); const c2 = create('segunda');
    const out = foldTasks([c1, c2, update('2', { status: 'completed' })], resultados([
      [c1.tool_use_id!, 'Task #1 created successfully: primeira'],
      [c2.tool_use_id!, 'Task #2 created successfully: segunda'],
    ]));
    expect(out.map((t: Task) => t.subject)).toEqual(['primeira', 'segunda']);
  });

  it('update pode reescrever o texto da tarefa', () => {
    const c = create('nome velho');
    const out = foldTasks([c, update('1', { subject: 'nome novo' })],
      resultados([[c.tool_use_id!, 'Task #1 created successfully: nome velho']]));
    expect(out[0].subject).toBe('nome novo');
  });

  it('ignora status desconhecido em vez de estourar', () => {
    const c = create('A');
    const out = foldTasks([c, update('1', { status: 'coisa-nova-do-futuro' })],
      resultados([[c.tool_use_id!, 'Task #1 created successfully: A']]));
    expect(out[0].status).toBe('pending');
  });

  it('dobra TodoWrite inteiro (usado pelo update_steps do Antigravity) com skipped e failed', () => {
    const todo = (todos: Record<string, unknown>[]): ChatEvent => ({
      id: 'td1', kind: 'tool_use', tool_use_id: 'tu-td1', tool_name: 'TodoWrite',
      tool_input: { todos },
    } as ChatEvent);
    const out = foldTasks([
      create('antiga'),
      todo([
        { content: 'Ler', status: 'completed' },
        { content: 'Editar', activeForm: 'Editando', status: 'in_progress' },
        { content: 'Pular', status: 'skipped' },
        { content: 'Falhou', status: 'failed' },
      ]),
    ], resultados([]));
    expect(out.map((t) => ({ id: t.id, subject: t.subject, activeForm: t.activeForm, status: t.status }))).toEqual([
      { id: 'todo:1:Ler', subject: 'Ler', activeForm: '', status: 'completed' },
      { id: 'todo:1:Editar', subject: 'Editar', activeForm: 'Editando', status: 'in_progress' },
      { id: 'todo:1:Pular', subject: 'Pular', activeForm: '', status: 'skipped' },
      { id: 'todo:1:Falhou', subject: 'Falhou', activeForm: '', status: 'failed' },
    ]);
    expect(contarTasks(out)).toEqual({ feitas: 2, total: 4 });
    expect(hasOpenTasks(out)).toBe(true);
    expect(hasOpenTasks([
      { id: 'todo:1:A', subject: 'A', description: '', activeForm: '', status: 'completed' },
      { id: 'todo:1:B', subject: 'B', description: '', activeForm: '', status: 'skipped' },
    ])).toBe(false);

    // Transição entre dois TodoWrite (remoção + reordenação) preserva o ID da tarefa sobrevivente
    // e não colide quando há títulos repetidos junto com sufixo `#2`.
    const afterTransition = foldTasks([
      todo([
        { content: 'Ler', status: 'completed' },
        { content: 'Editar', status: 'in_progress' },
      ]),
      todo([
        { content: 'Editar', status: 'in_progress' },
        { content: 'A', status: 'pending' },
        { content: 'A', status: 'pending' },
        { content: 'A#2', status: 'pending' },
      ]),
    ], resultados([]));
    expect(afterTransition.map((t) => t.id)).toEqual(['todo:1:Editar', 'todo:1:A', 'todo:2:A', 'todo:1:A#2']);
    expect(new Set(afterTransition.map((t) => t.id)).size).toBe(afterTransition.length);

    // Aceita `todos` serializado como string JSON (alinhado a activity.ts e ao app nativo).
    const serialized: ChatEvent = {
      id: 'todo-str',
      kind: 'tool_use',
      tool_name: 'TodoWrite',
      tool_use_id: 'todo-str',
      tool_input: { todos: JSON.stringify([{ content: 'Serializado', status: 'in_progress' }]) },
    };
    expect(foldTasks([serialized], resultados([]))).toEqual([
      { id: 'todo:1:Serializado', subject: 'Serializado', description: '', activeForm: '', status: 'in_progress' },
    ]);
  });
});

describe('taskColumns', () => {
  it('escolhe 1, 2 ou 3 colunas conforme a largura disponível e a quantidade de passos', () => {
    expect(taskColumns(360, 9)).toBe(1);
    expect(taskColumns(559, 9)).toBe(1);
    expect(taskColumns(560, 1)).toBe(1);
    expect(taskColumns(560, 2)).toBe(2);
    expect(taskColumns(720, 9)).toBe(2);
    expect(taskColumns(880, 2)).toBe(2);
    expect(taskColumns(880, 9)).toBe(3);
  });
});

describe('contarTasks', () => {
  it('conta só as concluídas', () => {
    const tasks = [
      { id: '1', subject: 'a', description: '', activeForm: '', status: 'completed' },
      { id: '2', subject: 'b', description: '', activeForm: '', status: 'in_progress' },
      { id: '3', subject: 'c', description: '', activeForm: '', status: 'pending' },
    ] as Task[];
    expect(contarTasks(tasks)).toEqual({ feitas: 1, total: 3 });
  });
});
