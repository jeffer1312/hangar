import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { fetchCostsForServer, isFallenSession, listClaudeConfigsForServer, mergeReports, probeServerResponse, rotuloEstado, type AggSession, type CotaContaResumo, type ServerBucket } from '@hangar/core';
import * as m from '../../paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { SPACE } from '../../theme/scale';
import { superficie } from '../../theme/superficie';
import { useSessions } from '../../stores/sessions';
import { useServers } from '../../stores/servers';
import { useLiveVoice } from '../voice/liveVoiceStore';
import { useConnect } from '../connect/connectStore';
import { dollars } from '../usage/costs-model';
import { accountSummary, initials, recentSessions, serversOnline } from './drawerMenu';
import { HealthIcon } from '../status/HealthIcon';
import { HeadlessSignal } from './HeadlessSignal';
import { SessionAvatar } from './SessionAvatar';

const RECENT = 5;
const NO_ROWS: AggSession[] = [];
const NO_BUCKETS: ServerBucket[] = [];

// Gaveta em tela cheia no padrão dos apps de chat: Nova sessão no alto, destinos, recentes e quem
// entrou no Hangar Connect no rodapé (as contas dos agentes são várias; o login do Hangar é esse). A lista completa de sessões mora no Início. `onClose` roda antes de navegar;
// `onDismiss` só fecha a gaveta (no chat, `onClose` volta ao Início).
export function DrawerMenu({ open, onClose, onDismiss, onOpenServers }: { open: boolean; onClose: () => void; onDismiss: () => void; onOpenServers: () => void }) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  // Fechada, a gaveta continua montada: sem assinar a lista, troca de estado das sessões não a redesenha.
  const rows = useSessions((s) => (open ? s.rows : NO_ROWS));
  const buckets = useSessions((s) => (open ? s.byServer : NO_BUCKETS));
  const recent = useMemo(() => recentSessions(rows, RECENT), [rows]);
  const count = useMemo(() => rows.filter((row) => row.state !== 'dead' || isFallenSession(row)).length, [rows]);
  const server = useServers((s) => s.servers.find((x) => x.id === s.activeId));
  const activeId = server?.id;
  const voiceOk = !!server && !server.invite && !server.inviteEnded && !server.removed;
  const account = useAccount(server?.invite ? undefined : server, open);
  const connect = useConnect((s) => s.account);
  const connectEmail = useConnect((s) => s.email?.email ?? null);
  useEffect(() => {
    if (!open) return;
    const state = useConnect.getState();
    void (state.ready ? Promise.resolve() : state.load()).then(() => {
      const now = useConnect.getState();
      if (now.account && now.email === null && now.emailSupported) void now.refreshEmail();
    });
  }, [open]);
  const todayCost = useTodayCost(open);
  const machines = serversOnline(buckets);
  const activeBucket = buckets.find((b) => b.server.id === activeId);

  const closeRef = useRef(onClose);
  useLayoutEffect(() => { closeRef.current = onClose; }, [onClose]);
  const close = useCallback(() => closeRef.current(), []);
  const go = useCallback((path: string) => { close(); router.push(path as never); }, [router, close]);
  const openSession = useCallback((session: AggSession) => go(`/s/${session.serverId}/${session.name}`), [go]);
  const ink = theme.tokens.text.primary;
  const accent = theme.tokens.accent.base;
  const item = (icon: IconName, label: string, onPress: () => void, opts: { sub?: string; right?: string; current?: boolean } = {}) => (
    <Pressable key={label} onPress={onPress} accessibilityRole="button" accessibilityLabel={opts.sub ? `${label}, ${opts.sub}` : label}
      accessibilityState={opts.current ? { selected: true } : undefined}
      style={({ pressed }) => [styles.item, opts.current && { backgroundColor: theme.tokens.accent.dim }, pressed && styles.pressed]}>
      <Icon name={icon} size={22} color={opts.current ? accent : ink} />
      <View style={styles.itemText}>
        <Text style={[styles.itemLabel, opts.current && styles.itemCurrent]} numberOfLines={1}>{label}</Text>
        {opts.sub ? <Text style={styles.sub} numberOfLines={1}>{opts.sub}</Text> : null}
      </View>
      {opts.right ? <Text style={styles.right}>{opts.right}</Text> : null}
    </Pressable>
  );
  const dot = !activeBucket ? null : activeBucket.error ? theme.tokens.status.error : activeBucket.loaded ? theme.tokens.status.success : theme.tokens.text.muted;

  return (
    <View style={[styles.root, { paddingTop: insets.top, paddingBottom: insets.bottom }]}>
      <View style={styles.head}>
        <HealthIcon onNavigate={close} />
        <View style={styles.brandCol}>
          <Text style={styles.brand} accessibilityRole="header" numberOfLines={1}>{m.native_brand()}</Text>
          {server ? <View style={styles.status}>
            {dot ? <View style={[styles.dot, { backgroundColor: dot }]} /> : null}
            <Text style={styles.sub} numberOfLines={1}>{server.label}</Text>
          </View> : null}
        </View>
        <Pressable onPress={() => go('/search')} style={styles.circle} hitSlop={4}
          accessibilityRole="button" accessibilityLabel={m.switcher_buscar_conversas()}>
          <Icon name="Search" size={20} color={ink} />
        </Pressable>
        <Pressable onPress={onDismiss} style={styles.circle} hitSlop={4} accessibilityRole="button" accessibilityLabel={m.native_close()}>
          <Icon name="X" size={22} color={ink} />
        </Pressable>
      </View>
      <ScrollView style={styles.scroll} contentContainerStyle={styles.scrollBody} showsVerticalScrollIndicator={false}>
        <Pressable onPress={() => go('/create')} accessibilityRole="button" accessibilityLabel={m.sessao_nova()}
          style={({ pressed }) => [styles.newSession, { backgroundColor: superficie(theme, pressed ? 0.8 : 0.6) }]}>
          <Icon name="SquarePen" size={22} color={ink} />
          <Text style={styles.itemLabel}>{m.sessao_nova()}</Text>
        </Pressable>
        {item('House', m.menu_inicio(), onClose, { right: String(count), current: true })}
        {item('CircleDollarSign', m.nav_custos(), () => go('/costs'), { sub: todayCost || undefined })}
        {voiceOk && activeId ? item('AudioLines', m.voz_titulo(), () => { onClose(); useLiveVoice.getState().openFor(activeId, ''); }) : null}
        {item('CircleUser', m.contas_titulo(), () => go('/config/contas'), { sub: account ? [account.label, account.quota].filter(Boolean).join(' · ') : undefined })}
        {item('GitPullRequest', m.native_review_title(), () => go('/reviews'))}
        {item('GitBranch', m.worktrees_titulo(), () => go('/config/worktrees'))}
        {item('Server', m.maquinas_titulo(), () => { onClose(); onOpenServers(); },
          { sub: machines ? m.drawer_servers_online({ n: String(machines.online), total: String(machines.total) }) : undefined })}
        {recent.length ? <View style={styles.sectionRow}>
          <Text style={styles.section} accessibilityRole="header">{m.conversas_recentes()}</Text>
          <Pressable onPress={onClose} accessibilityRole="button" hitSlop={8} style={styles.seeAll}>
            <Text style={[styles.seeAllText, { color: accent }]}>{m.native_sidebar_all_sessions()}</Text>
            <Icon name="ChevronRight" size={14} color={accent} />
          </Pressable>
        </View> : null}
        {recent.map((s) => <RecentRow key={`${s.serverId}:${s.name}`} session={s} onOpen={openSession} />)}
      </ScrollView>
      <View style={styles.foot}>
        <Pressable onPress={() => go('/connect')} accessibilityRole="button"
          accessibilityLabel={connect ? [m.connect_title(), connect.name, connectEmail].filter(Boolean).join(', ') : `${m.connect_title()}, ${m.drawer_connect_sign_in()}`}
          style={({ pressed }) => [styles.account, pressed && styles.pressed]}>
          <View style={[styles.avatar, { borderColor: connect ? accent : theme.tokens.border.subtle }]}>
            <View style={[styles.avatarFill, { backgroundColor: connect ? theme.tokens.accent.dim : 'transparent' }]}>
              {connect ? <Text style={styles.avatarText} maxFontSizeMultiplier={1.2}>{initials(connect.name)}</Text> : <Icon name="CircleUser" size={22} color={ink} />}
            </View>
          </View>
          <View style={styles.itemText}>
            <Text style={styles.accountName} numberOfLines={1}>{connect?.name ?? m.connect_title()}</Text>
            <Text style={styles.sub} numberOfLines={1}>{connect ? connectEmail ?? m.connect_title() : m.drawer_connect_sign_in()}</Text>
          </View>
        </Pressable>
        <Pressable onPress={() => go('/config')} style={styles.circle} hitSlop={4}
          accessibilityRole="button" accessibilityLabel={m.config_modal_titulo()}>
          <Icon name="Settings" size={22} color={ink} />
        </Pressable>
      </View>
    </View>
  );
}

const RecentRow = memo(function RecentRow({ session, onOpen }: { session: AggSession; onOpen: (session: AggSession) => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={() => onOpen(session)} accessibilityRole="button" accessibilityLabel={`${session.name}${session.headless === true ? `, ${m.criar_modo_exec_headless()}` : ''}, ${rotuloEstado(session.state)}, ${session.serverLabel}`}
      style={({ pressed }) => [styles.item, styles.recent, pressed && styles.pressed]}>
      <SessionAvatar session={session} size={SPACE[8]} />
      <View style={styles.recentText}>
        <View style={styles.recentLine}>
          <Text style={[styles.itemLabel, styles.recentName]} numberOfLines={1}>{session.name}</Text>
          {session.headless === true ? <HeadlessSignal /> : null}
        </View>
        <View style={styles.recentLine} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
          <Icon name="Monitor" size={SPACE[3]} color={theme.tokens.text.muted} />
          <Text style={styles.serverLabel} numberOfLines={1}>{session.serverLabel}</Text>
        </View>
      </View>
    </Pressable>
  );
});

// A cota é só uma dica na linha: sem leitura, ela mostra só o nome e a tela de Contas mostra o motivo.
// Relida a cada abertura: a gaveta fica montada e o número de horas atrás pareceria atual.
function useAccount(server: Parameters<typeof listClaudeConfigsForServer>[0] | undefined, open: boolean) {
  const [account, setAccount] = useState<{ label: string; quota: string } | null>(null);
  useEffect(() => {
    if (!open) return;
    if (!server) { setAccount(null); return; }
    let alive = true;
    const cotas = probeServerResponse(server, '/api/cotas')
      .then((r) => (r.ok ? r.json() as Promise<CotaContaResumo[]> : []))
      .catch(() => [] as CotaContaResumo[]);
    void Promise.all([listClaudeConfigsForServer(server), cotas])
      .then(([configs, cs]) => { if (alive) setAccount(accountSummary(configs, cs)); })
      .catch(() => { if (alive) setAccount(null); });
    return () => { alive = false; };
  }, [server, open]);
  return account;
}

// Gasto de hoje somado nas máquinas do dono, como na tela de Custos. Também é só dica: sem nenhuma
// máquina na soma, a linha some e a tela de Custos diz por quê.
function useTodayCost(open: boolean): string {
  const servers = useServers((s) => s.servers);
  const [line, setLine] = useState('');
  useEffect(() => {
    if (!open) return;
    const own = servers.filter((s) => !s.invite && !s.disabled && !s.ephemeral);
    if (!own.length) { setLine(''); return; }
    let alive = true;
    void Promise.all(own.map((s) => fetchCostsForServer(s, '1d', false, true)
      .then((report) => ({ report, id: s.id, label: s.label }), () => ({ report: null, id: s.id, label: s.label }))))
      .then((results) => {
        if (!alive) return;
        const merged = mergeReports(results, '1d');
        const summed = own.length - merged.failed.length - merged.mismatched.length;
        setLine(summed > 0 ? m.drawer_cost_today({ valor: dollars(merged.report.totals.cost) }) : '');
      });
    return () => { alive = false; };
  }, [servers, open]);
  return line;
}

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1 },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3] },
  brandCol: { flex: 1, minWidth: 0 },
  brand: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  status: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  circle: { width: 44, height: 44, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: superficie(theme, 0.6) },
  scroll: { flex: 1 },
  scrollBody: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[4] },
  newSession: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingHorizontal: theme.base.space[5], borderRadius: theme.base.radius.full, marginBottom: theme.base.space[2] },
  item: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingHorizontal: theme.base.space[5], paddingVertical: theme.base.space[1], borderRadius: theme.base.radius.full },
  pressed: { backgroundColor: superficie(theme, 0.6) },
  itemText: { flex: 1, minWidth: 0 },
  itemLabel: { fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  itemCurrent: { fontWeight: theme.base.weight.semibold },
  sub: { ...theme.type.caption, color: theme.tokens.text.muted },
  right: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  sectionRow: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[5], paddingBottom: theme.base.space[1] },
  section: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
  seeAll: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], minHeight: 32 },
  seeAllText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  recent: { minHeight: 48, paddingVertical: theme.base.space[1], paddingHorizontal: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  recentText: { flex: 1, minWidth: 0 },
  recentName: { flexShrink: 1 },
  recentLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  serverLabel: { ...theme.type.caption, flexShrink: 1, color: theme.tokens.text.muted },
  foot: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2],
    borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: theme.tokens.border.subtle },
  account: { flex: 1, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderRadius: theme.base.radius.lg, paddingHorizontal: theme.base.space[1] },
  avatar: { width: 44, height: 44, borderRadius: theme.base.radius.full, borderWidth: 2, padding: theme.base.space[0.5] },
  avatarFill: { flex: 1, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  avatarText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  accountName: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
}));
