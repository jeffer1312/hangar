import {
  agentReport, basename, currentTool, familiaTool, firstSentence, isCodexAgentSpawn, rotuloDeComando, toolVerbo, type AgentRun, type ChatEvent, type SubagentRun,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { agentModel } from '../features/activity/agentModel';
import type { OrbActivity } from '../ui/orbFrame';
import { workActivity } from './liveWork';

export type AgentPhase = 'running' | 'waiting' | 'done' | 'failed' | 'unsure';

/** Um subagente como a linha dele mostra; horários em segundos. */
export interface AgentLine {
  id: string;
  task: string;
  kind: string;
  model?: string;
  phase: AgentPhase;
  startedAt: number | null;
  endedAt: number | null;
  /** `null` enquanto a lista de subagentes não trouxe este. */
  calls: number | null;
  /** As últimas ações com o número de cada uma na contagem, que não muda quando chega outra. */
  steps: { n: number; text: string }[];
  ending: string;
  activity: OrbActivity;
  agentId?: string;
}

const STEPS = 3;

const oneLine = (text: string) => text.replace(/\s+/g, ' ').trim();
export const seconds = (iso: string | null | undefined): number | null => {
  const ms = Date.parse(iso ?? '');
  return Number.isFinite(ms) ? ms / 1000 : null;
};

/** O alvo de uma ação como cabe na linha: o nome do arquivo, o comando enxuto ou a descrição do script. */
export function stepTarget(name: string, target: string): string {
  const clean = oneLine(target);
  if (!clean || name === 'REPL') return clean;
  switch (currentTool(name, {}).family) {
    case 'run': return rotuloDeComando(clean);
    case 'read': case 'edit': case 'create': return basename(clean);
    default: return clean;
  }
}

/** Uma ação do subagente em uma linha: verbo e arquivo, o comando enxuto ou a descrição do script. */
export function stepText(name: string, target: string): string {
  const shown = stepTarget(name, target);
  if (!shown) return toolVerbo(name);
  return familiaTool(name) === 'rodou' ? shown : `${toolVerbo(name)} ${shown}`;
}

/** A primeira frase do que o subagente respondeu. Resposta que é só dado (JSON, bloco de código) não vira frase. */
export function endingText(text: string | null | undefined): string {
  const body = (text ?? '').trim();
  if (body.startsWith('{') || body.startsWith('```') || (body.startsWith('[') && !body.includes(']('))) return '';
  const said = body.split('\n').filter((line) => line.trim() && !/^\s*(#|---)/.test(line)).join('\n');
  return firstSentence(said || body, 140);
}

export function agentLine({ id, call, run, sub, running, resultOf }: {
  id: string; call?: ChatEvent; run?: AgentRun; sub?: SubagentRun; running: boolean; resultOf: (id: string) => ChatEvent | undefined;
}): AgentLine {
  const input = (call?.tool_input ?? {}) as Record<string, unknown>;
  const text = (key: string) => (typeof input[key] === 'string' ? oneLine(input[key]) : '');
  const launch = resultOf(id);
  const agentId = sub?.agentId ?? run?.agentId;
  // De fundo e no Codex, o resultado da chamada só confirma o lançamento, e só a falha encerra: o fim chega depois, como
  // `task:<id>` ou pela lista de subagentes.
  const onlyLaunched = !!launch?.bg_agent_id || isCodexAgentSpawn(call?.tool_name ?? '');
  const end = (agentId && resultOf(`task:${agentId}`)) || (onlyLaunched && !launch?.is_error ? undefined : launch);
  const refused = [launch, end].find((result) => result?.is_error);
  // Retomado depois de falhar: o aviso da falha anterior não vale para quem voltou a rodar.
  const failed = !!(running ? launch?.is_error : refused) || sub?.state === 'failed' || !!sub?.failed;
  const phase: AgentPhase = failed ? 'failed'
    : running ? (run?.waiting ? 'waiting' : 'running')
    : end || sub?.state === 'finished' || sub?.finished ? 'done' : 'unsure';
  const recent = sub?.recent ?? [];
  const from = Math.max(0, recent.length - STEPS);
  const said = endingText(sub?.lastText) || (end && end === launch ? endingText(agentReport(end.result)) : '');
  const reason = oneLine((refused?.result ?? '').split('\n').find((line) => line.trim()) ?? '');
  return {
    id,
    task: run?.description || text('description') || text('task_name') || m.atividade_subagente(),
    kind: run?.subagentType || text('subagent_type') || text('agent_type') || (run?.kind === 'workflow' ? m.atividade_workflow() : m.atividade_subagente()),
    model: run ? agentModel(run, sub) : sub?.model,
    phase,
    startedAt: run?.ts ?? call?.ts ?? seconds(sub?.startedAt),
    endedAt: running && !failed ? null : end?.ts ?? seconds(sub?.endedAt),
    calls: sub && !sub.ilegivel ? sub.toolCalls : null,
    steps: recent.slice(from).map((step, i) => ({ n: (sub?.toolCalls ?? 0) - recent.length + from + i, text: stepText(step.name, step.target) })),
    ending: phase === 'done' ? said || m.native_agent_done() : phase === 'failed' ? reason || said || m.formato_tool_falhou() : '',
    activity: recent.length ? workActivity(currentTool(recent[recent.length - 1].name, {}).family, false) : 'think',
    ...(agentId && { agentId }),
  };
}

/** Fim da linha fechada: a ação de agora, a conclusão ou o motivo. */
export function lineSummary(line: AgentLine): string {
  if (line.phase === 'running') return line.steps[line.steps.length - 1]?.text ?? m.native_agent_starting();
  if (line.phase === 'waiting') return m.tool_agente_esperando();
  return line.phase === 'unsure' ? m.native_tool_no_result() : line.ending;
}

/** Quanto levou, do começo do primeiro ao fim do último, e quantas chamadas; o que faltar de algum fica de fora. */
export function groupFacts(lines: readonly AgentLine[]) {
  const starts = lines.flatMap((line) => line.startedAt ?? []);
  const ends = lines.flatMap((line) => line.endedAt ?? []);
  const calls = lines.flatMap((line) => line.calls ?? []);
  const all = (values: number[]) => lines.length > 0 && values.length === lines.length;
  return {
    seconds: all(starts) && all(ends) ? Math.max(0, Math.max(...ends) - Math.min(...starts)) : null,
    calls: all(calls) ? calls.reduce((sum, n) => sum + n, 0) : null,
    done: lines.filter((line) => line.phase === 'done').length,
    failed: lines.filter((line) => line.phase === 'failed').length,
  };
}

/** A linha aberta: a escolhida ou, sem escolha nenhuma (`undefined`), a primeira que falhou. */
export function openLine(chosen: string | null | undefined, lines: readonly AgentLine[]): string | null {
  return chosen === undefined ? lines.find((line) => line.phase === 'failed')?.id ?? null : chosen;
}
