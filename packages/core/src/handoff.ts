// Troca de agente (context handoff): o nome curto de cada modelo no divisor da conversa e o título da faixa da
// troca pendente. O nome segue a regra do `model_display` do nativo (desktop-native/src/app/controls/picker.rs).
import * as m from './paraglide/messages';
import { mensagemDeErro } from './errosApi';
import { machineMoveCodeText } from './machineMove';
import { fmtBytes, providerName } from './format';
import { rotuloModelo } from './statusline';
import type { MachineMovePhase, SessionHandoff, SessionInfo } from './types';

const capitalized = (word: string): string => (word ? word[0]!.toUpperCase() + word.slice(1) : word);

/** `claude-opus-5-5` vira "Opus 5.5" e `gpt-6.2-sol` vira "GPT-6.2-Sol"; sem modelo, o nome do agente. */
export function modelDisplay(provider: string | null | undefined, model: string | null | undefined): string {
  const raw = (model ?? '').trim();
  // No OpenCode o id começa pelo provedor.
  const id = provider === 'opencode' ? raw.slice(raw.indexOf('/') + 1) : raw;
  if (!id) return providerName(provider as SessionInfo['provider']);
  if (provider === 'claude' || provider === 'antigravity') return rotuloModelo(id);
  const wide = id.endsWith('[1m]');
  const shown = (wide ? id.slice(0, -4) : id).split('-').map((p) => (p.toLowerCase() === 'gpt' ? 'GPT' : capitalized(p))).join('-');
  return wide ? `${shown} 1M` : shown;
}

/** O título da faixa: trocando, falhou (com o motivo traduzido), ou esperando o turno da sessão que trabalha. */
export function handoffTitle(handoff: SessionHandoff, sessionState: string | null | undefined): string {
  if (handoff.state === 'running') return m.handoff_running();
  if (handoff.state === 'failed') {
    const code = handoff.code ?? '';
    return m.handoff_failed({ reason: (code && mensagemDeErro(code)) || code });
  }
  return sessionState === 'working' ? m.handoff_waiting_turn() : m.handoff_waiting();
}

export type MachineMoveTone = 'progress' | 'failed' | 'uncertain' | 'done';
/** A fase da mudança de máquina como a linha da sessão mostra; `canCancel` e `canBack` dizem o que a pessoa pode fazer. */
export interface MachineMoveLine { text: string; tone: MachineMoveTone; canCancel: boolean; canBack: boolean; moveId: string | null }

const MOVE_PHASE_TEXT: Partial<Record<MachineMovePhase, () => string>> = {
  checking: m.machine_move_phase_checking,
  waiting_idle: m.machine_move_phase_waiting,
  parked: m.machine_move_phase_packing,
  packed: m.machine_move_phase_packing,
  sent: m.machine_move_phase_sending,
  opening: m.machine_move_phase_opening,
  closing_source: m.machine_move_phase_closing,
};

export const machineMoveFailed = (h: SessionHandoff): boolean => h.move_phase === 'failed' || h.move_phase === 'rolled_back' || h.state === 'failed';

/** A mudança ou troca ainda anda; a mudança de máquina que falhou fica na linha e admite tentar de novo. */
export const handoffBusy = (h: SessionHandoff | null | undefined): boolean => !!h && !(h.machine && machineMoveFailed(h));

/** `null` quando o `handoff` é troca de agente; `machine` é o nome da máquina de destino que a pessoa conhece. */
export function machineMoveLine(handoff: SessionHandoff | null | undefined, machine: string): MachineMoveLine | null {
  if (!handoff?.machine) return null;
  const phase = handoff.move_phase ?? null;
  const line = (text: string, tone: MachineMoveTone, canCancel = false, canBack = false): MachineMoveLine =>
    ({ text, tone, canCancel, canBack, moveId: handoff.move_id ?? null });
  if (handoff.uncertain) return line(m.machine_move_uncertain({ machine }), 'uncertain', false, !!handoff.move_id);
  if (machineMoveFailed(handoff)) {
    const code = handoff.code ?? '';
    const failed = m.machine_move_failed({ reason: (code && (machineMoveCodeText(code) ?? mensagemDeErro(code))) || code || m.machine_move_failed_unknown() });
    const lost = handoff.not_undone?.filter(Boolean) ?? [];
    return line(lost.length ? `${failed} · ${m.machine_move_not_undone({ items: lost.join(', ') })}` : failed, 'failed');
  }
  if (phase === 'restoring') return line(m.machine_move_restoring(), 'progress');
  if (phase === 'complete') return line(m.machine_move_done({ machine }), 'done');
  const waiting = phase === 'waiting_idle' || (!phase && handoff.state === 'waiting');
  const known = (phase && MOVE_PHASE_TEXT[phase]?.()) || (waiting ? m.machine_move_phase_waiting() : m.machine_move_phase_checking());
  const text = phase === 'sent' && handoff.package_bytes ? `${known} ${fmtBytes(handoff.package_bytes)}` : known;
  return line(m.machine_move_line({ machine, phase: text }), 'progress', waiting);
}
