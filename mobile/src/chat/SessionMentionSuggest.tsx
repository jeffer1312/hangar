import { useMemo, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Animated, { Easing, FadeIn, FadeInDown, FadeOut, FadeOutDown, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  filterSessionMentions, machineLabel, MODEL_QUERY_MIN, providerName, serverColor, splitMentionSegments, type AgentPending, type AssistantSessionMention,
  type AggSession, type ServerBucket, type ModelMention, type ModelMentionGroup, type Provider, type RankedSessionMention, type SessionMentionCandidate,
} from '@hangar/core';
import { Icon } from '../ui/Icon';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { StateDot } from '../ui/StateDot';
import { haptic } from '../ui/haptics';
import { usePressScale } from '../ui/pressScale';
import { ContextRing } from './ContextRing';
import { InlineText } from './InlineText';
import { superficie } from '../theme/superficie';
import type { ServerModels } from '../stores/agentModels';
import { useServers } from '../stores/servers';
import { useSessions } from '../stores/sessions';
import { listedRows } from '../features/bench/listedSessions';
import { useIdentities } from '../features/pair/identities';
import { sessionTarget } from '../features/assistant/suggestion';
import { isDemoUrl } from '../net/demo';
import * as m from '@hangar/core/src/paraglide/messages';

const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);
const CHIP_H = 28;
const NO_ROWS: AggSession[] = [];
const NO_BUCKETS: ServerBucket[] = [];
const pillInsetIcon = (h: number, size: number) => Math.max(0, (h - size) / 2);

function machineDotColor(machine: string | null | undefined, label: string | null | undefined, fallback: string): string {
  const key = machine?.trim() || label?.trim();
  return key ? serverColor(key) : fallback;
}

function splitFilePath(path: string): { dir: string | null; file: string } {
  const cut = path.lastIndexOf('/');
  if (cut > 0 && cut < path.length - 1) {
    return { dir: path.slice(0, cut), file: path.slice(cut + 1) };
  }
  return { dir: null, file: path };
}

function shortDescription(cwd: string | undefined, description: string | null | undefined, pairTask: string | null | undefined): string {
  for (const raw of [description, pairTask]) {
    const trimmed = raw?.trim();
    if (trimmed) return trimmed;
  }
  if (!cwd) return '';
  const parts = cwd.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? '';
}

function stateLabel(state: RankedSessionMention['state']): string | null {
  if (state === 'awaiting_input') return m.mention_state_awaiting();
  if (state === 'working') return m.mention_state_working();
  if ((state as string) === 'asleep') return m.mention_state_asleep();
  return null;
}

export function mentionChipLabel(mention: Pick<AssistantSessionMention, 'name' | 'machine' | 'machine_label'>): string {
  const place = mention.machine_label?.trim() || mention.machine?.trim() || '';
  return place ? `@${mention.name} · ${place}` : `@${mention.name}`;
}

/**
 * Coleta as sessões vivas em memória de todas as máquinas próprias, normalizadas relativamente a `hostServerId`; sem ele
 * (a conversa ainda vai nascer), todo alvo leva a máquina.
 * Quando `allowRemote` é falso (convidado), inclui só a máquina hospedeira.
 */
export function useSessionMentionCandidates({
  hostServerId,
  identities,
  excludeSessionName,
  allowRemote = true,
  query,
}: {
  hostServerId: string | null;
  identities: ReadonlyMap<string, string>;
  excludeSessionName?: string;
  allowRemote?: boolean;
  query: string | null;
}) {
  // Com o `@` fechado nada é assinado: a tela não redesenha a cada mudança de sessão.
  const open = query !== null;
  const rows = useSessions((s) => (open ? listedRows(s.rows) : NO_ROWS));
  const byServer = useSessions((s) => (open ? s.byServer : NO_BUCKETS));
  const tags = useSessions((s) => (open ? s.tags : undefined));
  const servers = useServers((s) => s.servers);

  return useMemo(() => {
    if (query === null) {
      return { sessions: [] as RankedSessionMention[], offlineMachines: [] as string[], loading: false };
    }
    const serverById = new Map(servers.map((s) => [s.id, s]));
    const offlineMachines: string[] = [];
    let loading = false;
    for (const bucket of byServer) {
      if (!allowRemote && bucket.server.id !== hostServerId) continue;
      if (isDemoUrl(`${bucket.server.baseUrl}/`)) continue;
      if (bucket.server.invite) continue;
      if (!bucket.loaded && !bucket.error) loading = true;
      if (bucket.error === 'offline' && !bucket.sessions.length) {
        offlineMachines.push(machineLabel(bucket.server, tags?.[bucket.server.id] ?? null));
      }
    }
    const candidates: SessionMentionCandidate[] = [];
    for (const r of rows) {
      if (r.state === 'dead' || r.outside) continue;
      const isHost = r.serverId === hostServerId;
      if (!isHost && !allowRemote) continue;
      if (isHost && excludeSessionName && r.name === excludeSessionName) continue;
      const server = serverById.get(r.serverId);
      if (!server || server.invite || isDemoUrl(`${server.baseUrl}/`)) continue;
      const ident = identities.get(r.serverId) ?? null;
      if (!isHost && !ident) continue;
      const label = machineLabel(server, tags?.[server.id] ?? null);
      candidates.push({
        target: isHost ? r.name : `${ident}::${r.name}`,
        name: r.name,
        machine: ident,
        machineLabel: label,
        serverId: r.serverId,
        state: r.state,
        description: shortDescription(r.cwd, r.description, r.pair_task),
        lastActivity: r.last_activity ?? 0,
      });
    }
    return {
      sessions: filterSessionMentions(candidates, query, 10),
      offlineMachines,
      loading,
    };
  }, [rows, byServer, tags, servers, hostServerId, identities, excludeSessionName, allowRemote, query]);
}

export interface FileMentionState {
  paths: readonly string[];
  loading: boolean;
  error: string;
}

const pendingNames = (pending: readonly AgentPending[]) =>
  [...new Set(pending.map((item) => providerName(item.provider as Provider)))].join(', ');

/** O que falta na lista de modelos, dito embaixo dela. */
function modelsNote(models: ServerModels | undefined): string | null {
  if (models?.error) return m.mention_models_error();
  if (models?.data?.loading.length) return m.mention_models_loading({ names: pendingNames(models.data.loading) });
  if (models?.data?.failed.length) return m.mention_models_failed({ names: pendingNames(models.data.failed) });
  return null;
}

function ModelRow({ choice, onPick }: { choice: ModelMention; onPick?: (choice: ModelMention) => void }) {
  const { theme } = useUnistyles();
  const agent = providerName(choice.provider as Provider);
  const account = choice.auto ? m.mention_model_auto() : choice.accountLabel;
  const pct = choice.usedPct === null ? null : Math.round(choice.usedPct);
  return (
    <Pressable
      onPress={() => { haptic.selection(); onPick?.(choice); }}
      style={({ pressed }) => [styles.fileRow, pressed && { backgroundColor: theme.tokens.bg.hover }]}
      accessibilityRole="button"
      accessibilityLabel={[choice.name, agent, account, pct === null ? '' : m.model_ref_used({ pct })].filter(Boolean).join(', ')}
    >
      <ProviderGlyph provider={choice.provider} size={20} />
      <Text style={[styles.modelAgent, { color: theme.tokens.text.primary }]} numberOfLines={1}>{agent}</Text>
      <Text style={[styles.modelAccount, { color: choice.auto ? theme.tokens.text.muted : theme.tokens.text.secondary }]} numberOfLines={1}>{account}</Text>
      {pct === null ? null : <>
        <ContextRing pct={pct} size={14} tint={theme.tokens.accent.base} />
        <Text style={[styles.modelPct, { color: theme.tokens.text.muted }]}>{`${pct}%`}</Text>
      </>}
    </Pressable>
  );
}

/**
 * Popup `@` acima do campo (dentro do fluxo, nunca atrás do teclado).
 * No Assistente (`files` ausente), mostra só Sessões vivas; nas sessões normais, Modelos (a partir de duas letras),
 * Sessões vivas e Arquivos do projeto.
 */
export function SessionMentionSuggest({
  query,
  sessions,
  loading = false,
  offlineMachines = [],
  files,
  models,
  modelGroups = [],
  onPickSession,
  onPickFile,
  onPickModel,
}: {
  query: string | null;
  sessions: readonly RankedSessionMention[];
  loading?: boolean;
  offlineMachines?: readonly string[];
  files?: FileMentionState;
  models?: ServerModels;
  modelGroups?: readonly ModelMentionGroup[];
  onPickSession: (candidate: RankedSessionMention) => void;
  onPickFile?: (path: string) => void;
  onPickModel?: (choice: ModelMention) => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  if (query === null) return null;
  const trimmed = query.trim();
  // Quem procura uma sessão ou um arquivo que já apareceu não precisa saber que um agente não respondeu.
  const alone = !sessions.length && !files?.paths.length;
  const note = trimmed.length >= MODEL_QUERY_MIN && (modelGroups.length || alone) ? modelsNote(models) : null;
  const entering = reduced ? undefined : FadeInDown.duration(160).easing(EASE_OUT);
  const exiting = reduced ? undefined : FadeOutDown.duration(110).easing(EASE_OUT);
  return (
    <Animated.View entering={entering} exiting={exiting}>
      <ScrollView
        style={[styles.list, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.94) }]}
        contentContainerStyle={styles.listContent}
        keyboardShouldPersistTaps="always"
        nestedScrollEnabled
        accessibilityLabel={m.mention_sessions_heading()}
      >
        {!trimmed && models?.data ? <Text style={[styles.note, { color: theme.tokens.text.muted }]}>{m.mention_models_hint()}</Text> : null}
        {modelGroups.map((group) => (
          <View key={group.name}>
            <Text style={[styles.modelTitle, { color: theme.tokens.text.primary }]} accessibilityRole="header" numberOfLines={1}>{group.name}</Text>
            {group.rows.map((choice) => (
              <ModelRow key={`${choice.provider}:${choice.model}:${choice.account ?? ''}:${choice.auto}`} choice={choice} onPick={onPickModel} />
            ))}
          </View>
        ))}
        {note ? <Text style={[styles.note, { color: theme.tokens.text.muted }]} accessibilityLiveRegion="polite">{note}</Text> : null}
        {modelGroups.length && sessions.length ? <View style={[styles.sectionBorder, { borderTopColor: theme.tokens.border.subtle }]} /> : null}
        {/* Com modelos na lista, as outras seções só aparecem com resultado. */}
        {modelGroups.length && !sessions.length ? null : <Text style={[styles.heading, { color: theme.tokens.text.muted }]} accessibilityRole="header">
          {m.mention_sessions_heading().toUpperCase()}
        </Text>}
        {sessions.length ? sessions.map((c) => {
          const badgeText = c.machineLabel;
          const stLabel = stateLabel(c.state);
          const stColor = c.state === 'awaiting_input' ? theme.tokens.status.waiting
            : c.state === 'working' ? theme.tokens.status.success
            : theme.tokens.text.muted;
          const dotCol = machineDotColor(c.machine, c.machineLabel, theme.tokens.accent.base);
          return (
            <Pressable
              key={`${c.serverId}:${c.target}`}
              onPress={() => { haptic.selection(); onPickSession(c); }}
              style={({ pressed }) => [styles.row, pressed && { backgroundColor: theme.tokens.bg.hover }]}
              accessibilityRole="button"
              accessibilityLabel={[c.name, badgeText, stLabel ?? m.mention_state_idle(), c.description].filter(Boolean).join(', ')}
            >
              <View style={styles.leadingSlot}>
                <StateDot state={c.state} />
              </View>
              <View style={styles.rowBody}>
                <View style={styles.rowTop}>
                  <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{c.name}</Text>
                  {badgeText ? (
                    c.ambiguous ? (
                      <View style={[styles.machinePill, { backgroundColor: theme.tokens.fillSubtle, borderColor: theme.tokens.border.subtle }]}>
                        <View style={[styles.machineDot, { backgroundColor: dotCol }]} />
                        <Text style={[styles.machineText, { color: theme.tokens.text.primary }]} numberOfLines={1}>
                          {badgeText}
                        </Text>
                      </View>
                    ) : (
                      <Text style={[styles.machineInline, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                        {`· ${badgeText}`}
                      </Text>
                    )
                  ) : null}
                  {stLabel ? (
                    <Text style={[styles.stateText, { color: stColor }]} numberOfLines={1}>{stLabel}</Text>
                  ) : null}
                </View>
                {c.description ? (
                  <Text style={[styles.desc, { color: theme.tokens.text.muted }]} numberOfLines={1}>{c.description}</Text>
                ) : null}
              </View>
            </Pressable>
          );
        }) : modelGroups.length ? null : (
          <Text style={[styles.note, { color: theme.tokens.text.muted }]}>
            {loading ? m.mention_sessions_loading()
              : trimmed ? m.mention_sessions_no_match({ query: trimmed }) : m.mention_sessions_empty()}
          </Text>
        )}
        {files && (!modelGroups.length || files.paths.length) ? (
          <View style={[styles.sectionBorder, { borderTopColor: theme.tokens.border.subtle }]}>
            <Text style={[styles.heading, { color: theme.tokens.text.muted }]} accessibilityRole="header">
              {m.mention_files_heading().toUpperCase()}
            </Text>
            {files.error ? (
              <Text style={[styles.note, { color: theme.tokens.status.error }]}>{files.error}</Text>
            ) : !trimmed ? (
              <Text style={[styles.note, { color: theme.tokens.text.muted }]}>{m.mention_files_hint()}</Text>
            ) : files.loading ? (
              <Text style={[styles.note, { color: theme.tokens.text.muted }]}>{m.native_mention_loading()}</Text>
            ) : !files.paths.length ? (
              <Text style={[styles.note, { color: theme.tokens.text.muted }]}>{m.native_mention_empty()}</Text>
            ) : files.paths.map((path) => {
              const { dir, file } = splitFilePath(path);
              return (
                <Pressable
                  key={path}
                  onPress={() => { haptic.selection(); onPickFile?.(path); }}
                  style={({ pressed }) => [styles.fileRow, pressed && { backgroundColor: theme.tokens.bg.hover }]}
                  accessibilityRole="button"
                  accessibilityLabel={`@${path}`}
                >
                  <View style={styles.leadingSlot}>
                    <Icon name="FileText" size={14} color={theme.tokens.text.muted} />
                  </View>
                  <Text style={[styles.fileName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{file}</Text>
                  {dir ? (
                    <Text style={[styles.fileDir, { color: theme.tokens.text.muted }]} numberOfLines={1}>{dir}</Text>
                  ) : null}
                </Pressable>
              );
            })}
          </View>
        ) : null}
        {offlineMachines.length ? (
          <View style={[styles.sectionBorder, { borderTopColor: theme.tokens.border.subtle }]}>
            <Text style={[styles.offlineNote, { color: theme.tokens.text.muted }]}>
              {m.mention_machines_offline({ machines: offlineMachines.join(', ') })}
            </Text>
          </View>
        ) : null}
      </ScrollView>
    </Animated.View>
  );
}

/** Bandeja de chips em pílula óptica acima do campo no compositor do Assistente. */
export function SessionMentionTray({
  mentions,
  disabled,
  onRemove,
}: {
  mentions: readonly AssistantSessionMention[];
  disabled?: boolean;
  onRemove: (target: string) => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  if (!mentions.length) return null;
  const entering = reduced ? undefined : FadeIn.duration(160).easing(EASE_OUT);
  const exiting = reduced ? undefined : FadeOut.duration(110).easing(EASE_OUT);
  const layout = reduced ? undefined : LinearTransition.duration(160).easing(EASE_OUT);
  return (
    <View style={styles.tray} accessibilityLabel={m.mention_tray_aria()}>
      {mentions.map((item) => {
        const label = mentionChipLabel(item);
        const place = item.machine_label?.trim() || item.machine?.trim() || '';
        const dotCol = machineDotColor(item.machine, item.machine_label, theme.tokens.accent.base);
        return (
          <Animated.View
            key={item.target}
            entering={entering}
            exiting={exiting}
            layout={layout}
            style={[styles.chip, { backgroundColor: theme.tokens.fillSubtle, borderColor: theme.tokens.border.subtle }]}
          >
            <View style={[styles.chipDot, { backgroundColor: dotCol }]} />
            <Text style={[styles.chipName, { color: theme.tokens.accent.base }]} numberOfLines={1}>{item.name}</Text>
            {place ? (
              <Text style={[styles.chipPlace, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{`· ${place}`}</Text>
            ) : null}
            <Pressable
              onPress={() => { haptic.light(); onRemove(item.target); }}
              disabled={disabled}
              hitSlop={12}
              style={styles.chipClose}
              accessibilityRole="button"
              accessibilityLabel={m.mention_remove({ name: label })}
            >
              <Icon name="X" size={12} color={theme.tokens.text.secondary} />
            </Pressable>
          </Animated.View>
        );
      })}
    </View>
  );
}

/** Mini-cartão Peek ao tocar numa pílula de menção na conversa (Estilo A aprovado). */
export function SessionMentionPeekCard({
  mention,
  hostServerId,
  identities: providedIdentities,
  onOpen,
  onClose,
}: {
  mention: Pick<AssistantSessionMention, 'target' | 'name' | 'machine' | 'machine_label'>;
  hostServerId?: string;
  identities?: ReadonlyMap<string, string>;
  onOpen?: (target: string) => void;
  onClose: () => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const rows = useSessions((s) => s.rows);
  const tags = useSessions((s) => s.tags);
  const servers = useServers((s) => s.servers);
  const { identities: fetchedIdentities } = useIdentities(providedIdentities ? [] : servers);
  const identities = providedIdentities ?? fetchedIdentities;

  const live = useMemo(() => {
    const serverById = new Map(servers.map((s) => [s.id, s]));
    const resolved = hostServerId
      ? sessionTarget(mention.target, hostServerId, hostServerId, identities)
      : null;
    // Resolve a identidade canônica da máquina antes de procurar a sessão (nunca por rótulo repetido).
    let expectedServerId: string | null = resolved?.serverId ?? null;
    if (!expectedServerId && mention.machine) {
      for (const [srvId, machineId] of identities) {
        if (machineId === mention.machine) { expectedServerId = srvId; break; }
      }
      if (!expectedServerId && serverById.has(mention.machine)) {
        expectedServerId = mention.machine;
      }
    }
    const found = expectedServerId
      ? rows.find((r) => r.state !== 'dead' && !r.outside && r.name === mention.name && r.serverId === expectedServerId)
      : undefined;
    if (!found) return null;
    const srv = serverById.get(found.serverId);
    const place = srv ? machineLabel(srv, tags?.[srv.id] ?? null) : (mention.machine_label ?? mention.machine ?? '');
    const st = stateLabel(found.state) ?? m.mention_state_idle();
    const desc = shortDescription(found.cwd, found.description, found.pair_task);
    return { place, state: found.state, stateText: st, desc };
  }, [rows, servers, tags, mention, hostServerId, identities]);

  const place = live?.place || mention.machine_label?.trim() || mention.machine?.trim() || '';
  const stateText = live ? live.stateText : m.mention_peek_closed();
  const stateColor = live?.state === 'working'
    ? theme.tokens.status.success
    : live?.state === 'awaiting_input'
      ? theme.tokens.status.waiting
      : theme.tokens.text.muted;
  const meta = place ? `${place} · ${stateText}` : stateText;
  const dotCol = machineDotColor(mention.machine, place, theme.tokens.accent.base);
  const canOpen = Boolean(onOpen) && (Boolean(live) || mention.target.includes('::'));
  const entering = reduced ? undefined : FadeInDown.duration(160).easing(EASE_OUT);
  const exiting = reduced ? undefined : FadeOutDown.duration(110).easing(EASE_OUT);

  return (
    <Animated.View
      entering={entering}
      exiting={exiting}
      style={[styles.peekCard, { backgroundColor: superficie(theme, 0.96), borderColor: theme.tokens.border.subtle }]}
    >
      <View style={styles.peekTop}>
        <View style={[styles.chipDot, { backgroundColor: dotCol }]} />
        <Text style={[styles.peekName, { color: theme.tokens.text.primary }]} numberOfLines={1}>{mention.name}</Text>
        <View style={[styles.peekBadge, { backgroundColor: theme.tokens.fillSubtle, borderColor: theme.tokens.border.subtle }]}>
          <Text style={[styles.peekBadgeText, { color: stateColor }]} numberOfLines={1}>{meta}</Text>
        </View>
      </View>
      {live?.desc ? (
        <Text style={[styles.peekDesc, { color: theme.tokens.text.muted }]} numberOfLines={2}>{live.desc}</Text>
      ) : null}
      <View style={styles.peekActions}>
        <Pressable
          onPress={() => { haptic.light(); onClose(); onOpen?.(mention.target); }}
          disabled={!canOpen}
          style={({ pressed }) => [
            styles.peekOpenBtn,
            { backgroundColor: theme.tokens.accent.base, opacity: !canOpen ? 0.45 : pressed ? 0.85 : 1 },
          ]}
          accessibilityRole="button"
          accessibilityLabel={m.mention_open_session({ name: mentionChipLabel(mention) })}
        >
          <Icon name="ExternalLink" size={13} color={theme.ink.onAccent} />
          <Text style={[styles.peekOpenText, { color: theme.ink.onAccent }]}>{m.assistant_open_session()}</Text>
        </Pressable>
        <Pressable
          onPress={() => { haptic.selection(); onClose(); }}
          hitSlop={10}
          style={styles.peekCloseBtn}
          accessibilityRole="button"
          accessibilityLabel={m.mention_peek_close()}
        >
          <Text style={[styles.peekCloseText, { color: theme.tokens.text.muted }]}>{m.mention_peek_close()}</Text>
        </Pressable>
      </View>
    </Animated.View>
  );
}

function InlineMentionPill({
  mention,
  active,
  onPress,
}: {
  mention: AssistantSessionMention;
  active: boolean;
  onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const press = usePressScale();
  const label = mentionChipLabel(mention);
  const place = mention.machine_label?.trim() || mention.machine?.trim() || '';
  const dotCol = machineDotColor(mention.machine, mention.machine_label, theme.tokens.accent.base);
  return (
    <Animated.View style={press.style}>
      <Pressable
        onPressIn={press.onPressIn}
        onPressOut={press.onPressOut}
        onPress={() => { haptic.light(); onPress(); }}
        hitSlop={6}
        style={[
          styles.inlineChip,
          {
            backgroundColor: theme.tokens.accent.dim,
            borderColor: active ? theme.tokens.accent.base : `${theme.tokens.accent.base}42`,
          },
        ]}
        accessibilityRole="button"
        accessibilityLabel={m.mention_open_session({ name: label })}
      >
        <View style={[styles.machineDot, { backgroundColor: dotCol }]} />
        <Text style={[styles.inlineChipName, { color: theme.tokens.accent.base }]} numberOfLines={1}>{mention.name}</Text>
        {place ? (
          <Text style={[styles.inlineChipPlace, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{`· ${place}`}</Text>
        ) : null}
        <Text style={[styles.inlineChipArrow, { color: theme.tokens.accent.base }]}>↗</Text>
      </Pressable>
    </Animated.View>
  );
}

/** Corpo de mensagem do dono com pílulas amigáveis (Estilo A): preserva links acionáveis e quebras de linha. */
export function MentionInlineBody({
  text,
  mentions,
  serverId,
  onOpenSession,
}: {
  text: string;
  mentions: readonly AssistantSessionMention[];
  serverId?: string;
  onOpenSession?: (target: string) => void;
}) {
  const { theme } = useUnistyles();
  const [peekTarget, setPeekTarget] = useState<string | null>(null);
  const lines = useMemo(() => text.split('\n').map((line) => splitMentionSegments(line, mentions)), [text, mentions]);
  const peekMention = useMemo(() => mentions.find((item) => item.target === peekTarget) ?? null, [mentions, peekTarget]);
  return (
    <View style={styles.bubbleStack}>
      {lines.map((segments, lineIdx) => (
        <View key={lineIdx} style={styles.bubbleWrap}>
          {segments.map((seg, i) => {
            if (seg.kind === 'text') {
              const trimmed = seg.text.trim();
              return trimmed
                ? <InlineText key={i} plain selectable={false} style={[styles.bubbleText, { color: theme.tokens.text.primary }]}>{trimmed}</InlineText>
                : null;
            }
            const target = seg.mention.target;
            return (
              <InlineMentionPill
                key={`${target}-${i}`}
                mention={seg.mention}
                active={peekTarget === target}
                onPress={() => setPeekTarget((cur) => (cur === target ? null : target))}
              />
            );
          })}
        </View>
      ))}
      {peekMention ? (
        <SessionMentionPeekCard
          mention={peekMention}
          hostServerId={serverId}
          onOpen={onOpenSession}
          onClose={() => setPeekTarget(null)}
        />
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  list: {
    maxHeight: 240,
    borderWidth: 1,
    borderRadius: theme.base.radius.lg,
    marginBottom: theme.base.space[1.5],
  },
  listContent: {
    padding: theme.base.space[1],
    gap: theme.base.space[0.5],
  },
  heading: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
    letterSpacing: 0.4,
    paddingHorizontal: theme.base.space[2],
    paddingTop: theme.base.space[1.5],
    paddingBottom: theme.base.space[1],
  },
  row: {
    minHeight: 48,
    flexDirection: 'row',
    alignItems: 'flex-start',
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1.5],
    gap: theme.base.space[2],
  },
  leadingSlot: {
    width: 18,
    height: 20,
    alignItems: 'center',
    justifyContent: 'center',
  },
  rowBody: {
    flex: 1,
    minWidth: 0,
    gap: theme.base.space[0.5],
  },
  rowTop: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  name: {
    flexShrink: 1,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  machinePill: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[1.5],
    paddingVertical: 1,
    maxWidth: '46%',
  },
  machineDot: {
    width: 5,
    height: 5,
    borderRadius: theme.base.radius.full,
  },
  machineText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  machineInline: {
    fontSize: theme.base.text.xs,
    flexShrink: 1,
  },
  stateText: {
    marginLeft: 'auto',
    fontSize: theme.base.text.xs,
  },
  desc: {
    fontSize: theme.base.text.xs,
  },
  note: {
    fontSize: theme.base.text.xs,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[2],
  },
  offlineNote: {
    fontSize: theme.base.text.xs,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1.5],
  },
  sectionBorder: {
    borderTopWidth: 1,
    marginTop: theme.base.space[1],
    paddingTop: theme.base.space[1],
  },
  fileRow: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    borderRadius: theme.base.radius.md,
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[2],
  },
  modelTitle: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    paddingHorizontal: theme.base.space[2],
    paddingTop: theme.base.space[1.5],
    paddingBottom: theme.base.space[1],
  },
  // Largura fixa: as contas começam juntas.
  modelAgent: {
    width: 88,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  modelAccount: {
    flex: 1,
    fontSize: theme.base.text.sm,
  },
  modelPct: {
    fontSize: theme.base.text.xs,
    fontVariant: ['tabular-nums'],
  },
  fileName: {
    flexShrink: 0,
    maxWidth: '55%',
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  fileDir: {
    flex: 1,
    fontSize: theme.base.text.xs,
  },
  tray: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    gap: theme.base.space[1.5],
    paddingBottom: theme.base.space[1.5],
  },
  chip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    height: CHIP_H,
    paddingLeft: pillInsetIcon(CHIP_H, 6),
    paddingRight: pillInsetIcon(CHIP_H, 20),
    borderRadius: CHIP_H / 2,
    borderWidth: 1,
    maxWidth: '100%',
  },
  chipDot: {
    width: 6,
    height: 6,
    borderRadius: theme.base.radius.full,
  },
  chipName: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
    flexShrink: 1,
  },
  chipPlace: {
    fontSize: theme.base.text.xs,
    flexShrink: 1,
  },
  chipClose: {
    width: 20,
    height: 20,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
  },
  bubbleStack: {
    gap: theme.base.space[2],
  },
  bubbleWrap: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: theme.base.space[1],
  },
  bubbleText: {
    fontSize: theme.base.text.base * theme.conversa.texto,
  },
  inlineChip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    height: 25,
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  inlineChipName: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  inlineChipPlace: {
    fontSize: theme.base.text.xs,
  },
  inlineChipArrow: {
    fontSize: theme.base.text.xs,
    opacity: 0.7,
  },
  peekCard: {
    borderRadius: theme.base.radius.lg,
    borderWidth: 1,
    padding: theme.base.space[3],
    gap: theme.base.space[1.5],
  },
  peekTop: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  peekName: {
    flexShrink: 1,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
  peekBadge: {
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
    paddingHorizontal: theme.base.space[1.5],
    paddingVertical: 1,
  },
  peekBadgeText: {
    fontSize: theme.base.text.xs,
  },
  peekDesc: {
    fontSize: theme.base.text.xs,
  },
  peekActions: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    marginTop: theme.base.space[0.5],
  },
  peekOpenBtn: {
    minHeight: 36,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  peekOpenText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  peekCloseBtn: {
    minHeight: 36,
    paddingHorizontal: theme.base.space[2],
    justifyContent: 'center',
  },
  peekCloseText: {
    fontSize: theme.base.text.xs,
  },
}));
