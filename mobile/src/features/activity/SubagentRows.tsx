import { useEffect, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { currentTool, currentToolParts, formatDuration, groupByTitle, intlLocale, plainMarkdown, type SubagentRun } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { endingText, stepTarget } from '../../chat/agentLines';
import { workActivity } from '../../chat/liveWork';
import { callsLabel } from '../../chat/tools/fold';
import { Icon } from '../../ui/Icon';
import { PauseOffScreen } from '../../ui/onScreen';
import { EASE_OUT } from '../assistant/AssistantPageParts';
import { ActionText, actionText, Card, Elapsed, LiveOrb, OutcomeIcon, outcomeColors, type LiveAction } from './ActivityParts';
import { knownCalls, type Outcome } from './agentModel';

/** Papel que não diz nada: é o padrão de quem não pediu um. */
const PLAIN_ROLE = 'general-purpose';
export const roleOf = (kind: string | null | undefined) => (kind && kind !== PLAIN_ROLE ? kind : '');

/** A última ferramenta que ele chamou, no gerúndio. */
export function liveAction(run: SubagentRun | undefined): LiveAction {
  const last = run?.recent.at(-1);
  if (!last) return { before: run?.toolCalls ? m.native_working_line() : m.native_agent_starting(), target: '', after: '', activity: 'think' };
  // Da web interessa o site; nas demais o alvo já veio resumido pelo servidor.
  const tool = currentTool(last.name, { url: last.target });
  // O alvo de quem delega é o pedido inteiro, e fora das famílias conhecidas quem identifica a ação é o nome.
  const named = tool.family === 'agent' || tool.family === 'mcp' || tool.family === 'other';
  const target = tool.target ?? (named ? null : stepTarget(last.name, last.target));
  return { ...currentToolParts({ ...tool, target }), activity: workActivity(tool.family, false) };
}

/** Hora do fim; de outro dia leva a data. */
export function endClock(at: number): string {
  const date = new Date(at);
  const clock = `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
  return at < new Date().setHours(0, 0, 0, 0) ? `${date.toLocaleDateString(intlLocale(), { day: '2-digit', month: '2-digit' })} ${clock}` : clock;
}

export interface RunningItem {
  key: string;
  title: string;
  role: string;
  model: string;
  /** Epoch em segundos; sem o começo, a linha não conta tempo. */
  since: number | null;
  run?: SubagentRun;
  /** Leitura do registro que falhou. */
  problem: string;
  /** `title` já leva o nome do lote. */
  onOpen?: (title: string) => void;
  /** O ■, ou o "Parando…" no lugar dele. */
  trailing: ReactNode;
  stopping: boolean;
}

/** Os que rodam: irmãos num cartão com o nome do lote, os demais juntos embaixo. */
export function RunningCards({ items }: { items: readonly RunningItem[] }) {
  const { theme } = useUnistyles();
  const { groups, rest } = groupByTitle(items, (item) => item.title);
  return (
    <>
      {groups.map((group) => {
        const model = group.items[0]!.item.model;
        const same = group.items.every(({ item }) => item.model === model);
        const parallel = m.activity_parallel({ n: group.items.length });
        return (
          <Card key={group.prefix}>
            <View style={[styles.batch, { borderBottomColor: theme.tokens.border.subtle, backgroundColor: theme.tokens.fillSubtle }]}>
              <Text style={[styles.batchTitle, { color: theme.tokens.text.secondary }]}>{group.title}</Text>
              <Text style={[styles.mono, { color: theme.tokens.text.muted }]}>{same && model ? `${parallel} · ${model}` : parallel}</Text>
            </View>
            {group.items.map(({ item, label }, i) => <RunningRow key={item.key} item={item} title={label} fullTitle={`${group.title} · ${label}`} hideModel={same} divided={i > 0} />)}
          </Card>
        );
      })}
      {rest.length ? <Card>{rest.map((item, i) => <RunningRow key={item.key} item={item} title={item.title} fullTitle={item.title} divided={i > 0} />)}</Card> : null}
    </>
  );
}

function RunningRow({ item, title, fullTitle, hideModel = false, divided }: { item: RunningItem; title: string; fullTitle: string; hideModel?: boolean; divided: boolean }) {
  const { theme } = useUnistyles();
  const { run, role, onOpen } = item;
  const action = liveAction(run);
  const model = hideModel ? '' : item.model;
  const calls = (run && knownCalls(run)) ?? 0;
  const doing = item.problem || actionText(action);
  return (
    <PauseOffScreen>
      <RowFrame divided={divided} trailing={item.trailing} busy={item.stopping} onPress={onOpen && (() => onOpen(fullTitle))}
        label={[fullTitle, doing, calls ? callsLabel(calls) : '', role, item.model].filter(Boolean).join(', ')}>
        <View style={styles.slot}><LiveOrb activity={action.activity} /></View>
        <View style={styles.content}>
          <RowTop title={title}>
            {item.since !== null ? <Elapsed since={item.since} style={[styles.mono, { color: theme.tokens.text.muted }]} /> : null}
          </RowTop>
          {item.problem ? <Problem text={item.problem} /> : (
            <View style={styles.actionLine}>
              <ActionText action={action} />
              {calls ? <Text style={[styles.mono, { color: theme.tokens.text.muted }]}>{`${calls}×`}</Text> : null}
            </View>
          )}
          <Meta role={role} parts={[model]} />
        </View>
      </RowFrame>
    </PauseOffScreen>
  );
}

export interface EndedItem {
  run: SubagentRun;
  title: string;
  model: string;
  outcome: Outcome;
  /** Epoch em ms do fim ou da última notícia. */
  at: number;
  /** "sem notícia há 10 min", ou por que o registro não foi lido. */
  note: string;
  problem: string;
  /** Terminou com a lista à vista: a linha chega com movimento. */
  arrived: boolean;
  onOpen: () => void;
  trailing: ReactNode;
  stopping: boolean;
}

/** Quem parou de rodar, ou de quem não há notícia. */
export function EndedRow({ item, divided }: { item: EndedItem; divided: boolean }) {
  const { theme } = useUnistyles();
  const { run, title, outcome, model } = item;
  const { fg, bg } = outcomeColors(theme, outcome);
  const arrival = useArrival(item.arrived);
  const role = roleOf(run.agentType);
  const failed = outcome === 'failed';
  const ended = outcome !== 'unsure';
  const clock = Number.isFinite(item.at) ? endClock(item.at) : '';
  const took = (item.at - Date.parse(run.startedAt)) / 1000;
  const known = knownCalls(run);
  const calls = known === null ? '' : callsLabel(known);
  // Interrompido (o servidor manda `failed: false`) não respondeu: a última fala era anúncio do que viria.
  const interrupted = run.state === 'failed' && run.failed === false;
  // Dado cru (JSON, código) não vira prévia.
  const reply = ended && !interrupted && endingText(run.lastText) ? plainMarkdown(run.lastText.slice(0, 600)) : '';
  const word = failed ? m.formato_tool_falhou() : ended ? m.native_agent_done() : '';
  const when = !clock ? '' : failed ? m.atividade_parou({ h: clock }) : m.atividade_terminou({ h: clock });
  const right = failed ? [word, clock].filter(Boolean).join(' · ') : ended && took >= 0 ? formatDuration(took) : '';
  return (
    <Animated.View style={arrival.row}>
      <RowFrame divided={divided} trailing={item.trailing} busy={item.stopping} onPress={item.onOpen}
        label={[title, word, ended ? when : '', item.note, item.problem, calls, role, model].filter(Boolean).join(', ')}
        behind={<>
          {item.arrived ? <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: bg }, arrival.tint]} /> : null}
          {failed ? <View style={[styles.strip, { backgroundColor: fg }]} /> : null}
        </>}>
        <Animated.View style={[styles.slot, arrival.icon]}><OutcomeIcon outcome={outcome} /></Animated.View>
        <View style={styles.content}>
          <RowTop title={title}>
            {right ? <Text style={[styles.mono, { color: failed ? fg : theme.tokens.text.muted }]}>{right}</Text> : null}
          </RowTop>
          {reply ? <Text style={[styles.reply, { color: theme.tokens.text.secondary }]} numberOfLines={2}>{reply}</Text> : null}
          {item.note ? <Text style={[styles.reply, { color: theme.tokens.text.secondary }]}>{item.note}</Text> : null}
          {item.problem ? <Problem text={item.problem} /> : null}
          <Meta role={role} parts={[model, calls, ended && !failed ? clock : '']} />
        </View>
      </RowFrame>
    </Animated.View>
  );
}

const ARRIVE_MS = 320;
// Quanto da chegada cada parte leva: a linha desce no começo e o fundo some no resto.
const LANDED = 0.45;
const POPPED = 0.75;

function useArrival(arrived: boolean) {
  const reduced = useReducedMotion();
  const at = useSharedValue(arrived && !reduced ? 0 : 1);
  useEffect(() => { at.value = withTiming(1, { duration: ARRIVE_MS, easing: EASE_OUT }); }, [at]);
  const row = useAnimatedStyle(() => {
    const landed = Math.min(1, at.value / LANDED);
    return { opacity: landed, transform: [{ translateY: -8 * (1 - landed) }] };
  });
  const tint = useAnimatedStyle(() => ({ opacity: Math.min(1, (1 - at.value) / (1 - LANDED)) }));
  const icon = useAnimatedStyle(() => ({ transform: [{ scale: 0.84 + 0.16 * Math.min(1, at.value / POPPED) }] }));
  return { row, tint, icon };
}

/** A caixa da linha: o toque inteiro realça o fundo; o ■ fica fora dele. */
function RowFrame({ label, onPress, divided, busy, trailing, behind, children }: {
  label: string; onPress?: () => void; divided: boolean; busy: boolean; trailing: ReactNode; behind?: ReactNode; children: ReactNode;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.frame, divided && { borderTopWidth: 1, borderTopColor: theme.tokens.border.subtle }]}>
      {behind}
      {onPress ? (
        <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} accessibilityState={busy ? { busy } : undefined}
          style={({ pressed }) => [styles.row, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
          {children}
          <View style={styles.chevron}><Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} /></View>
        </Pressable>
      ) : <View style={styles.row} accessible accessibilityLabel={label} accessibilityState={busy ? { busy } : undefined}>{children}</View>}
      {trailing}
    </View>
  );
}

function RowTop({ title, children }: { title: string; children: ReactNode }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.top}>
      <Text style={[styles.title, { color: theme.tokens.text.primary }]} numberOfLines={2}>{title}</Text>
      {children}
    </View>
  );
}

function Problem({ text }: { text: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.reply, { color: theme.tokens.status.warning }]} accessibilityRole="alert">{text}</Text>;
}

/** Papel em etiqueta e o resto separado por ponto. */
function Meta({ role, parts }: { role: string; parts: readonly string[] }) {
  const { theme } = useUnistyles();
  const shown = parts.filter(Boolean).join(' · ');
  if (!role && !shown) return null;
  return (
    <View style={styles.meta}>
      {role ? <Text style={[styles.role, { color: theme.tokens.text.secondary, backgroundColor: theme.tokens.fillSubtle }]} numberOfLines={1}>{role}</Text> : null}
      {shown ? <Text style={[styles.metaText, { color: theme.tokens.text.muted }]}>{shown}</Text> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  batch: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', columnGap: theme.base.space[3], rowGap: theme.base.space[1], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2], borderBottomWidth: 1 },
  batchTitle: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, flexShrink: 1 },
  mono: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs, fontVariant: ['tabular-nums'] },
  frame: { flexDirection: 'row', alignItems: 'center' },
  strip: { position: 'absolute', left: 0, top: 0, bottom: 0, width: 2 },
  row: { flex: 1, minWidth: 0, minHeight: 54, flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[3], paddingVertical: theme.base.space[3] },
  slot: { width: 22, height: 22, alignItems: 'center', justifyContent: 'center' },
  content: { flex: 1, minWidth: 0, gap: theme.base.space[1] },
  top: { flexDirection: 'row', alignItems: 'baseline', gap: theme.base.space[2] },
  title: { ...theme.type.label, flex: 1, minWidth: 0 },
  actionLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  reply: { ...theme.type.meta },
  meta: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1.5] },
  metaText: { fontSize: theme.base.text.xxxs, fontVariant: ['tabular-nums'], flexShrink: 1 },
  role: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.medium, paddingHorizontal: theme.base.space[1.5], paddingVertical: 1, borderRadius: theme.base.radius.xs, overflow: 'hidden', flexShrink: 1 },
  chevron: { height: 22, justifyContent: 'center' },
}));
