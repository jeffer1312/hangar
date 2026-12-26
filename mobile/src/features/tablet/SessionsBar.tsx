import { useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useKeyboardState } from 'react-native-keyboard-controller';
import { machineNoticeVisible, machinesAllDown, rotuloEstado, shownState, type AggSession } from '@hangar/core';
import { useTabletPrefs, type SessionsBarPlacement } from '../../stores/tabletPrefs';
import { useAparencia } from '../../stores/aparencia';
import { orderRanks } from '../sessions/manualOrder';
import { useSessions } from '../../stores/sessions';
import { useListedRows } from '../sessions/useListedRows';
import { useServers } from '../../stores/servers';
import { hasDemo } from '../../net/demo';
import { DemoStrip, HelpRow } from '../demo/DemoStrip';
import { useIdentities } from '../pair/identities';
import { VaultRequestsButton } from '../vault/VaultRequests';
import { IntegrationRequestsButton } from '../integrations/IntegrationRequests';
import { OutboxRequestsButton } from '../whatsapp/OutboxRequests';
import { SessionRow } from '../sessions/SessionRow';
import { SessionMenu } from '../sessions/SessionMenu';
import { SessionAvatar } from '../sessions/SessionAvatar';
import { SessionSubagents } from '../sessions/SessionSubagents';
import { useNoticeClock } from '../sessions/useNoticeClock';
import { Glass } from '../../ui/Glass';
import { Icon } from '../../ui/Icon';
import { StateDot } from '../../ui/StateDot';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { SessionChip } from './SessionChip';
import { barRows, type BarItem } from './barRows';
import { useRowOptions } from '../../stores/rowOptions';
import { useRowView } from '../../stores/rowLayout';
import { groupHex, GroupLineRow } from '../sessions/SessionSection';
import * as m from '@hangar/core/src/paraglide/messages';

type Props = {
  placement: SessionsBarPlacement; selected?: { serverId: string; name: string };
  onPick(s: AggSession): void; onNew(): void; onWorkReview?(s: AggSession): void;
};

const keyOf = (s: AggSession) => `${s.serverId}::${s.name}`;

export function SessionsBar({ placement, selected, onPick, onNew, onWorkReview }: Props) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const rows = useListedRows();
  const loading = useSessions(s => s.loading);
  const byServer = useSessions(s => s.byServer);
  const noticeNow = useNoticeClock(byServer);
  const servers = useServers(s => s.servers);
  const activeId = useServers(s => s.activeId);
  const router = useRouter();
  const demo = hasDemo(servers);
  const crossMachine = rows.some(s => s.pair_owner || s.pair_peers?.some(p => p.includes('::')));
  const identityServers = useMemo(() => crossMachine ? servers : [], [crossMachine, servers]);
  const { identities } = useIdentities(identityServers);
  const horizontal = placement === 'bottom' || placement === 'top';
  const tabsWorkingFirst = useTabletPrefs(s => s.tabsWorkingFirst);
  const tabsRecentFirst = useTabletPrefs(s => s.tabsRecentFirst);
  const currentServer = selected?.serverId;
  const currentName = selected?.name;
  const manualOrder = useAparencia(s => s.sessionOrder === 'manual' ? s.manualOrder : null);
  const ranks = useMemo(() => manualOrder && orderRanks(manualOrder), [manualOrder]);
  // Nas abas a opção não vale, como no nativo.
  const waitingOnTop = useRowOptions(s => s.options.waiting_group_on_top);
  const items = useMemo(() => barRows(rows, identities, horizontal, { tabsWorkingFirst, tabsRecentFirst },
    currentServer && currentName ? { serverId: currentServer, name: currentName } : undefined, ranks, horizontal || waitingOnTop),
    [rows, identities, horizontal, tabsWorkingFirst, tabsRecentFirst, currentServer, currentName, ranks, waitingOnTop]);
  const tabsDetail = useTabletPrefs(s => s.tabsDetail);
  // Filhas ligadas por pai, contadas uma vez por lista: a peça "Filhas" das linhas e abas lê daqui.
  const childCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const r of rows) if (r.linked_by) counts.set(`${r.serverId}::${r.linked_by}`, (counts.get(`${r.serverId}::${r.linked_by}`) ?? 0) + 1);
    return counts;
  }, [rows]);
  const [menu, setMenu] = useState<{ session: AggSession; open: boolean } | null>(null);
  const menuNow = menu && rows.find(r => keyOf(r) === keyOf(menu.session));
  const openMenu = useCallback((session: AggSession) => setMenu({ session, open: true }), []);
  const collapsed = useTabletPrefs(s => s.collapsed);
  const toggleCollapsed = useTabletPrefs(s => s.toggleCollapsed);
  const keyboardVisible = useKeyboardState(s => s.isVisible);
  const groupColors = useRowOptions(s => s.options.group_colors);
  const rowView = useRowView('list');
  useEffect(() => useSessions.getState().retain(), []);

  if ((horizontal && collapsed) || (placement === 'bottom' && keyboardVisible)) return null;
  const rail = placement === 'left' && collapsed;
  const wide = placement === 'left' && !rail;
  const notices = byServer.filter(b => machineNoticeVisible(b, noticeNow));
  const allDown = machinesAllDown(byServer);
  const isSelected = (s: AggSession) => s.serverId === selected?.serverId && s.name === selected?.name;
  // Mesma regra da lista do celular: convite e sessão de fora não abrem revisão.
  const reviewOf = (s: AggSession) => !s.outside && servers.some(x => x.id === s.serverId && !x.invite) ? onWorkReview : undefined;
  const sessionItem = (s: AggSession, code?: string | null) => {
    if (wide) return <SessionRow key={keyOf(s)} session={s} mostrarServidor compact selected={isSelected(s)} onPress={onPick} onWorkReview={reviewOf(s)}
      onMenu={openMenu} childrenCount={childCounts.get(keyOf(s)) ?? 0} inGroup={code !== undefined} groupCode={code ?? null} hereServerId={activeId ?? undefined} />;
    if (rail) return (
      <SessionSubagents key={keyOf(s)} session={s}>{(shown, subagentsText) =>
        <Pressable onPress={() => onPick(s)} accessibilityRole="button"
          accessibilityLabel={`${s.name}, ${s.serverLabel}, ${rotuloEstado(shownState(s))}${s.asleep ? `, ${m.session_asleep_badge()}` : ''}${s.orphaned_from ? `, ${m.session_orphaned_from({ name: s.orphaned_from })}` : ''}${subagentsText}`} accessibilityState={{ selected: isSelected(s) }}
          style={({ pressed }) => [styles.railItem, { backgroundColor: isSelected(s) || pressed ? superficie(theme, 0.8) : 'transparent' }]}>
          <SessionAvatar session={shown} size={30} />
          <View style={styles.dot}><StateDot state={shownState(s)} size={6} /></View>
        </Pressable>}</SessionSubagents>
    );
    return <SessionChip key={keyOf(s)} session={s} selected={selected} full={tabsDetail === 'full'} onPick={onPick} onWorkReview={reviewOf(s)} childrenCount={childCounts.get(keyOf(s)) ?? 0} />;
  };
  const renderItem = ({ item }: { item: BarItem }) => item.kind === 'single' ? sessionItem(item.session) : horizontal ? (
    <SessionChip session={item.members[0]} members={item.members.slice(1)} label={item.label} look={item.look}
      selected={selected} full={tabsDetail === 'full'} onPick={onPick} onWorkReview={reviewOf(item.members[0])}
      childrenCount={childCounts.get(keyOf(item.members[0])) ?? 0} />
  ) : verticalGroup(item);
  const verticalGroup = (item: Extract<BarItem, { kind: 'group' }>) => {
    const headed = !rail && !!(item.label || item.look.tag?.label);
    // Sem cabeçalho (mãe e filhas sem tarefa) a árvore não tem de onde descer, e no trilho só cabe o ícone: ali fica a moldura.
    const framed = !headed || rowView.groupLines === 'strip';
    return <View testID={framed && groupColors ? 'group-color' : undefined}
      style={framed && [styles.group, groupColors && { borderColor: groupHex(item.look), borderLeftWidth: 3 }]}>
      {headed ? <View style={styles.groupHead}>
        {item.label ? <Text numberOfLines={1} style={[styles.groupLabel, { color: theme.tokens.text.muted }]}>{item.label}</Text> : null}
        {item.look.tag?.label ? <Text numberOfLines={1} style={[styles.groupLabel, styles.groupTag, { color: groupHex(item.look) }]}>{item.look.tag.label}</Text> : null}
      </View> : null}
      {item.members.map((s, i) => <GroupLineRow key={keyOf(s)} line={framed ? null : i === item.members.length - 1 ? 'last' : 'member'} view={rowView}
        compact color={groupColors ? groupHex(item.look) : null}>{sessionItem(s, item.look.code)}</GroupLineRow>)}
    </View>;
  };

  return (
    <Glass variant="panel" style={[styles.bar, horizontal ? [styles.horizontal, tabsDetail === 'full' && styles.fullHorizontal] : rail ? styles.rail : styles.left]}>
      {demo && wide ? <DemoStrip /> : null}
      <FlatList key={horizontal ? 'horizontal' : 'vertical'} data={items} horizontal={horizontal}
        style={styles.list} contentContainerStyle={[styles.items, horizontal && styles.horizontalItems]}
        keyExtractor={item => item.kind === 'single' ? keyOf(item.session) : item.key}
        renderItem={renderItem} showsHorizontalScrollIndicator={false} showsVerticalScrollIndicator={false}
        ListFooterComponent={demo && wide ? <HelpRow /> : null}
        ListEmptyComponent={<View style={styles.emptyState}>
          {/* Todas fora com aviso vermelho na tela: o aviso já explica a lista vazia. */}
          {loading ? <ActivityIndicator animating={!paused} accessibilityLabel={m.lista_carregando()} /> : allDown && notices.length ? null :
            <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>
              {allDown ? m.home_machines_offline() : m.tablet_sessions_empty()}
            </Text>}
          {notices.map(b => <Text key={b.server.id} accessibilityRole="alert"
            style={[styles.empty, { color: theme.tokens.status.error }]}>
            {b.error === 'offline' ? m.lista_servidor_offline({ label: b.server.label }) : `${b.server.label}: ${b.error}`}
          </Text>)}
        </View>} />
      <View style={[styles.controls, horizontal && styles.horizontalControls]}>
        {/* No trilho e nas abas só cabem os ícones. */}
        {demo && !wide ? <>
          <Pressable onPress={() => router.push('/install' as never)} style={styles.control} accessibilityRole="button" accessibilityLabel={m.install_title()}>
            <Icon name="Download" size={20} color={theme.tokens.accent.base} />
          </Pressable>
          <Pressable onPress={() => router.push('/help' as never)} style={styles.control} accessibilityRole="button" accessibilityLabel={m.help_title()}>
            <Icon name="CircleHelp" size={20} />
          </Pressable>
        </> : null}
        <VaultRequestsButton style={styles.control} />
        <IntegrationRequestsButton style={styles.control} />
        <OutboxRequestsButton style={styles.control} />
        <Pressable onPress={toggleCollapsed} style={styles.control} accessibilityRole="button"
          accessibilityLabel={collapsed ? m.tablet_bar_expand() : m.tablet_bar_collapse()} accessibilityState={{ expanded: !collapsed }}>
          <Icon name="PanelLeft" size={20} />
        </Pressable>
        <Pressable onPress={onNew} style={styles.control} accessibilityRole="button" accessibilityLabel={m.tablet_new_session()}>
          <Icon name="Plus" size={22} color={theme.tokens.accent.base} />
        </Pressable>
      </View>
      {menu ? <SessionMenu session={menuNow ?? menu.session} onWorkReview={reviewOf(menu.session)} open={menu.open && !!menuNow}
        onClose={() => setMenu(x => x && { ...x, open: false })} onDismissed={() => setMenu(null)} /> : null}
    </Glass>
  );
}

const styles = StyleSheet.create((theme) => ({
  bar: { flexShrink: 0 },
  left: { width: 250, flexDirection: 'column' },
  rail: { width: 64, flexDirection: 'column' },
  horizontal: { height: 74, flexDirection: 'row', alignItems: 'center' },
  fullHorizontal: { height: 82 },
  list: { flex: 1 },
  items: { padding: theme.base.space[1], gap: theme.base.space[1], flexGrow: 1 },
  horizontalItems: { paddingVertical: 0, alignItems: 'center' },
  railItem: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md },
  dot: { position: 'absolute', right: 5, bottom: 5 },
  group: { borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  groupHead: { flexDirection: 'row', alignItems: 'center', paddingRight: theme.base.space[2] },
  groupLabel: { fontSize: theme.base.text.xxxs, paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[1], flexShrink: 1 },
  groupTag: { marginLeft: 'auto', paddingHorizontal: 0, fontWeight: theme.base.weight.semibold },
  empty: { fontSize: theme.base.text.xxxs, padding: theme.base.space[1], alignSelf: 'center', flexShrink: 1 },
  emptyState: { justifyContent: 'center', flexShrink: 1 },
  controls: { alignItems: 'center', padding: theme.base.space[1] },
  horizontalControls: { flexDirection: 'row' },
  control: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
}));
