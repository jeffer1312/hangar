import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { isFallenSession, mergeReports, mergeReviewLocations, readReviewSources, reviewNeedsAttention, rotuloEstado, type AggSession, type Server, type ServerBucket } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { SPACE } from '../../theme/scale';
import { superficie } from '../../theme/superficie';
import { preopenChat } from '../../net/chatOpen';
import { useSessions } from '../../stores/sessions';
import { useSessionSubagents } from '../../stores/openSubagents';
import { useListedRows } from './useListedRows';
import { useServers } from '../../stores/servers';
import { useLiveVoice } from '../voice/liveVoiceStore';
import { useConnect } from '../connect/connectStore';
import { dollars } from '../usage/costs-model';
import { useReports } from '../usage/useReports';
import { recentSessions, serversOnline } from './drawerMenu';
import { ConnectFooter, DrawerItem, partStyles } from './DrawerParts';
import { HealthIcon } from '../status/HealthIcon';
import { HeadlessSignal } from './HeadlessSignal';
import { SessionAvatar } from './SessionAvatar';

const RECENT = 5;
// Uma leitura do e-mail por vez: abrir e fechar a gaveta rápido não repete o pedido.
let emailReading = false;
const NO_BUCKETS: ServerBucket[] = [];

// Gaveta em tela cheia no padrão dos apps de chat: Nova sessão no alto, destinos, recentes e quem
// entrou no Hangar Connect no rodapé (as contas dos agentes são várias; o login do Hangar é esse). A lista completa de sessões mora no Início. `onClose` roda antes de navegar;
// `onDismiss` só fecha a gaveta (no chat, `onClose` volta ao Início).
export function DrawerMenu({ open, home = false, onClose, onDismiss, onOpenServers }: { open: boolean; home?: boolean; onClose: () => void; onDismiss: () => void; onOpenServers: () => void }) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  // Fechada, a gaveta continua montada: sem assinar a lista, troca de estado das sessões não a redesenha.
  const rows = useListedRows(open);
  const buckets = useSessions((s) => (open ? s.byServer : NO_BUCKETS));
  const recent = useMemo(() => recentSessions(rows, RECENT), [rows]);
  const count = useMemo(() => rows.filter((row) => row.state !== 'dead' || isFallenSession(row)).length, [rows]);
  const server = useServers((s) => s.servers.find((x) => x.id === s.activeId));
  const activeId = server?.id;
  const voiceOk = !!server && !server.invite && !server.inviteEnded && !server.removed;
  const reviewAttention = useReviewAttention(open);
  const connectReady = useConnect((s) => open && s.ready);
  const connect = useConnect((s) => (open ? s.account : null));
  const connectEmail = useConnect((s) => (open ? s.email?.email ?? null : null));
  useEffect(() => {
    if (!open) return;
    const state = useConnect.getState();
    void (state.ready ? Promise.resolve() : state.load()).then(() => {
      const now = useConnect.getState();
      // `email` nulo = ainda não lido (conta sem e-mail volta como objeto); falha deixa nulo e a próxima abertura tenta de novo.
      if (!now.account || now.email !== null || !now.emailSupported || emailReading) return;
      emailReading = true;
      void now.refreshEmail().finally(() => { emailReading = false; });
    });
  }, [open]);
  const todayCost = useTodayCost(open);
  const machines = serversOnline(buckets);
  const activeBucket = buckets.find((b) => b.server.id === activeId);

  const closeRef = useRef(onClose);
  useLayoutEffect(() => { closeRef.current = onClose; }, [onClose]);
  const close = useCallback(() => closeRef.current(), []);
  const go = useCallback((path: string) => { close(); router.push(path as never); }, [router, close]);
  const openSession = useCallback((session: AggSession) => {
    preopenChat(session.serverId, session.name);
    go(`/s/${session.serverId}/${session.name}`);
  }, [go]);
  const ink = theme.tokens.text.primary;
  const accent = theme.tokens.accent.base;
  const item = (icon: IconName, label: string, onPress: () => void, opts: { sub?: string; right?: string; badge?: string; current?: boolean } = {}) =>
    <DrawerItem icon={icon} label={label} onPress={onPress} {...opts} />;
  // Queda passageira da conexão não vira aviso: só a ligada ganha o ponto verde e "conectado".
  const status = activeBucket?.loaded && !activeBucket.error ? { color: theme.tokens.status.success, text: m.drawer_status_connected() } : null;

  return (
    <View style={[styles.root, { paddingTop: insets.top, paddingBottom: insets.bottom }]}>
      <View style={styles.head}>
        <HealthIcon onNavigate={close} />
        <View style={styles.brandCol}>
          <Text style={styles.brand} accessibilityRole="header" numberOfLines={1}>{m.native_brand()}</Text>
          {server ? <View style={styles.status}>
            {status ? <View style={[styles.dot, { backgroundColor: status.color }]} /> : null}
            <Text style={partStyles.sub} numberOfLines={1}>{[server.label, status?.text].filter(Boolean).join(' · ')}</Text>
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
          <Text style={partStyles.itemLabel}>{m.sessao_nova()}</Text>
        </Pressable>
        {item('House', m.menu_inicio(), onClose, { right: String(count), current: home })}
        {item('CircleDollarSign', m.nav_custos(), () => go('/costs'), { sub: todayCost || undefined })}
        {voiceOk && activeId ? item('AudioLines', m.drawer_voice(), () => { onClose(); useLiveVoice.getState().openFor(activeId, ''); }) : null}
        {item('GitPullRequest', m.native_review_title(), () => go('/reviews'), { badge: reviewAttention ? String(reviewAttention) : undefined })}
        {item('GitBranch', m.worktrees_titulo(), () => go('/config/worktrees'))}
        {item('Server', m.maquinas_titulo(), () => { onClose(); onOpenServers(); },
          { sub: machines ? m.drawer_servers_online({ n: String(machines.online), total: String(machines.total) }) : undefined })}
        {recent.length ? <View style={styles.sectionRow}>
          <Text style={styles.section} accessibilityRole="header">{m.conversas_recentes()}</Text>
          <Pressable onPress={onClose} accessibilityRole="button" accessibilityLabel={m.native_sidebar_all_sessions()} hitSlop={8} style={styles.seeAll}>
            <Text style={[styles.seeAllText, { color: accent }]}>{m.drawer_see_all()}</Text>
            <Icon name="ChevronRight" size={14} color={accent} />
          </Pressable>
        </View> : null}
        {recent.map((s) => <RecentRow key={`${s.serverId}:${s.name}`} session={s} onOpen={openSession} />)}
      </ScrollView>
      <View style={styles.foot}>
        {/* Antes de ler o login, o convite para entrar piscaria para quem já entrou. */}
        {connectReady ? <ConnectFooter name={connect ? connectEmail ?? connect.name : null} email={null} onPress={() => go('/connect')} /> : <View style={styles.footSpacer} />}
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
  const { shown, childrenText } = useSessionSubagents(session);
  return (
    <Pressable onPress={() => onOpen(session)} accessibilityRole="button" accessibilityLabel={`${session.name}${session.headless === true ? `, ${m.criar_modo_exec_headless()}` : ''}, ${rotuloEstado(session.state)}${childrenText}, ${session.serverLabel}`}
      style={({ pressed }) => [partStyles.item, styles.recent, pressed && partStyles.pressed]}>
      <SessionAvatar session={shown} size={SPACE[8]} />
      <View style={styles.recentText}>
        <View style={styles.recentLine}>
          <Text style={[partStyles.itemLabel, styles.recentName]} numberOfLines={1}>{session.name}</Text>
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

// Revisões que pedem você, na mesma conta da tela de Revisões ("Precisa de atenção"). Relida no
// máximo a cada minuto: cada leitura passa pelo GitHub/GitLab de cada máquina.
let attentionCache: { key: string; at: number; count: number } | null = null;
function useReviewAttention(open: boolean): number {
  const servers = useServers((s) => (open ? s.servers : NO_SERVERS));
  const own = useMemo(() => servers.filter((s) => !s.invite && !s.ephemeral && !s.removed && !s.disabled), [servers]);
  const key = JSON.stringify(own.map((s) => [s.id, s.baseUrl, s.token]));
  const ownRef = useRef(own);
  ownRef.current = own;
  const [count, setCount] = useState(() => (attentionCache?.key === key ? attentionCache.count : 0));
  // Só a chave das máquinas relança: outro campo do servidor mudando não cancela a leitura em curso.
  useEffect(() => {
    if (!open) return;
    const cached = attentionCache?.key === key ? attentionCache : null;
    if (!ownRef.current.length) { setCount(0); return; }
    // Enquanto relê, fica o último número da mesma chave (não pisca para zero).
    if (cached) setCount(cached.count);
    if (cached && Date.now() - cached.at < 60_000) return;
    const controller = new AbortController();
    void readReviewSources(ownRef.current, { signal: controller.signal }).then((sources) => {
      if (controller.signal.aborted) return;
      const rows = mergeReviewLocations(sources.flatMap((source) => source.listing?.reviews.map((review) => ({ review })) ?? []));
      const n = rows.filter((row) => reviewNeedsAttention(row.review)).length;
      // Guarda também o parcial (máquina desligada): sem isso, cada abertura relia todas as máquinas.
      attentionCache = { key, at: Date.now(), count: n };
      setCount(n);
    }).catch((error: unknown) => {
      if (controller.signal.aborted) return;
      console.warn('drawer_review_attention_failed', error);
    });
    return () => controller.abort();
  }, [open, key]);
  return count;
}

// Gasto de hoje somado nas máquinas do dono, pelo mesmo leitor da tela de Custos (cache de 60 s,
// espera do índice aquecendo). É só dica: sem nenhuma máquina na soma, a linha some.
const NO_FILTERS = {};
const NO_SERVERS: Server[] = [];
function useTodayCost(open: boolean): string {
  const servers = useServers((s) => (open ? s.servers : NO_SERVERS));
  const load = useReports('costs', servers, '1d', NO_FILTERS, open, true);
  if (!load.accepted || load.parts.some((part) => part.pending)) return '';
  const valor = dollars(mergeReports(load.parts, '1d').report.totals.cost);
  // Máquina desligada é o caso comum: a soma aparece dizendo quantas entraram.
  const summed = load.parts.filter((part) => part.report && !part.error).length;
  return summed === load.parts.length ? m.drawer_cost_today({ valor })
    : m.drawer_cost_today_partial({ valor, n: String(summed), total: String(load.parts.length) });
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
  sectionRow: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[5], paddingBottom: theme.base.space[1] },
  section: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold, letterSpacing: 0.8, textTransform: 'uppercase', color: theme.tokens.text.muted },
  seeAll: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5], minHeight: 32 },
  seeAllText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  recent: { minHeight: 48, paddingVertical: theme.base.space[1], paddingHorizontal: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  recentText: { flex: 1, minWidth: 0 },
  recentName: { flexShrink: 1 },
  recentLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  serverLabel: { ...theme.type.caption, flexShrink: 1, color: theme.tokens.text.muted },
  footSpacer: { flex: 1, minHeight: 52 },
  foot: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
}));
