import { useMemo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/shallow';
import {
  formatCountdown, formatElapsed, isSubagent, modelDisplay, parseStatusLine, relativeTime, rotuloEstado, subagentCalls, subagentPhase, subagentRowOf,
  subagentsCountLabel, subagentTitle, type AggSession, type ChatEvent, type SubagentCall, type SubagentPhase,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { accountChip } from '../features/sessions/accountChip';
import { useSessions } from '../stores/sessions';
import { Icon } from '../ui/Icon';
import { PauseOffScreen } from '../ui/onScreen';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { useNow } from '../ui/useNow';
import { WorkingMark } from '../ui/WorkingMark';

// Sem `eventId`, o que abriu antes do trecho carregado.
type Call = Omit<SubagentCall, 'eventId' | 'later'> & Partial<Pick<SubagentCall, 'eventId'>>;
export interface Subagent { call: Call; row: AggSession | undefined; phase: SubagentPhase }

const isSubagentOf = (row: AggSession, serverId: string, parent: string) => row.serverId === serverId && row.linked_by === parent && isSubagent(row);

function usePhases(serverId: string, items: readonly Omit<Subagent, 'phase'>[]): Subagent[] {
  // Sem a lista do servidor, a falta da linha não diz que ele fechou.
  const listed = useSessions((s) => !!s.byServer?.some((b) => b.server.id === serverId && b.loaded && !b.error));
  const now = Date.now() / 1000;
  const all = items.map((item): Subagent => ({ ...item, phase: subagentPhase(item.call, item.row, listed, now) }));
  // Quem abre e fecha depressa nunca aparece na lista: só o relógio tira a linha do "Abrindo".
  useNow(all.some((item) => item.phase === 'opening'), 5000);
  return all;
}

export function useSubagents(serverId: string, parent: string, calls: readonly SubagentCall[]): Subagent[] {
  const rows = useSessions(useShallow((s) => {
    const own = s.rows.filter((r) => isSubagentOf(r, serverId, parent));
    return calls.map((call) => subagentRowOf(own, call));
  }));
  return usePhases(serverId, calls.map((call, i) => ({ call, row: rows[i] })));
}

/** Os subagentes da conversa: os que ela abriu no trecho carregado e os vivos de antes dele. */
export function useSubagentList(serverId: string, parent: string, events: readonly ChatEvent[]): Subagent[] {
  const live = useSessions(useShallow((s) => s.rows.filter((r) => isSubagentOf(r, serverId, parent))));
  const items = useMemo(() => {
    const byEvent = new Map(subagentCalls(events).map((call) => [call.eventId, call]));
    const called = [...byEvent.values()].map((call) => ({ call, row: subagentRowOf(live, call) }));
    const shown = new Set(called.map((item) => item.row));
    const older = live.filter((row) => !shown.has(row))
      .map((row) => ({ call: { name: row.name, provider: row.provider ?? null, model: row.model ?? null, account: null, ts: null, opened: true }, row }));
    return [...older, ...called];
  }, [events, live]);
  return usePhases(serverId, items);
}

/** O nome que abre a conversa: o de agora, que pode não ser mais o da chamada. */
export const subagentName = ({ call, row }: Subagent) => row?.name ?? call.name;

export const subagentKey = ({ call }: Subagent) => call.eventId ?? call.name;

export const isCurrent = ({ phase }: Subagent) => phase === 'opening' || phase === 'waiting' || phase === 'working';

/** O cabeçalho do grupo: quantos são e, quando há, quem espera a pessoa ou trabalha. */
export function groupFacts(items: readonly Subagent[]): { title: string; facts: string; waiting: boolean } {
  const count = (phase: SubagentPhase) => items.filter((item) => item.phase === phase).length;
  const waiting = count('waiting');
  const working = count('working');
  const facts = waiting ? m.subagent_group_waiting({ count: waiting }) : working ? m.subagent_group_working({ count: working }) : '';
  return { title: subagentsCountLabel(items.length), facts, waiting: waiting > 0 };
}

/** "modelo · conta"; a conta padrão não distingue ninguém e fica de fora. */
export function subagentDetail(row: AggSession | undefined, call?: Call): string {
  const provider = row?.provider ?? call?.provider ?? 'claude';
  const id = row?.model || call?.model;
  const model = id ? modelDisplay(provider, id) : (row && parseStatusLine(row.status_line, row)?.model) || modelDisplay(provider, null);
  const chip = accountChip(row?.conta ?? (call?.account ? `${provider}:${call.account}` : null));
  const account = row?.accountTag?.name ?? (chip && !chip.isDefault ? chip.label : null);
  return [model, account].filter(Boolean).join(' · ');
}

const WORD: Partial<Record<SubagentPhase, () => string>> = {
  waiting: () => m.subagent_row_waiting(), failed: () => m.subagent_row_failed(), opening: () => m.subagent_row_opening(), closed: () => m.subagent_row_closed(),
};
const SPOKEN: Partial<Record<SubagentPhase, () => string>> = { ...WORD, done: () => m.subagent_row_done(), working: () => rotuloEstado('working') };

/** Uma linha por subagente: na conversa, na faixa do telefone e no painel do tablet. `ago` troca a duração por há quanto tempo parou;
 * `elapsed` traz os segundos prontos, sem relógio (a miniatura da novidade). */
export function SubagentRow({ item, onOpen, ago = false, elapsed }: { item: Subagent; onOpen?: () => void; ago?: boolean; elapsed?: number }) {
  const { theme } = useUnistyles();
  const { call, row, phase } = item;
  const title = subagentTitle(subagentName(item), row);
  const detail = subagentDetail(row, call);
  const word = WORD[phase]?.();
  const waiting = phase === 'waiting';
  const muted = theme.tokens.text.muted;
  const warning = theme.tokens.pill.input;
  const open = phase === 'closed' || (!row && (phase === 'opening' || phase === 'unknown')) ? undefined : onOpen;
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
  const end = phase === 'opening' ? null : live ? now : stopped;
  const seconds = elapsed ?? (call.ts !== null && end !== null ? Math.max(0, Math.floor(end - call.ts)) : null);
  const text = ago ? relativeTime(stopped) : seconds === null ? '' : seconds < 3600 ? formatCountdown(seconds) : formatElapsed(seconds);
  return text ? <Text style={[styles.time, { color: theme.tokens.text.muted }]}>{text}</Text> : null;
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 56, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm },
  texts: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  detail: { fontSize: theme.base.text.xs },
  time: { flexShrink: 0, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
}));
