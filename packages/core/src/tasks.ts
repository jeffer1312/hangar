import * as m from './paraglide/messages';

// Reconstrução da lista de tarefas do agente a partir do transcript.
//
// Diferente do TodoWrite (que manda a lista INTEIRA a cada chamada, usado também pelo `update_steps`
// do Antigravity), o TaskCreate/TaskUpdate do Claude Code é INCREMENTAL:
//
//   tool_use  TaskCreate {"subject": "...", "description": "...", "activeForm": "..."}
//   result    "Task #2 created successfully: <subject>"          <- o id só existe AQUI
//   tool_use  TaskUpdate {"taskId": "2", "status": "in_progress"}
//
// Ou seja: nenhum evento sozinho carrega a lista. Ela é o resultado de dobrar o fluxo na ordem,
// pegando o id no texto do RESULTADO do create e aplicando os updates por cima. Por isso isto é
// uma função pura testável, e não um `$derived` escondido dentro do componente.
import type { ChatEvent } from './types';

export type TaskStatus = 'pending' | 'in_progress' | 'completed' | 'skipped' | 'failed';

export interface Task {
  id: string;
  subject: string;
  description: string;
  /** Forma no gerúndio ("Portando o Task Rows") — o que o agente mostra enquanto trabalha nela. */
  activeForm: string;
  status: TaskStatus;
}

// "Task #2 created successfully: ..." — o id nasce no texto do resultado, não no input.
const ID_NO_RESULTADO = /Task\s+#(\d+)/i;

function comoTexto(v: unknown): string {
  return typeof v === 'string' ? v : '';
}

function parseTaskStatus(raw: string): TaskStatus | null {
  switch (raw) {
    case 'pending':
    case 'in_progress':
    case 'completed':
    case 'skipped':
    case 'failed':
      return raw;
    default:
      return null;
  }
}

/**
 * Dobra os eventos numa lista de tarefas, na ordem em que foram criadas.
 *
 * `resultadoDe` devolve o tool_result de um tool_use (o mesmo mapa que o MessageList já mantém).
 * Um create SEM resultado ainda não tem id — ele entra na lista assim mesmo, com id vazio, porque
 * sumir da tela até o resultado chegar faria a tarefa piscar; ele só não pode receber updates.
 */
export function foldTasks(
  events: ChatEvent[],
  resultadoDe: (toolUseId: string) => ChatEvent | undefined | null,
): Task[] {
  const porId = new Map<string, Task>();
  const semId: Task[] = [];
  let ordem: Task[] = [];

  for (const ev of events) {
    if (ev.kind !== 'tool_use') continue;
    const input = (ev.tool_input ?? {}) as Record<string, unknown>;

    if (ev.tool_name === 'TaskCreate') {
      const res = resultadoDe(ev.tool_use_id ?? '');
      const mm = comoTexto(res?.result).match(ID_NO_RESULTADO);
      const t: Task = {
        id: mm ? mm[1] : '',
        subject: comoTexto(input['subject']) || m.tasks_sem_titulo(),
        description: comoTexto(input['description']),
        activeForm: comoTexto(input['activeForm']),
        status: 'pending',
      };
      ordem.push(t);
      if (t.id) porId.set(t.id, t);
      else semId.push(t);
      continue;
    }

    if (ev.tool_name === 'TaskUpdate') {
      const id = comoTexto(input['taskId']);
      const alvo = porId.get(id);
      if (!alvo) continue;   // update de tarefa de OUTRA sessão/janela: ignora, não inventa linha
      const st = comoTexto(input['status']);
      if (st === 'deleted') {
        porId.delete(id);
        const i = ordem.indexOf(alvo);
        if (i >= 0) ordem.splice(i, 1);
        continue;
      }
      const parsed = parseTaskStatus(st);
      if (parsed) alvo.status = parsed;
      const novoSubject = comoTexto(input['subject']);
      if (novoSubject) alvo.subject = novoSubject;
      const novaDesc = comoTexto(input['description']);
      if (novaDesc) alvo.description = novaDesc;
      const novoActive = comoTexto(input['activeForm']);
      if (novoActive) alvo.activeForm = novoActive;
      continue;
    }

    if (ev.tool_name === 'TodoWrite') {
      let todos: unknown = input['todos'];
      if (typeof todos === 'string') {
        try { todos = JSON.parse(todos); } catch { continue; }
      }
      if (!Array.isArray(todos)) continue;
      porId.clear();
      semId.length = 0;
      const next: Task[] = [];
      const seenSubjects = new Map<string, number>();
      for (const raw of todos) {
        if (!raw || typeof raw !== 'object') continue;
        const item = raw as Record<string, unknown>;
        const st = comoTexto(item['status']);
        if (st === 'deleted') continue;
        const subject = comoTexto(item['content']) || comoTexto(item['subject']) || m.tasks_sem_titulo();
        const occurrence = (seenSubjects.get(subject) ?? 0) + 1;
        seenSubjects.set(subject, occurrence);
        next.push({
          id: occurrence === 1 ? `todo:${subject}` : `todo:${subject}#${occurrence}`,
          subject,
          description: comoTexto(item['description']),
          activeForm: comoTexto(item['activeForm']),
          status: parseTaskStatus(st) ?? 'pending',
        });
      }
      ordem = next;
    }
  }

  void semId;   // mantidos em `ordem`; a lista separada existe só pra deixar a intenção explícita
  return ordem;
}

/** Contagem pro cabeçalho ("2/5"): concluídas e puladas saem dos passos restantes. */
export function contarTasks(tasks: readonly Task[]): { feitas: number; total: number } {
  return {
    feitas: tasks.filter((t) => t.status === 'completed' || t.status === 'skipped').length,
    total: tasks.length,
  };
}

/** Ainda há ao menos um passo em aberto (nem concluído nem pulado). */
export function hasOpenTasks(tasks: readonly Task[]): boolean {
  return tasks.some((t) => t.status !== 'completed' && t.status !== 'skipped');
}

/** Quantas colunas de passos cabem na largura útil do chat sem espremer os títulos. */
export function taskColumns(availableWidth: number, count: number): number {
  if (count <= 1 || availableWidth < 560) return 1;
  if (count === 2 || availableWidth < 880) return 2;
  return 3;
}
