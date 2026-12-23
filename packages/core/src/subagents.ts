// Subagente: filha ligada fora da lista de sessões, vista de dentro da conversa de quem a abriu.
import { isFallenSession } from './api';
import { waitsForUser } from './format';
import { hangarToolName } from './toolSheet';
import type { ChatEvent, SessionInfo } from './types';

/** Fora de toda lista de sessões. Sem pai ela volta: o servidor só manda `subagent` com `linked_by`. */
export function isSubagent(row: Pick<SessionInfo, 'subagent' | 'linked_by'>): boolean {
  return row.subagent === true && !!row.linked_by;
}

export interface SubagentCall {
  /** `id` do evento da chamada: o lugar da linha na conversa. */
  eventId: string;
  name: string;
  provider: string | null;
  model: string | null;
  account: string | null;
  ts: number | null;
  /** A chamada já voltou: sem linha na lista, o subagente fechou; antes disso, ainda abre. */
  opened: boolean;
  /** Quantas chamadas depois desta abriram com o mesmo nome. */
  later: number;
}

const text = (value: unknown): string | null => (typeof value === 'string' && value.trim() ? value.trim() : null);

interface SubagentAsk {
  wanted: Pick<SubagentCall, 'name' | 'provider' | 'model' | 'account'>;
  /** O nome com que a sessão de fato abriu, que pode não ser o pedido; null quando a resposta não diz que ela abriu. */
  openedName: (answer: string) => string | null;
}

function jsonName(answer: string): string | null {
  const found = /"name"\s*:\s*"((?:[^"\\]|\\.)*)"/.exec(answer);
  if (!found) return null;
  try { return text(JSON.parse(`"${found[1]}"`)); } catch { return null; }
}

/** Os comandos de uma linha de shell, cada um em palavras já sem as aspas. */
function shellCommands(line: string): string[][] {
  const commands: string[][] = [[]];
  // Separador, comentário ou palavra, que junta pedaços entre aspas, escapes e caracteres soltos.
  const tokens = line.replace(/\\\r?\n/g, '').matchAll(/&&|\|\|?|[;\n()]|#[^\n]*|(?:'[^']*'?|"(?:\\[^]|[^"\\])*"?|\\[^]|&(?!&)|[^\s;|&()'"\\])+/g);
  for (const [token] of tokens) {
    if (/^(?:&&|\|\|?|[;\n()])$/.test(token)) commands.push([]);
    else if (token[0] !== '#') {
      commands[commands.length - 1].push(token.replace(/'([^']*)'?|"((?:\\[^]|[^"\\])*)"?|\\([^])/g,
        (_, plain?: string, quoted?: string, char?: string) => plain ?? quoted?.replace(/\\(["\\$`])/g, '$1') ?? char ?? ''));
    }
  }
  return commands;
}

// O que vem antes do programa no mesmo comando: variável, palavra do shell e `timeout 900`.
const BEFORE_PROGRAM = /^(?:\w+=|(?:do|then|env|nohup|timeout|\d+[smh]?)$)/;
// O comando foi para o segundo plano: a saída dele chega noutra chamada.
const STILL_RUNNING = ['running in background with ID', 'running with session ID', 'session_id'];

/** O pedido de subagente, pela ferramenta ou pelo `hangar-send --como-subagente`; null em qualquer outra chamada, também
 *  na que só cita o comando. O nativo segue a mesma regra (`linked_request`): mudou aqui, muda lá. */
function subagentAsk(ev: ChatEvent): SubagentAsk | null {
  const input = ev.tool_input;
  if (ev.kind !== 'tool_use' || !input) return null;
  if (hangarToolName(ev.tool_name ?? '') === 'new_session') {
    const name = input.subagent === true ? text(input.nome) : null;
    if (name === null) return null;
    const wanted = { name, provider: text(input.provider), model: text(input.model), account: text(input.conta) ?? text(input.codex_account) };
    return { wanted, openedName: (answer) => jsonName(answer) ?? name };
  }
  const line = text(input.command ?? input.cmd);
  if (!line?.includes('--como-subagente') || !line.includes('hangar-send')) return null;
  const opens = shellCommands(line).flatMap((all) => {
    const words = all.slice(all.findIndex((word) => !BEFORE_PROGRAM.test(word)));
    if (!/(?:^|\/)hangar-send$/.test(words[0] ?? '')) return [];
    const after = (flag: string) => {
      const at = words.indexOf(flag);
      const value = at < 0 ? null : text(words[at + 1]);
      return value?.startsWith('--') ? null : value;
    };
    const name = after('--new');
    const account = after('--conta');
    return name === null ? [] : [{
      subagent: words.includes('--como-subagente'),
      wanted: { name, provider: after('--provider'), model: after('--model'), account: account === 'auto' ? null : account },
    }];
  });
  const at = opens.findIndex((open) => open.subagent);
  if (at < 0) return null;
  const { wanted } = opens[at];
  return { wanted, openedName: (answer) => {
    const created = Array.from(answer.matchAll(/sessão criada: (.+?)(?: \(|$)/gm), (found) => found[1]);
    // O servidor limpa acento e espaço do nome: sem o pedido na saída, vale o lugar dele quando todas abriram.
    return created.find((name) => name === wanted.name) ?? (created.length === opens.length ? created[at] : null);
  } };
}

/** A chamada que pede um subagente, com ou sem resposta. */
export function isSubagentAsk(ev: ChatEvent): boolean {
  return subagentAsk(ev) !== null;
}

/** Os subagentes abertos na conversa, na ordem; a chamada recusada não conta. */
export function subagentCalls(events: readonly ChatEvent[]): SubagentCall[] {
  const asks = events.flatMap((ev) => { const ask = subagentAsk(ev); return ask ? [{ ev, ask }] : []; });
  if (!asks.length) return [];
  const ids = new Set(asks.map(({ ev }) => ev.tool_use_id));
  const results = new Map<string, ChatEvent>();
  for (const ev of events) if (ev.kind === 'tool_result' && ev.tool_use_id && ids.has(ev.tool_use_id)) results.set(ev.tool_use_id, ev);
  const calls = asks.flatMap(({ ev, ask }) => {
    const result = ev.tool_use_id ? results.get(ev.tool_use_id) : undefined;
    if (result?.is_error) return [];
    const answer = (typeof result?.result === 'string' ? result.result : result?.text) ?? '';
    const opened = result ? ask.openedName(answer) : null;
    if (opened === null && result && !STILL_RUNNING.some((mark) => answer.includes(mark))) return [];
    return [{ ...ask.wanted, eventId: ev.id, name: opened ?? ask.wanted.name, ts: ev.ts ?? null, opened: opened !== null }];
  });
  return calls.map((call, i) => ({ ...call, later: calls.slice(i + 1).filter((next) => next.name === call.name && next.eventId !== call.eventId).length }));
}

/** A linha do subagente que a chamada abriu. A sessão que tem o nome hoje é da chamada mais nova; a de antes só acha a que
 *  mudou de nome depois de abrir. */
export function subagentRowOf<T extends Pick<SessionInfo, 'name' | 'opened_as'>>(rows: readonly T[], { name, later }: Pick<SubagentCall, 'name' | 'later'>): T | undefined {
  return [...rows.filter((row) => row.name === name && !row.opened_as), ...rows.filter((row) => row.opened_as === name)][later];
}

export type SubagentPhase = 'opening' | 'waiting' | 'working' | 'done' | 'failed' | 'closed' | 'unknown';

// A chamada que nunca voltou não fica abrindo para sempre; a que voltou chega à lista pouco depois.
const OPENS_WITHIN_S = 180;
const LISTED_WITHIN_S = 20;
// A sessão aparece parada na lista antes de receber o pedido.
const STARTS_WITHIN_S = 120;

// Só o que cortou o trabalho: aviso da lista ou de configuração não é "parou com erro".
const STOPPED_BY = new Set(['headless_turno_erro', 'headless_processo_caiu', 'headless_caiu', 'headless_nao_subiu', 'headless_sem_login', 'runtime_falhou',
  'codex_turno_cortado', 'codex_abertura_falhou', 'codex_headless_nao_subiu', 'codex_conversa_nao_abriu', 'codex_sem_conexao', 'codex_sem_login', 'codex_limite_uso']);

/** Em que pé está o subagente. `listed`: a lista da máquina já chegou; `now` em segundos. O nativo segue a mesma regra
 *  (`linked_subagents.rs`): mudou aqui, muda lá. */
export function subagentPhase(
  call: Pick<SubagentCall, 'ts' | 'opened'>,
  row: Pick<SessionInfo, 'state' | 'problema' | 'limited' | 'last_reply' | 'pending_questions' | 'awaiting_reply'> | undefined,
  listed: boolean,
  now: number,
): SubagentPhase {
  const age = call.ts === null ? null : now - call.ts;
  if (!row) {
    if (!call.opened) return age === null || age < OPENS_WITHIN_S ? 'opening' : 'unknown';
    if (age !== null && age < LISTED_WITHIN_S) return 'opening';
    return listed ? 'closed' : 'unknown';
  }
  if (isFallenSession(row)) return 'failed';
  if (row.state === 'dead') return 'closed';
  if (waitsForUser(row)) return 'waiting';
  if (row.state === 'working') return 'working';
  if (row.limited || STOPPED_BY.has(row.problema ?? '')) return 'failed';
  return row.last_reply?.trim() || age === null || age >= STARTS_WITHIN_S ? 'done' : 'opening';
}

/** O que a linha diz do trabalho: a descrição da sessão, senão o nome sem os hífens. */
export function subagentTitle(name: string, row?: Pick<SessionInfo, 'description' | 'description_suggestion'> | null): string {
  const said = row?.description?.trim() || row?.description_suggestion?.trim();
  if (said) return said;
  const words = name.replace(/[-_]+/g, ' ').trim();
  return words ? words[0].toUpperCase() + words.slice(1) : name;
}

// A linha que o servidor põe no começo do primeiro pedido (`crates/hangar-delegation/src/guidance.rs`).
const CHILD_LINE = /^Você é filha ligada de '[^]*?': sua resposta final volta sozinha ao pai;[^]*?que chega ao pai\.(?: Turno que só registra espera [^]*?a entrega vai sem o marcador\.)?\s*/;

/** O pedido que abriu a sessão, sem a linha de instruções da filha; null em mensagem que não a traz. */
export function childRequest(message: string): string | null {
  const line = CHILD_LINE.exec(message)?.[0];
  return line ? message.slice(line.length) : null;
}
