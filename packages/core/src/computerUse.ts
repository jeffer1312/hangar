import type { EtapaFerramenta } from './api';
import { formatCountdown } from './format';
import type { ChatEvent } from './types';
import { m } from './paraglide/messages';

/** Chamada que grava etapas do Computer Use. O MCP só grava quando o id é do Claude (`toolu_`). */
export function isComputerRun(event: Pick<ChatEvent, 'tool_name' | 'tool_use_id'>): boolean {
  return !!event.tool_use_id?.startsWith('toolu_') && /^mcp__.*hangar-computer-control__(objetivo|act)$/.test(event.tool_name ?? '');
}

/** O pedido e a máquina, como a chamada os mandou. */
export function computerGoal(input: Record<string, unknown> | null | undefined): { goal: string; machine: string } {
  const text = (value: unknown) => (typeof value === 'string' ? value.trim() : '');
  return { goal: text(input?.['texto']) || text(input?.['intencao']), machine: text(input?.['alvo']) };
}

/** Só há desenho próprio quando o servidor separou as etapas; sem isso fica o cartão comum da ferramenta. */
export function hasComputerSteps(steps: readonly EtapaFerramenta[]): boolean {
  return steps.some((s) => s.phase || s.action);
}

/** As etapas feitas e a de agora. Rodando, a última linha é o que acontece neste momento e ainda não conta como feita. */
export function splitComputerSteps(steps: readonly EtapaFerramenta[], running: boolean): { done: EtapaFerramenta[]; now: EtapaFerramenta | null } {
  const now = running ? steps[steps.length - 1] ?? null : null;
  return { done: (now ? steps.slice(0, -1) : steps).filter((s) => s.action), now };
}

// Motivos do `act` que responde "parou" só porque não havia o que fazer: a chamada cumpriu o pedido.
const FULFILLED = ['decidido, sem agir', 'objetivo confirmado', 'leitura da tela, sem ações'];

/** Por que parou antes do fim: `null` quando terminou o pedido, texto vazio quando não disse o motivo. */
export function computerStopReason(result: string, isError: boolean): string | null {
  const firstLine = (text: string) => (text.trim().split('\n')[0] ?? '').trim();
  if (isError) return firstLine(result);
  // Chamada feita dentro de um script chega embrulhada em {"result": "…"}.
  const wrapped = parseObject(result);
  const text = typeof wrapped?.['result'] === 'string' ? wrapped['result'] : result;
  if (text.startsWith('parou:')) return firstLine(text.slice('parou:'.length));
  const act = parseObject(text);
  if (typeof act?.['decisao'] !== 'string' || act['decisao'] === 'agiu') return null;
  const reason = typeof act['motivo'] === 'string' ? act['motivo'] : '';
  // O erro ao fechar entra no fim do mesmo motivo e desfaz o sucesso.
  if (!FULFILLED.some((done) => reason.startsWith(done))) return firstLine(reason);
  const closeFailed = reason.lastIndexOf('; falha ao fechar sessão');
  return closeFailed < 0 ? null : firstLine(reason.slice(closeFailed + 2));
}

function parseObject(text: string): Record<string, unknown> | null {
  if (!text.trimStart().startsWith('{')) return null;
  try { return JSON.parse(text) as Record<string, unknown>; } catch { return null; }
}

/** `m:ss`, como o relógio do cartão. */
export function computerClock(seconds: number): string {
  return formatCountdown(Math.max(0, Math.floor(seconds)));
}

type Verb = () => string;
// Feito, fazendo e, quando a ação costuma vir sem nome de alvo, a frase inteira dos dois.
const VERBS: Record<string, [Verb, Verb, Verb?, Verb?]> = {
  click: [m.computer_did_click, m.computer_doing_click, m.computer_did_click_screen, m.computer_doing_click_screen],
  double_click: [m.computer_did_double_click, m.computer_doing_double_click],
  hover: [m.computer_did_hover, m.computer_doing_hover],
  drag: [m.computer_did_drag, m.computer_doing_drag],
  scroll: [m.computer_did_scroll, m.computer_doing_scroll, m.computer_did_scroll_screen, m.computer_doing_scroll_screen],
  type: [m.computer_did_type, m.computer_doing_type, m.computer_did_type_text, m.computer_doing_type_text],
  keys: [m.computer_did_keys, m.computer_doing_keys],
  open: [m.computer_did_open, m.computer_doing_open],
  close: [m.computer_did_close, m.computer_doing_close],
  // Entre aspas: a trava do core lê `window` solto como o global do navegador.
  'window': [m.computer_did_window, m.computer_doing_window],
  select: [m.computer_did_select, m.computer_doing_select],
  toggle: [m.computer_did_toggle, m.computer_doing_toggle],
  check: [m.computer_did_check, m.computer_doing_check],
  uncheck: [m.computer_did_uncheck, m.computer_doing_uncheck],
};
const PHASES: Record<string, Verb> = {
  connecting: m.computer_phase_connecting,
  reading: m.computer_phase_reading,
  deciding: m.computer_phase_deciding,
  capturing: m.computer_phase_capturing,
  asking: m.computer_phase_asking,
};

/** O verbo, apagado na tela, e o alvo em destaque; `target` vazio quando a frase já diz tudo. */
export function computerStepText(step: EtapaFerramenta, doing = false): { verb: string; target: string } {
  if (!step.action) return { verb: (PHASES[step.phase ?? ''] ?? m.computer_phase_working)(), target: '' };
  const verbs = VERBS[step.action];
  const target = step.target ?? '';
  if (verbs && target) return { verb: verbs[doing ? 1 : 0](), target };
  const alone = verbs?.[doing ? 3 : 2] ?? (doing ? m.computer_doing_other : m.computer_did_other);
  return { verb: alone(), target: '' };
}

export type ComputerStepIcon = 'window' | 'click' | 'key' | 'text';
export function computerStepIcon(action: string | undefined): ComputerStepIcon {
  if (action === 'open' || action === 'close' || action === 'window') return 'window';
  if (action === 'keys') return 'key';
  return action === 'type' ? 'text' : 'click';
}
