import { memo, useEffect, useMemo, useState } from 'react';
import { Modal, Pressable, ScrollView, Switch, Text, View, useWindowDimensions } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  buildCoordinationFeed,
  isFallenSession,
  isInternalCoordReply,
  isUpdateCoordReply,
  linkedChildrenForParent,
  needsCoordPrefixBuffer,
  stripInternalCoordPrefix,
  stripUpdateCoordPrefix,
  SUBAGENT_CHANNEL,
  waitsForUser,
  type AggSession,
  type ChatEvent,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServerIdents } from '../stores/serverIdents';
import { useSessions } from '../stores/sessions';
import { useCoordinationBeta } from '../stores/coordinationBeta';
import { Icon } from '../ui/Icon';
import { StateDot } from '../ui/StateDot';
import { haptic } from '../ui/haptics';
import { superficie } from '../theme/superficie';
import { mkMarkdownStyle } from './AssistantBubble';
import { onMarkdownLinkPress } from './openTextLink';

type CoordTab = { kind: 'all' } | { kind: 'updates' } | { kind: 'messages' } | { kind: 'notices' } | { kind: 'child'; name: string };

function formatClock(ts: number | null | undefined): string | null {
  if (!ts || ts <= 0) return null;
  const d = new Date(ts * 1000);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function updateChipLabel(ts: number | null | undefined, body: string, ordinal: number): string {
  const clock = formatClock(ts);
  const firstLine = body.replace(/\s+/g, ' ').trim();
  const short = firstLine.length > 26 ? `${firstLine.slice(0, 25).trimEnd()}…` : firstLine;
  if (clock && short) return `${clock} · ${short}`;
  if (clock) return clock;
  if (short) return short;
  return `#${ordinal}`;
}

function noticeSource(from: string): string {
  if (from.startsWith('plugin ')) return m.coord_panel_notice_plugin({ name: from.slice(7) });
  if (from.startsWith('vigia ')) return m.coord_panel_notice_watch({ name: from.slice(6) });
  if (from.startsWith(`${SUBAGENT_CHANNEL} `)) return m.coord_panel_notice_subagent({ name: from.slice(SUBAGENT_CHANNEL.length + 1) });
  return `Hangar · ${from}`;
}

// Encerrada não pede nada: só a que caiu ou parou com problema conta como erro.
const isOpen = (row: AggSession | undefined): row is AggSession => !!row && row.state !== 'dead';
const hasFailed = (row: AggSession) => isFallenSession(row) || (isOpen(row) && Boolean(row.problema));
const isAsking = (row: AggSession) => isOpen(row) && waitsForUser(row);

function childStateLabel(live: AggSession | undefined): string {
  if (live && hasFailed(live)) return m.coord_panel_state_error();
  if (!isOpen(live)) return m.coord_panel_state_closed();
  if (waitsForUser(live)) return m.coord_panel_state_question();
  if (live.state === 'idle') return m.coord_panel_state_ready();
  return m.coord_panel_state_working();
}

// A troca de nome feita no app não deixa rastro na conversa do pai: quem diz que é a mesma filha é a conversa dela.
// ponytail: só em memória; a troca feita com o app fechado continua em duas abas.
const lastNames = new Map<string, string>();
const renamedByParent = new Map<string, ReadonlyMap<string, string>>();
const NO_RENAMES: ReadonlyMap<string, string> = new Map();

function trackRenames(parent: string, children: readonly { displayName: string; row: AggSession }[]): ReadonlyMap<string, string> {
  for (const { displayName, row } of children) {
    if (!row.jsonl) continue;
    const key = `${row.serverId}::${row.jsonl}`;
    const before = lastNames.get(key);
    lastNames.set(key, displayName);
    if (!before || before === displayName) continue;
    const next = new Map<string, string>(renamedByParent.get(parent)).set(before, displayName);
    next.delete(displayName);
    renamedByParent.set(parent, next);
  }
  return renamedByParent.get(parent) ?? NO_RENAMES;
}

const FEED_LINES = 10;

// Estimativa pela largura: o aviso de linhas do sistema não conta as cortadas nas duas plataformas.
function feedLines(text: string, width: number): number {
  const perLine = Math.max(20, Math.floor((width - 80) / 6.5));
  return text.split('\n').reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / perLine)), 0);
}

/** Texto do feed: o longo começa cortado, e só ele ganha o "Ver mais". */
const FeedText = memo(function FeedText({ text, color, whole, width }: { text: string; color: string; whole: boolean; width: number }) {
  const { theme } = useUnistyles();
  const [expanded, setExpanded] = useState(false);
  const long = !whole && feedLines(text, width) > FEED_LINES;
  return (
    <>
      <Text style={[styles.entryText, { color }]} numberOfLines={long && !expanded ? FEED_LINES : undefined}>{text}</Text>
      {long ? (
        <Pressable onPress={() => setExpanded((v) => !v)} style={styles.feedMore} accessibilityRole="button" accessibilityState={{ expanded }}>
          <Text style={[styles.openSessionText, { color: theme.tokens.accent.base }]}>{expanded ? m.coord_feed_less() : m.coord_feed_more()}</Text>
        </Pressable>
      ) : null}
    </>
  );
});

/**
 * Pílula flutuante discreta no canto inferior esquerdo + folha inferior com abas
 * (Atualizações, Recados, Avisos, Todas e cada filha), boletins em Markdown, linha do tempo bilateral
 * com selos Recado/Retorno e interruptor "Mostrar tudo na conversa".
 */
export const CoordinationFloat = memo(function CoordinationFloat({
  serverId,
  sessionName,
  events,
  preview,
  running,
  automaticTurn,
  bottomInset,
  onHeight,
  hasRightFloating = false,
}: {
  serverId: string;
  sessionName: string;
  events: readonly ChatEvent[];
  preview?: string;
  running: boolean;
  /** O turno em curso foi aberto por aviso automático: a prévia dele aparece aqui, e não na conversa. */
  automaticTurn: boolean;
  bottomInset: number;
  /** Altura da pílula: a lista reserva o espaço dela no fim, para não cobrir a última linha. */
  onHeight: (height: number) => void;
  hasRightFloating?: boolean;
}) {
  const { theme } = useUnistyles();
  const mdStyle = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const { height: windowH, width: windowW } = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [selectedTab, setSelectedTab] = useState<CoordTab>({ kind: 'all' });
  const [tabTouched, setTabTouched] = useState(false);
  const [selectedUpdateId, setSelectedUpdateId] = useState<string | null>(null);

  const sessionKey = `${serverId}::${sessionName}`;
  useEffect(() => {
    setOpen(false);
    setSelectedTab({ kind: 'all' });
    setTabTouched(false);
    setSelectedUpdateId(null);
  }, [sessionKey]);

  const showAll = useCoordinationBeta((s) => Boolean(s.showAllBySession[sessionKey]));
  const toggleShowAll = useCoordinationBeta((s) => s.toggleShowAll);

  const identByServer = useServerIdents();

  const rows = useSessions((s) => s.rows);
  const liveChildren = useMemo(
    () =>
      linkedChildrenForParent(
        rows,
        { serverId, serverIdent: identByServer.get(serverId) ?? null, name: sessionName },
        identByServer,
      ),
    [rows, serverId, sessionName, identByServer],
  );

  const liveNamesKey = liveChildren.map((c) => c.displayName).join('\0');
  const knownSet = useMemo(
    () => new Set(liveNamesKey ? liveNamesKey.split('\0') : []),
    [liveNamesKey],
  );
  const renamed = useMemo(() => trackRenames(sessionKey, liveChildren), [sessionKey, liveChildren]);
  const { items, updates, hiddenCount, directCount, noticeCount } = useMemo(
    () => buildCoordinationFeed(events, knownSet, showAll ? undefined : running, renamed),
    [events, knownSet, showAll, running, renamed],
  );
  const openNamesKey = liveChildren.filter((c) => isOpen(c.row)).map((c) => c.displayName).join('\0');

  const childNames = useMemo(() => {
    const names = new Set<string>(liveNamesKey ? liveNamesKey.split('\0') : []);
    for (const item of items) {
      if (item.child) names.add(item.child);
    }
    const openNames = new Set(openNamesKey.split('\0'));
    return [...names].sort((a, b) => Number(openNames.has(b)) - Number(openNames.has(a)) || a.localeCompare(b));
  }, [liveNamesKey, openNamesKey, items]);

  const streamingUpdateLive = Boolean(preview && isUpdateCoordReply(preview));
  const visible = liveChildren.length > 0 || items.length > 0 || updates.length > 0 || streamingUpdateLive;
  // Escondida ou desmontada, ela devolve o espaço; à vista, quem informa a altura é o `onLayout`.
  useEffect(() => (visible ? () => onHeight(0) : undefined), [visible, onHeight]);
  if (!visible) return null;

  const liveByName = new Map(liveChildren.map((c) => [c.displayName, c.row]));
  const liveActive = liveChildren.filter((c) => isOpen(c.row));
  const errorChild = liveChildren.find((c) => hasFailed(c.row));
  const errorCount = liveChildren.filter((c) => hasFailed(c.row)).length;
  const questionChild = liveChildren.find((c) => isAsking(c.row));
  const questionCount = liveChildren.filter((c) => isAsking(c.row)).length;
  const workingChildren = liveChildren.filter((c) => c.row.state === 'working');
  const alertTarget = errorChild?.displayName ?? questionChild?.displayName ?? null;

  // Sessão sem filhas que só recebeu avisos: a pílula conta os avisos.
  const onlyNotices = childNames.length === 0 && noticeCount > 0 && hiddenCount === noticeCount;
  const primaryText = onlyNotices
    ? (noticeCount === 1 ? m.coord_pill_notices_one() : m.coord_pill_notices_many({ n: String(noticeCount) }))
    : liveActive.length === 0
    ? m.coord_pill_history()
    : liveActive.length === 1
      ? m.coord_pill_children_one()
      : m.coord_pill_children_many({ n: String(liveActive.length) });

  let signalText = '';
  let signalColor = theme.tokens.accent.base;
  if (errorCount > 0) {
    signalText = errorCount === 1 ? m.coord_pill_error_one() : m.coord_pill_error_many({ n: String(errorCount) });
    signalColor = theme.tokens.status.error;
  } else if (questionCount > 0) {
    signalText = questionCount === 1 ? m.coord_pill_question_one() : m.coord_pill_question_many({ n: String(questionCount) });
    signalColor = theme.tokens.status.warning;
  } else if (workingChildren.length > 0) {
    signalText = workingChildren.length === 1
      ? m.coord_pill_working_one()
      : m.coord_pill_working_many({ n: String(workingChildren.length) });
    signalColor = theme.tokens.accent.base;
  }

  const pillUpdatesCount = updates.length + (streamingUpdateLive ? 1 : 0);
  const updatesPillText = pillUpdatesCount === 1
    ? m.coord_pill_updates_one()
    : pillUpdatesCount > 1
      ? m.coord_pill_updates_many({ n: String(pillUpdatesCount) })
      : '';

  const statText = showAll
    ? m.coord_pill_all_visible()
    : hiddenCount > 0 && !onlyNotices
      ? (hiddenCount === 1 ? m.coord_pill_messages_one() : m.coord_pill_messages_many({ n: String(hiddenCount) }))
      : '';

  const horizontalSafe = insets.left + insets.right;
  const pillMaxW = hasRightFloating
    ? Math.max(150, windowW - horizontalSafe - 104)
    : Math.max(180, windowW - horizontalSafe - 48);
  const compactPill = hasRightFloating && pillMaxW < 310;
  const showUpdatesSegment = !compactPill && Boolean(updatesPillText) && pillMaxW >= 290;
  const showStatSegment = !compactPill && Boolean(statText) && (showUpdatesSegment ? pillMaxW >= 390 : pillMaxW >= 260);
  const pillA11y = [m.coord_panel_title(), primaryText, signalText, updatesPillText, statText].filter(Boolean).join(', ');

  const activeTab: CoordTab = selectedTab.kind === 'child' && !childNames.includes(selectedTab.name)
    ? { kind: 'all' }
    : selectedTab;
  const selectedUpdate = (selectedUpdateId ? updates.find((u) => u.id === selectedUpdateId) : undefined) ?? updates[0];

  const visibleItems = activeTab.kind === 'child'
    ? items.filter((i) => i.child === activeTab.name)
    : activeTab.kind === 'messages'
      ? items.filter((i) => i.kind === 'direct_from_child')
      : activeTab.kind === 'notices'
        // Os avisos se acumulam: o mais recente vem primeiro, como nos boletins.
        ? items.filter((i) => i.kind === 'notice').reverse()
      : activeTab.kind === 'all'
        ? items
        : [];
  const selectedLive = activeTab.kind === 'child' ? liveByName.get(activeTab.name) : undefined;
  const streamingInternal = activeTab.kind === 'all' && Boolean(preview
    && (isInternalCoordReply(preview) || (automaticTurn && !isUpdateCoordReply(preview) && !needsCoordPrefixBuffer(preview))));
  const streamingUpdate = activeTab.kind === 'updates' && streamingUpdateLive;

  const subTarget = selectedLive ?? (activeTab.kind === 'all' ? (errorChild?.row ?? questionChild?.row) : undefined);
  let subDotColor = theme.tokens.status.success;
  let subText = '';
  if (activeTab.kind === 'child') {
    subText = childStateLabel(selectedLive);
    subDotColor = selectedLive && hasFailed(selectedLive)
      ? theme.tokens.status.error
      : !isOpen(selectedLive)
        ? theme.tokens.text.muted
        : waitsForUser(selectedLive)
          ? theme.tokens.status.warning
          : selectedLive.state === 'idle'
            ? theme.tokens.status.success
            : theme.tokens.accent.base;
  } else if (activeTab.kind === 'messages') {
    subText = m.coord_panel_status_messages_only();
    subDotColor = theme.tokens.accent.base;
  } else if (activeTab.kind === 'notices') {
    subText = m.coord_panel_status_notices();
    subDotColor = theme.tokens.accent.base;
  } else if (errorChild) {
    subText = m.coord_panel_status_child_error({ name: errorChild.displayName });
    subDotColor = theme.tokens.status.error;
  } else if (liveActive.length === 0) {
    subText = m.coord_panel_status_closed_all();
    subDotColor = theme.tokens.text.muted;
  } else if (questionChild) {
    subText = m.coord_panel_status_child_question({ name: questionChild.displayName });
    subDotColor = theme.tokens.status.warning;
  } else if (workingChildren.length > 0) {
    subText = workingChildren.length === 1
      ? m.coord_panel_status_child_working({ name: workingChildren[0].displayName })
      : m.coord_pill_working_many({ n: String(workingChildren.length) });
    subDotColor = theme.tokens.accent.base;
  } else {
    subText = liveActive.length === 1
      ? m.coord_panel_status_ready_one()
      : m.coord_panel_status_ready_many({ n: String(liveActive.length) });
    subDotColor = theme.tokens.status.success;
  }

  const headerMeta = showAll
    ? m.coord_pill_all_visible()
    : hiddenCount === 1
      ? m.coord_panel_hidden_one()
      : hiddenCount > 1
        ? m.coord_panel_hidden_many({ n: String(hiddenCount) })
        : '';

  const openPanel = () => {
    haptic.light();
    if (alertTarget) {
      setSelectedTab({ kind: 'child', name: alertTarget });
    } else if (!tabTouched && pillUpdatesCount > 0) {
      setSelectedTab({ kind: 'updates' });
    } else if (!tabTouched && onlyNotices) {
      setSelectedTab({ kind: 'notices' });
    }
    setOpen(true);
  };

  const selectTab = (next: CoordTab) => {
    haptic.selection();
    setSelectedTab(next);
    setTabTouched(true);
  };

  const totalEntries = visibleItems.length + (streamingInternal && preview ? 1 : 0);

  return (
    <>
      <View
        style={[
          styles.anchor,
          { bottom: bottomInset + theme.base.space[3], left: theme.base.space[6] + insets.left },
        ]}
        pointerEvents="box-none"
        onLayout={(e) => onHeight(e.nativeEvent.layout.height)}
      >
        <Pressable
          onPress={openPanel}
          hitSlop={{ top: 6, bottom: 6, left: 6, right: 6 }}
          accessibilityRole="button"
          accessibilityLabel={pillA11y}
          style={[
            styles.pill,
            {
              maxWidth: pillMaxW,
              backgroundColor: superficie(theme, 0.96),
              borderColor: errorCount > 0
                ? theme.tokens.status.error
                : questionCount > 0
                  ? theme.tokens.status.warning
                  : theme.tokens.border.default,
            },
          ]}
        >
          <Icon name="Users" size={14} color={theme.tokens.text.primary} />
          <Text style={[styles.pillText, { color: theme.tokens.text.primary }]} numberOfLines={1}>
            {primaryText}
          </Text>
          {signalText ? (
            <View style={styles.pillSignal}>
              {errorCount > 0 ? (
                <Icon name="TriangleAlert" size={13} color={signalColor} />
              ) : questionCount > 0 ? (
                <Icon name="CircleHelp" size={13} color={signalColor} />
              ) : (
                <View style={[styles.dot, { backgroundColor: signalColor }]} />
              )}
              {!compactPill ? (
                <Text style={[styles.pillSignalText, { color: signalColor }]} numberOfLines={1}>
                  {signalText}
                </Text>
              ) : null}
            </View>
          ) : null}
          {showUpdatesSegment ? (
            <>
              <View style={[styles.divider, { backgroundColor: theme.tokens.border.default }]} />
              <View style={styles.pillSignal}>
                <Icon name="Sparkles" size={12} color={theme.tokens.accent.base} />
                <Text style={[styles.pillSignalText, { color: theme.tokens.accent.base }]} numberOfLines={1}>
                  {updatesPillText}
                </Text>
              </View>
            </>
          ) : null}
          {showStatSegment ? (
            <>
              <View style={[styles.divider, { backgroundColor: theme.tokens.border.default }]} />
              <View style={styles.pillStat}>
                <Icon name={showAll ? 'Eye' : 'EyeOff'} size={13} color={theme.tokens.text.secondary} />
                <Text style={[styles.pillStatText, { color: theme.tokens.text.secondary }]} numberOfLines={1}>
                  {statText}
                </Text>
              </View>
            </>
          ) : null}
          {!compactPill ? <Icon name="ChevronUp" size={13} color={theme.tokens.text.secondary} /> : null}
        </Pressable>
      </View>

      <Modal visible={open} transparent statusBarTranslucent animationType="slide" onRequestClose={() => setOpen(false)}>
        <View style={styles.backdrop}>
          <Pressable style={StyleSheet.absoluteFill} onPress={() => setOpen(false)} accessibilityLabel={m.native_close()} />
          <View
            style={[
              styles.sheet,
              {
                maxHeight: Math.min(Math.round(windowH * 0.86), Math.max(240, windowH - insets.top)),
                paddingLeft: insets.left,
                paddingRight: insets.right,
                backgroundColor: theme.tokens.bg.elevated,
                borderColor: theme.tokens.border.default,
              },
            ]}
          >
            <View style={[styles.handle, { backgroundColor: theme.tokens.border.default }]} />
            <View style={styles.sheetHeader}>
              <View style={styles.headerTitleRow}>
                <Icon name="Users" size={16} color={theme.tokens.text.primary} />
                <Text style={[styles.sheetTitle, { color: theme.tokens.text.primary }]}>{m.coord_panel_title()}</Text>
              </View>
              <View style={styles.headerRight}>
                {headerMeta ? (
                  <Text style={[styles.headerMeta, { color: theme.tokens.text.secondary }]} numberOfLines={1}>
                    {headerMeta}
                  </Text>
                ) : null}
                <Pressable
                  onPress={() => setOpen(false)}
                  style={styles.closeBtn}
                  accessibilityRole="button"
                  accessibilityLabel={m.native_close()}
                >
                  <Icon name="X" size={18} color={theme.tokens.text.secondary} />
                </Pressable>
              </View>
            </View>

            <ScrollView
              horizontal
              showsHorizontalScrollIndicator={false}
              style={[styles.tabsBar, { borderBottomColor: theme.tokens.border.subtle }]}
              contentContainerStyle={styles.tabsContent}
            >
              <Pressable
                onPress={() => selectTab({ kind: 'updates' })}
                accessibilityRole="tab"
                accessibilityState={{ selected: activeTab.kind === 'updates' }}
                style={[
                  styles.tab,
                  { borderBottomColor: activeTab.kind === 'updates' ? theme.tokens.accent.base : 'transparent' },
                ]}
              >
                <Icon
                  name="Sparkles"
                  size={13}
                  color={activeTab.kind === 'updates' ? theme.tokens.accent.base : theme.tokens.text.secondary}
                />
                <Text
                  style={[
                    styles.tabText,
                    { color: activeTab.kind === 'updates' ? theme.tokens.text.primary : theme.tokens.text.secondary },
                  ]}
                >
                  {m.coord_panel_tab_updates()}
                </Text>
                {pillUpdatesCount > 0 ? (
                  <View
                    style={[
                      styles.tabBadge,
                      { backgroundColor: activeTab.kind === 'updates' ? theme.tokens.accent.dim : theme.tokens.border.subtle },
                    ]}
                  >
                    <Text
                      style={[
                        styles.tabBadgeText,
                        { color: activeTab.kind === 'updates' ? theme.tokens.accent.base : theme.tokens.text.secondary },
                      ]}
                    >
                      {pillUpdatesCount}
                    </Text>
                  </View>
                ) : null}
              </Pressable>

              {([
                { kind: 'messages', label: m.coord_panel_tab_messages(), count: directCount },
                { kind: 'notices', label: m.coord_panel_tab_notices(), count: noticeCount },
                { kind: 'all', label: m.coord_panel_tab_all(), count: 0 },
              ] as const).map(({ kind, label, count }) => {
                const selected = activeTab.kind === kind;
                return (
                  <Pressable
                    key={kind}
                    onPress={() => selectTab({ kind })}
                    accessibilityRole="tab"
                    accessibilityState={{ selected }}
                    style={[styles.tab, { borderBottomColor: selected ? theme.tokens.accent.base : 'transparent' }]}
                  >
                    <Text style={[styles.tabText, { color: selected ? theme.tokens.text.primary : theme.tokens.text.secondary }]}>
                      {label}
                    </Text>
                    {count > 0 ? (
                      <View style={[styles.tabBadge, { backgroundColor: selected ? theme.tokens.accent.dim : theme.tokens.border.subtle }]}>
                        <Text style={[styles.tabBadgeText, { color: selected ? theme.tokens.accent.base : theme.tokens.text.secondary }]}>
                          {count}
                        </Text>
                      </View>
                    ) : null}
                  </Pressable>
                );
              })}

              {childNames.map((name) => {
                const live = liveByName.get(name);
                const selected = activeTab.kind === 'child' && activeTab.name === name;
                return (
                  <Pressable
                    key={name}
                    onPress={() => selectTab({ kind: 'child', name })}
                    accessibilityRole="tab"
                    accessibilityState={{ selected }}
                    style={[
                      styles.tab,
                      { borderBottomColor: selected ? theme.tokens.accent.base : 'transparent' },
                    ]}
                  >
                    {live ? <StateDot state={live.state} size={7} /> : <View style={[styles.dot, { backgroundColor: theme.tokens.text.muted }]} />}
                    <Text
                      style={[
                        styles.tabText,
                        { color: selected ? theme.tokens.text.primary : theme.tokens.text.secondary },
                      ]}
                      numberOfLines={1}
                    >
                      {name}
                    </Text>
                  </Pressable>
                );
              })}
            </ScrollView>

            {activeTab.kind === 'updates' ? (
              <ScrollView style={styles.feed} contentContainerStyle={styles.updatesContent}>
                {streamingUpdate && preview ? (
                  <View
                    style={[
                      styles.streamingCard,
                      { backgroundColor: theme.tokens.accent.dim, borderColor: theme.tokens.accent.base },
                    ]}
                  >
                    <View style={styles.headerTitleRow}>
                      <Icon name="Sparkles" size={13} color={theme.tokens.accent.base} />
                      <Text style={[styles.entryDir, { color: theme.tokens.accent.base }]}>
                        {m.coord_panel_streaming_update()}
                      </Text>
                    </View>
                    <Text style={[styles.entryText, { color: theme.tokens.text.primary }]}>
                      {stripUpdateCoordPrefix(preview)}
                    </Text>
                  </View>
                ) : null}
                {updates.length > 1 ? (
                  <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.chipsRow}>
                    {updates.map((upd, idx) => {
                      const active = selectedUpdate?.id === upd.id;
                      return (
                        <Pressable
                          key={upd.id}
                          onPress={() => { haptic.selection(); setSelectedUpdateId(idx === 0 ? null : upd.id); }}
                          accessibilityRole="tab"
                          accessibilityState={{ selected: active }}
                          hitSlop={{ top: 5, bottom: 5, left: 4, right: 4 }}
                          style={[
                            styles.updateChip,
                            {
                              borderColor: active ? theme.tokens.accent.base : theme.tokens.border.default,
                              backgroundColor: active ? theme.tokens.accent.dim : 'transparent',
                            },
                          ]}
                        >
                          <Text
                            style={[
                              styles.updateChipText,
                              { color: active ? theme.tokens.text.primary : theme.tokens.text.secondary },
                            ]}
                            numberOfLines={1}
                          >
                            {updateChipLabel(upd.ts, upd.text, updates.length - idx)}
                          </Text>
                        </Pressable>
                      );
                    })}
                  </ScrollView>
                ) : null}
                {selectedUpdate ? (
                  <View style={styles.updateBody}>
                    {formatClock(selectedUpdate.ts) ? (
                      <Text style={[styles.entryTime, { color: theme.tokens.text.muted }]}>
                        {formatClock(selectedUpdate.ts)}
                      </Text>
                    ) : null}
                    <EnrichedMarkdownText
                      markdown={selectedUpdate.text}
                      markdownStyle={mdStyle}
                      flavor="github"
                      onLinkPress={onMarkdownLinkPress}
                    />
                  </View>
                ) : !streamingUpdate ? (
                  <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>
                    {m.coord_panel_updates_empty()}
                  </Text>
                ) : null}
              </ScrollView>
            ) : (
              <>
                <View style={[styles.subhead, { borderBottomColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.5) }]}>
                  <View style={[styles.dot, { backgroundColor: subDotColor }]} />
                  <Text style={[styles.subheadText, { color: theme.tokens.text.secondary }]} numberOfLines={1}>
                    {subText}
                  </Text>
                  {subTarget ? (
                    <Pressable
                      onPress={() => {
                        setOpen(false);
                        const targetServer = subTarget.serverId || serverId;
                        router.push(`/s/${targetServer}/${encodeURIComponent(subTarget.name)}` as never);
                      }}
                      style={styles.openSessionBtn}
                      accessibilityRole="button"
                    >
                      <Text style={[styles.openSessionText, { color: theme.tokens.accent.base }]}>
                        {m.coord_panel_open_session()}
                      </Text>
                      <Icon name="ExternalLink" size={13} color={theme.tokens.accent.base} />
                    </Pressable>
                  ) : null}
                </View>

                <ScrollView style={styles.feed} contentContainerStyle={styles.feedContent}>
                  {totalEntries === 0 ? (
                    <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>
                      {activeTab.kind === 'messages'
                        ? m.coord_panel_messages_empty()
                        : activeTab.kind === 'notices' ? m.coord_panel_notices_empty() : m.coord_panel_empty()}
                    </Text>
                  ) : null}
                  {visibleItems.map((item, idx) => {
                    const isLast = idx + 1 === totalEntries;
                    const isNotice = item.kind === 'notice';
                    const isNote = item.kind === 'internal' || isNotice;
                    const isDirect = item.kind === 'direct_from_child';
                    const isReturn = item.kind === 'from_child';
                    // A filha que fechou, ou que já voltou ao trabalho, não espera mais ninguém.
                    const child = item.child ? liveByName.get(item.child) : undefined;
                    const alert = isOpen(child) && (item.alert !== 'question' || waitsForUser(child)) ? item.alert : undefined;
                    const clock = formatClock(item.ts);
                    const iconName = item.kind === 'to_child'
                      ? (item.outboundKind === 'new_session' ? 'Plus' : item.outboundKind === 'child_answer' ? 'MessageSquare' : 'ArrowRight')
                      : isDirect
                        ? (alert === 'error' ? 'TriangleAlert' : alert === 'question' ? 'CircleHelp' : 'MessageSquare')
                        : isReturn
                          ? (alert === 'error' ? 'TriangleAlert' : alert === 'question' ? 'CircleHelp' : 'ArrowLeft')
                          : isNotice ? 'Bell' : 'FileText';
                    const iconColor = alert === 'error'
                      ? theme.tokens.status.error
                      : alert === 'question'
                        ? theme.tokens.status.warning
                        : item.kind === 'to_child' || isDirect
                          ? theme.tokens.accent.base
                          : isReturn
                            ? theme.tokens.pill.idle.fg
                            : theme.tokens.text.muted;
                    const symBg = alert
                      ? superficie(theme, 0.85)
                      : item.kind === 'to_child' || isDirect
                        ? theme.tokens.accent.dim
                        : isReturn
                          ? theme.tokens.pill.idle.bg
                          : 'transparent';
                    const dirTitle = isNotice
                      ? noticeSource(item.source ?? '')
                      : isNote
                      ? m.coord_panel_dir_internal()
                      : isDirect || isReturn
                        ? `${item.child ?? ''} → ${m.coord_panel_role_coordinator()}`
                        : `${m.coord_panel_role_coordinator()} → ${item.child ?? ''}`;

                    return (
                      <View key={item.id} style={styles.entry}>
                        {!isLast ? <View style={[styles.rail, { backgroundColor: theme.tokens.border.default }]} /> : null}
                        <View
                          style={[
                            styles.sym,
                            { backgroundColor: symBg },
                            isNote && { borderWidth: 1, borderColor: theme.tokens.border.default },
                          ]}
                        >
                          <Icon name={iconName} size={12} color={iconColor} />
                        </View>
                        <View style={styles.entryCopy}>
                          <View style={styles.entryHead}>
                            <View style={styles.entryTitleWrap}>
                              <Text style={[styles.entryDir, { color: theme.tokens.text.primary }]} numberOfLines={1}>
                                {dirTitle}
                              </Text>
                              {isDirect ? (
                                <View style={[styles.kindBadge, { backgroundColor: theme.tokens.accent.dim }]}>
                                  <Text style={[styles.kindBadgeText, { color: theme.tokens.accent.base }]}>
                                    {m.coord_panel_badge_direct()}
                                  </Text>
                                </View>
                              ) : isReturn ? (
                                <View style={[styles.kindBadge, { backgroundColor: theme.tokens.pill.idle.bg }]}>
                                  <Text style={[styles.kindBadgeText, { color: theme.tokens.pill.idle.fg }]}>
                                    {m.coord_panel_badge_return()}
                                  </Text>
                                </View>
                              ) : null}
                            </View>
                            {clock ? <Text style={[styles.entryTime, { color: theme.tokens.text.muted }]}>{clock}</Text> : null}
                          </View>
                          <FeedText text={item.text} color={isNote ? theme.tokens.text.secondary : theme.tokens.text.primary}
                            whole={isNotice} width={windowW - horizontalSafe} />
                        </View>
                      </View>
                    );
                  })}
                  {streamingInternal && preview ? (
                    <View style={styles.entry}>
                      <View style={[styles.sym, { borderWidth: 1, borderColor: theme.tokens.border.default }]}>
                        <Icon name="FileText" size={12} color={theme.tokens.text.muted} />
                      </View>
                      <View style={styles.entryCopy}>
                        <Text style={[styles.entryDir, { color: theme.tokens.text.primary }]}>{m.coord_panel_streaming()}</Text>
                        <Text style={[styles.entryText, { color: theme.tokens.text.secondary }]} numberOfLines={4}>
                          {stripInternalCoordPrefix(preview)}
                        </Text>
                      </View>
                    </View>
                  ) : null}
                </ScrollView>
              </>
            )}

            <View
              style={[
                styles.footer,
                {
                  borderTopColor: theme.tokens.border.subtle,
                  paddingBottom: Math.max(theme.base.space[3], insets.bottom),
                },
              ]}
            >
              <Text style={[styles.footerLabel, { color: theme.tokens.text.primary }]}>{m.coord_panel_show_all_in_chat()}</Text>
              <Switch
                value={showAll}
                accessibilityLabel={m.coord_panel_show_all_in_chat()}
                onValueChange={() => {
                  haptic.selection();
                  toggleShowAll(sessionKey);
                }}
              />
            </View>
          </View>
        </View>
      </Modal>
    </>
  );
});

const styles = StyleSheet.create((theme) => ({
  anchor: {
    position: 'absolute',
    left: theme.base.space[6],
    zIndex: 8,
  },
  pill: {
    height: 32,
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    paddingHorizontal: theme.base.space[3],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    overflow: 'hidden',
  },
  dot: {
    width: 7,
    height: 7,
    borderRadius: theme.base.radius.full,
  },
  pillText: {
    ...theme.type.meta,
    fontWeight: theme.base.weight.medium,
    flexShrink: 1,
  },
  pillSignal: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    flexShrink: 1,
  },
  pillSignalText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.medium,
    flexShrink: 1,
  },
  divider: {
    width: 1,
    height: 12,
  },
  pillStat: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    flexShrink: 1,
  },
  pillStatText: {
    ...theme.type.caption,
    flexShrink: 1,
  },
  backdrop: {
    flex: 1,
    backgroundColor: 'rgba(0,0,0,0.35)',
    justifyContent: 'flex-end',
  },
  sheet: {
    borderTopLeftRadius: theme.base.radius.xl,
    borderTopRightRadius: theme.base.radius.xl,
    borderTopWidth: 1,
    overflow: 'hidden',
  },
  handle: {
    width: 34,
    height: 4,
    borderRadius: theme.base.radius.full,
    alignSelf: 'center',
    marginTop: theme.base.space[2],
  },
  sheetHeader: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    paddingLeft: theme.base.space[4],
    paddingRight: theme.base.space[2],
    paddingTop: theme.base.space[2],
    paddingBottom: theme.base.space[1],
  },
  headerTitleRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  sheetTitle: {
    ...theme.type.control,
  },
  headerRight: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  headerMeta: {
    ...theme.type.caption,
  },
  closeBtn: {
    minWidth: 44,
    minHeight: 44,
    alignItems: 'center',
    justifyContent: 'center',
  },
  tabsBar: {
    borderBottomWidth: 1,
    flexGrow: 0,
  },
  tabsContent: {
    paddingHorizontal: theme.base.space[3],
    gap: theme.base.space[1],
    alignItems: 'center',
  },
  tab: {
    minHeight: 44,
    minWidth: 44,
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[3],
    borderBottomWidth: 2,
  },
  tabText: {
    ...theme.type.meta,
    fontWeight: theme.base.weight.semibold,
    maxWidth: 200,
  },
  tabBadge: {
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[1.5],
    paddingVertical: 1,
  },
  tabBadgeText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.semibold,
  },
  subhead: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[4],
    borderBottomWidth: 1,
  },
  subheadText: {
    flex: 1,
    ...theme.type.caption,
  },
  openSessionBtn: {
    minHeight: 44,
    minWidth: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[1.5],
  },
  openSessionText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.semibold,
  },
  feed: {
    flexShrink: 1,
  },
  feedContent: {
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2],
  },
  updatesContent: {
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    gap: theme.base.space[3],
  },
  chipsRow: {
    gap: theme.base.space[2],
    paddingBottom: theme.base.space[1],
  },
  updateChip: {
    minHeight: 34,
    justifyContent: 'center',
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[1],
  },
  updateChipText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.medium,
  },
  updateBody: {
    gap: theme.base.space[1.5],
  },
  streamingCard: {
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    padding: theme.base.space[3],
    gap: theme.base.space[1.5],
  },
  empty: {
    textAlign: 'center',
    paddingVertical: theme.base.space[6],
    ...theme.type.meta,
  },
  entry: {
    position: 'relative',
    flexDirection: 'row',
    alignItems: 'flex-start',
    gap: theme.base.space[3],
    paddingTop: theme.base.space[2],
    paddingBottom: theme.base.space[1.5],
  },
  rail: {
    position: 'absolute',
    left: 10,
    top: 31,
    bottom: -9,
    width: 1,
  },
  sym: {
    width: 21,
    height: 21,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
  },
  entryCopy: {
    flex: 1,
    gap: theme.base.space[0.5],
  },
  entryHead: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    minHeight: 21,
    gap: theme.base.space[2],
  },
  entryTitleWrap: {
    flex: 1,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    minWidth: 0,
  },
  entryDir: {
    flexShrink: 1,
    ...theme.type.caption,
    fontWeight: theme.base.weight.semibold,
  },
  kindBadge: {
    borderRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[1.5],
    paddingVertical: 1,
  },
  kindBadgeText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.semibold,
  },
  entryTime: {
    ...theme.type.caption,
  },
  entryText: {
    ...theme.type.meta,
  },
  feedMore: {
    minHeight: 44,
    minWidth: 44,
    alignSelf: 'flex-start',
    justifyContent: 'center',
  },
  footer: {
    minHeight: 48,
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    paddingHorizontal: theme.base.space[4],
    paddingTop: theme.base.space[3],
    borderTopWidth: 1,
  },
  footerLabel: {
    ...theme.type.meta,
  },
}));
