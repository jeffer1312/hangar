import { useMemo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/shallow';
import {
  formatCountdown, formatElapsed, isFallenSession, isSubagent, modelDisplay, parseStatusLine, relativeTime, rotuloEstado, subagentCalls, subagentTitle, waitsForUser,
  type AggSession, type ChatEvent, type SubagentCall,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { accountChip } from '../features/sessions/accountChip';
import { useSessions } from '../stores/sessions';
import { Icon } from '../ui/Icon';
import { PauseOffScreen } from '../ui/onScreen';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { useNow } from '../ui/useNow';
import { WorkingMark } from '../ui/WorkingMark';

type Phase = 'opening' | 'waiting' | 'working' | 'done' | 'failed' | 'closed' | 'unknown';
type Call = Omit<SubagentCall, 'eventId'>;
export interface Subagent { call: Call; row: AggSession | undefined; phase: Phase }

// A linha chega à lista pouco depois da volta da chamada; a chamada que nunca voltou não fica abrindo para sempre.
const LISTED_WITHIN_S = 20;
const OPENS_WITHIN_S = 180;

// Só o que cortou o trabalho: aviso da lista ou de configuração não é "parou com erro".
const STOPPED_BY = new Set(['headless_turno_erro', 'headless_processo_caiu', 'headless_caiu', 'headless_nao_subiu', 'headless_sem_login', 'runtime_falhou',
  'codex_turno_cortado', 'codex_abertura_falhou', 'codex_headless_nao_subiu', 'codex_conversa_nao_abriu', 'codex_sem_conexao', 'codex_sem_login', 'codex_limite_uso']);

function phaseOf(call: Call, row: AggSession | undefined, listed: boolean): Phase {
  if (!row) {
    const opening = call.ts === null ? !call.opened : Date.now() / 1000 - call.ts < (call.opened ? LISTED_WITHIN_S : OPENS_WITHIN_S);
    return opening ? 'opening' : listed ? 'closed' : 'unknown';
  }
  if (isFallenSession(row)) return 'failed';
  if (row.state === 'dead') return 'closed';
  if (waitsForUser(row)) return 'waiting';
  if (row.state === 'working') return 'working';
  return STOPPED_BY.has(row.problema ?? '') ? 'failed' : 'done';
}

const isSubagentOf = (row: AggSession, serverId: string, parent: string) => row.serverId === serverId && row.linked_by === parent && isSubagent(row);

export function useSubagents(serverId: string, parent: string, calls: readonly Call[]): Subagent[] {
  const rows = useSessions(useShallow((s) => calls.map((call) => s.rows.find((r) => r.name === call.name && isSubagentOf(r, serverId, parent)))));
  // Sem a lista do servidor, a falta da linha não diz que ele fechou.
  const listed = useSessions((s) => !!s.byServer?.some((b) => b.server.id === serverId && b.loaded && !b.error));
  const all = calls.map((call, i): Subagent => ({ call, row: rows[i], phase: phaseOf(call, rows[i], listed) }));
  // Quem abre e fecha depressa nunca aparece na lista: só o relógio tira a linha do "Abrindo".
  useNow(all.some((item) => item.phase === 'opening'), 5000);
  return all;
}

/** Os subagentes da conversa: os que ela abriu no trecho carregado e os vivos de antes dele. */
export function useSubagentList(serverId: string, parent: string, events: readonly ChatEvent[]): Subagent[] {
  const live = useSessions(useShallow((s) => s.rows.filter((r) => isSubagentOf(r, serverId, parent))));
  const calls = useMemo(() => {
    const called = new Map<string, Call>(subagentCalls(events).map((call) => [call.name, call]));
    const older = live.filter((r) => !called.has(r.name))
      .map((r): Call => ({ name: r.name, provider: r.provider ?? null, model: r.model ?? null, account: null, ts: null, opened: true }));
    return [...older, ...called.values()];
  }, [events, live]);
  return useSubagents(serverId, parent, calls);
}

export const isCurrent = ({ phase }: Subagent) => phase === 'opening' || phase === 'waiting' || phase === 'working';

/** "modelo · conta"; a conta padrão não distingue ninguém e fica de fora. */
export function subagentDetail(row: AggSession | undefined, call?: Call): string {
  const provider = row?.provider ?? call?.provider ?? 'claude';
  const id = row?.model || call?.model;
  const model = id ? modelDisplay(provider, id) : (row && parseStatusLine(row.status_line, row)?.model) || modelDisplay(provider, null);
  const chip = accountChip(row?.conta ?? (call?.account ? `${provider}:${call.account}` : null));
  const account = row?.accountTag?.name ?? (chip && !chip.isDefault ? chip.label : null);
  return [model, account].filter(Boolean).join(' · ');
}

const WORD: Partial<Record<Phase, () => string>> = {
  waiting: () => m.subagent_row_waiting(), failed: () => m.subagent_row_failed(), opening: () => m.subagent_row_opening(), closed: () => m.subagent_row_closed(),
};
const SPOKEN: Partial<Record<Phase, () => string>> = { ...WORD, done: () => m.subagent_row_done(), working: () => rotuloEstado('working') };

/** Uma linha por subagente: na conversa, na faixa do telefone e no painel do tablet. `ago` troca a duração por há quanto tempo parou;
 * `elapsed` traz os segundos prontos, sem relógio (a miniatura da novidade). */
export function SubagentRow({ item, onOpen, ago = false, elapsed }: { item: Subagent; onOpen?: () => void; ago?: boolean; elapsed?: number }) {
  const { theme } = useUnistyles();
  const { call, row, phase } = item;
  const title = subagentTitle(call.name, row);
  const detail = subagentDetail(row, call);
  const word = WORD[phase]?.();
  const waiting = phase === 'waiting';
  const muted = theme.tokens.text.muted;
  const warning = theme.tokens.pill.input;
  const open = phase === 'opening' || phase === 'closed' ? undefined : onOpen;
  const state = SPOKEN[phase]?.();
  const content = (
    <>
      <ProviderGlyph provider={row?.provider ?? call.provider ?? 'claude'} size={26} />
      <View style={styles.texts}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} numberOfLines={1}>{title}</Text>
        <Text style={[styles.detail, { color: muted }]} numberOfLines={1}>
          {word ? <Text style={waiting ? { color: warning.fg } : phase === 'failed' ? { color: theme.tokens.status.error } : undefined}>{word}</Text> : null}
          {word ? ' · ' : ''}{detail}
        </Text>
      </View>
      {phase === 'working' ? <PauseOffScreen><WorkingMark size={15} color={theme.tokens.accent.base} /></PauseOffScreen>
        : phase === 'done' ? <Icon name="Check" size={14} color={theme.tokens.status.success} />
          : phase === 'failed' ? <Icon name="CircleX" size={14} color={theme.tokens.status.error} /> : null}
      <SubagentTime item={item} ago={ago} elapsed={elapsed} />
      {open ? <Icon name="ChevronRight" size={14} color={muted} /> : null}
    </>
  );
  const box = [styles.row, waiting && { backgroundColor: warning.bg }];
  if (!open) return <View style={box} accessible accessibilityLabel={[title, detail, state].filter(Boolean).join(', ')}>{content}</View>;
  return (
    <Pressable onPress={open} style={({ pressed }) => [box, pressed && { backgroundColor: theme.tokens.bg.hover }]} accessibilityRole="button"
      accessibilityLabel={[m.subagent_open({ name: title }), detail, state].filter(Boolean).join(', ')}>
      {content}
    </Pressable>
  );
}

// Relógio à parte: o tique redesenha só o número.
// ponytail: conta desde a abertura, também num segundo pedido; a linha da lista não traz o começo do turno.
function SubagentTime({ item: { call, row, phase }, ago, elapsed }: { item: Subagent; ago: boolean; elapsed?: number }) {
  const { theme } = useUnistyles();
  const live = elapsed === undefined && phase === 'working' && call.ts !== null;
  const now = useNow(live) / 1000;
  const stopped = (phase === 'done' ? row?.last_reply_at : null) ?? row?.last_activity ?? null;
  const end = live ? now : stopped;
  const seconds = elapsed ?? (call.ts !== null && end !== null ? Math.max(0, Math.floor(end - call.ts)) : null);
  const text = ago ? relativeTime(stopped) : seconds === null ? '' : seconds < 3600 ? formatCountdown(seconds) : formatElapsed(seconds);
  return text ? <Text style={[styles.time, { color: theme.tokens.text.muted }]}>{text}</Text> : null;
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 56, paddingHorizontal: 9, borderRadius: theme.base.radius.sm },
  texts: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  detail: { fontSize: theme.base.text.xs },
  time: { flexShrink: 0, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
}));
