import { memo, useEffect, useMemo, useState } from 'react';
import { Modal, Pressable, ScrollView, Switch, Text, View, useWindowDimensions } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/shallow';
import {
  buildCoordinationFeed,
  isInternalCoordReply,
  linkedChildren,
  stripInternalCoordPrefix,
  waitsForUser,
  type ChatEvent,
  type SessionInfo,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSessions } from '../stores/sessions';
import { useCoordinationBeta } from '../stores/coordinationBeta';
import { Icon } from '../ui/Icon';
import { StateDot } from '../ui/StateDot';
import { haptic } from '../ui/haptics';
import { superficie } from '../theme/superficie';

function formatClock(ts: number | null | undefined): string | null {
  if (!ts || ts <= 0) return null;
  const d = new Date(ts * 1000);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function childStateLabel(live: SessionInfo | undefined): string {
  if (!live || live.state === 'dead') return m.coord_panel_state_closed();
  if (live.problema) return m.coord_panel_state_error();
  if (waitsForUser(live)) return m.coord_panel_state_question();
  if (live.state === 'idle') return m.coord_panel_state_ready();
  return m.coord_panel_state_working();
}

/**
 * Pílula flutuante discreta no canto inferior esquerdo (24 pt da borda esquerda, alvo de toque de 44 pt,
 * preservando o gesto de voltar do iOS e os controles inferiores direitos do MessageList) + folha inferior
 * até 82% da altura com abas sublinhadas, barra de estado com "Abrir sessão" e linha do tempo bilateral.
 */
export const CoordinationFloat = memo(function CoordinationFloat({
  serverId,
  sessionName,
  events,
  preview,
  bottomInset,
  hasRightFloating = false,
}: {
  serverId: string;
  sessionName: string;
  events: readonly ChatEvent[];
  preview?: string;
  bottomInset: number;
  hasRightFloating?: boolean;
}) {
  const { theme } = useUnistyles();
  const { height: windowH, width: windowW } = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [selectedTab, setSelectedTab] = useState<string | null>(null);

  const sessionKey = `${serverId}::${sessionName}`;
  useEffect(() => {
    setOpen(false);
    setSelectedTab(null);
  }, [sessionKey]);

  const showAll = useCoordinationBeta((s) => Boolean(s.showAllBySession[sessionKey]));
  const toggleShowAll = useCoordinationBeta((s) => s.toggleShowAll);

  const liveChildren = useSessions(
    useShallow((s) => linkedChildren(s.rows, { serverId, name: sessionName })),
  );

  const knownSet = useMemo(() => new Set(liveChildren.map((c) => c.name)), [liveChildren]);
  const { items, hiddenCount } = useMemo(() => buildCoordinationFeed(events, knownSet), [events, knownSet]);

  const childNames = useMemo(() => {
    const names = new Set<string>(liveChildren.map((c) => c.name));
    for (const item of items) {
      if (item.child) names.add(item.child);
    }
    return [...names].sort((a, b) => a.localeCompare(b));
  }, [liveChildren, items]);

  if (liveChildren.length === 0 && items.length === 0) return null;

  const liveByName = new Map(liveChildren.map((c) => [c.name, c]));
  const liveActive = liveChildren.filter((c) => c.state !== 'dead');
  const errorChild = liveChildren.find((c) => c.state === 'dead' || Boolean(c.problema));
  const errorCount = liveChildren.filter((c) => c.state === 'dead' || Boolean(c.problema)).length;
  const questionChild = liveChildren.find((c) => waitsForUser(c));
  const questionCount = liveChildren.filter((c) => waitsForUser(c)).length;
  const workingChildren = liveChildren.filter((c) => c.state === 'working');
  const alertTarget = errorChild?.name ?? questionChild?.name ?? null;

  const primaryText = liveActive.length === 0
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

  const statText = showAll
    ? m.coord_pill_all_visible()
    : hiddenCount > 0
      ? (hiddenCount === 1 ? m.coord_pill_messages_one() : m.coord_pill_messages_many({ n: String(hiddenCount) }))
      : '';

  const compactPill = hasRightFloating && windowW < 410;
  const pillMaxW = hasRightFloating ? Math.max(150, windowW - 104) : Math.max(180, windowW - 48);
  const pillA11y = [m.coord_panel_title(), primaryText, signalText, statText].filter(Boolean).join(', ');

  const activeTab = selectedTab && childNames.includes(selectedTab) ? selectedTab : null;
  const visibleItems = activeTab ? items.filter((i) => i.child === activeTab) : items;
  const selectedLive = activeTab ? liveByName.get(activeTab) : undefined;
  const streamingInternal = !activeTab && Boolean(preview && isInternalCoordReply(preview));

  const subTarget = selectedLive ?? (activeTab ? undefined : (errorChild ?? questionChild));
  let subDotColor = theme.tokens.status.success;
  let subText = '';
  if (activeTab) {
    subText = childStateLabel(selectedLive);
    subDotColor = !selectedLive || selectedLive.state === 'dead'
      ? theme.tokens.text.muted
      : selectedLive.problema
        ? theme.tokens.status.error
        : waitsForUser(selectedLive)
          ? theme.tokens.status.warning
          : selectedLive.state === 'idle'
            ? theme.tokens.status.success
            : theme.tokens.accent.base;
  } else if (liveActive.length === 0) {
    subText = m.coord_panel_status_closed_all();
    subDotColor = theme.tokens.text.muted;
  } else if (errorChild) {
    subText = m.coord_panel_status_child_error({ name: errorChild.name });
    subDotColor = theme.tokens.status.error;
  } else if (questionChild) {
    subText = m.coord_panel_status_child_question({ name: questionChild.name });
    subDotColor = theme.tokens.status.warning;
  } else if (workingChildren.length > 0) {
    subText = workingChildren.length === 1
      ? m.coord_panel_status_child_working({ name: workingChildren[0].name })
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
    if (alertTarget) setSelectedTab(alertTarget);
    setOpen(true);
  };

  const totalEntries = visibleItems.length + (streamingInternal && preview ? 1 : 0);

  return (
    <>
      <View style={[styles.anchor, { bottom: bottomInset + theme.base.space[3] }]} pointerEvents="box-none">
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
          {!compactPill && statText ? (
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

      <Modal visible={open} transparent animationType="slide" onRequestClose={() => setOpen(false)}>
        <View style={styles.backdrop}>
          <Pressable style={StyleSheet.absoluteFill} onPress={() => setOpen(false)} accessibilityLabel={m.native_close()} />
          <View
            style={[
              styles.sheet,
              {
                maxHeight: Math.round(windowH * 0.82),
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
                onPress={() => { haptic.selection(); setSelectedTab(null); }}
                accessibilityRole="tab"
                accessibilityState={{ selected: !activeTab }}
                style={[
                  styles.tab,
                  { borderBottomColor: !activeTab ? theme.tokens.accent.base : 'transparent' },
                ]}
              >
                <Text style={[styles.tabText, { color: !activeTab ? theme.tokens.text.primary : theme.tokens.text.secondary }]}>
                  {m.coord_panel_tab_all()}
                </Text>
              </Pressable>
              {childNames.map((name) => {
                const live = liveByName.get(name);
                const selected = activeTab === name;
                return (
                  <Pressable
                    key={name}
                    onPress={() => { haptic.selection(); setSelectedTab(name); }}
                    accessibilityRole="tab"
                    accessibilityState={{ selected }}
                    style={[
                      styles.tab,
                      { borderBottomColor: selected ? theme.tokens.accent.base : 'transparent' },
                    ]}
                  >
                    {live ? <StateDot state={live.state} size={7} /> : <View style={[styles.dot, { backgroundColor: theme.tokens.text.muted }]} />}
                    <Text style={[styles.tabText, { color: selected ? theme.tokens.text.primary : theme.tokens.text.secondary }]} numberOfLines={1}>
                      {name}
                    </Text>
                  </Pressable>
                );
              })}
            </ScrollView>

            <View style={[styles.subhead, { borderBottomColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.5) }]}>
              <View style={[styles.dot, { backgroundColor: subDotColor }]} />
              <Text style={[styles.subheadText, { color: theme.tokens.text.secondary }]} numberOfLines={1}>
                {subText}
              </Text>
              {subTarget ? (
                <Pressable
                  onPress={() => {
                    setOpen(false);
                    router.push(`/s/${serverId}/${encodeURIComponent(subTarget.name)}` as never);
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
                <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>{m.coord_panel_empty()}</Text>
              ) : null}
              {visibleItems.map((item, idx) => {
                const isLast = idx + 1 === totalEntries;
                const isNote = item.kind === 'internal';
                const clock = formatClock(item.ts);
                const iconName = item.kind === 'to_child'
                  ? (item.outboundKind === 'new_session' ? 'Plus' : item.outboundKind === 'child_answer' ? 'MessageSquare' : 'ArrowRight')
                  : item.kind === 'from_child'
                    ? (item.alert === 'error' ? 'TriangleAlert' : item.alert === 'question' ? 'CircleHelp' : 'ArrowLeft')
                    : 'FileText';
                const iconColor = item.kind === 'to_child'
                  ? theme.tokens.accent.base
                  : item.alert === 'error'
                    ? theme.tokens.status.error
                    : item.alert === 'question'
                      ? theme.tokens.status.warning
                      : item.kind === 'from_child'
                        ? theme.tokens.text.primary
                        : theme.tokens.text.muted;
                const symBg = item.kind === 'to_child'
                  ? theme.tokens.accent.dim
                  : item.alert === 'error' || item.alert === 'question'
                    ? superficie(theme, 0.85)
                    : item.kind === 'from_child'
                      ? theme.tokens.border.subtle
                      : 'transparent';
                const dirTitle = isNote
                  ? m.coord_panel_dir_internal()
                  : item.kind === 'from_child'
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
                        <Text style={[styles.entryDir, { color: theme.tokens.text.primary }]} numberOfLines={1}>
                          {dirTitle}
                        </Text>
                        {clock ? <Text style={[styles.entryTime, { color: theme.tokens.text.muted }]}>{clock}</Text> : null}
                      </View>
                      <Text
                        style={[styles.entryText, { color: isNote ? theme.tokens.text.secondary : theme.tokens.text.primary }]}
                        numberOfLines={6}
                      >
                        {item.text}
                      </Text>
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
  },
  dot: {
    width: 7,
    height: 7,
    borderRadius: theme.base.radius.full,
  },
  pillText: {
    ...theme.type.meta,
    fontWeight: theme.base.weight.medium,
  },
  pillSignal: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
  },
  pillSignalText: {
    ...theme.type.caption,
    fontWeight: theme.base.weight.medium,
  },
  divider: {
    width: 1,
    height: 12,
  },
  pillStat: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
  },
  pillStatText: {
    ...theme.type.caption,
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
    maxWidth: 130,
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
  entryDir: {
    flex: 1,
    ...theme.type.caption,
    fontWeight: theme.base.weight.semibold,
  },
  entryTime: {
    ...theme.type.caption,
  },
  entryText: {
    ...theme.type.meta,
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
