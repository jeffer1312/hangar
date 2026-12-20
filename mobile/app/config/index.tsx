import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import { Platform, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useIsFocused, useRouter } from 'expo-router';
import { MenuView } from '@react-native-menu/menu';
import { fold, serverColor } from '@hangar/core';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { Screen } from '../../src/ui/Screen';
import settings from '@hangar/core/src/settings-pages.json';
import { SettingsGroupButton, SettingsMenuItem } from '../../src/features/config/SettingsMenu';
import { useSettingsColors } from '../../src/features/config/colors';
import type { SettingsPageId } from '../../src/features/config/settingsPages';
import { Icon } from '../../src/ui/Icon';
import { ownServers, useServers } from '../../src/stores/servers';
import { useSessions } from '../../src/stores/sessions';
import { useDocsEntry } from '../../src/features/updates/docs';
import { useWhatsAppSeen } from '../../src/features/config/whatsappSeen';
import { TourAnchor } from '../../src/features/tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

type Page = { route: string; page: SettingsPageId; anchor?: string; title: () => string; rows: Array<() => string> };

const UPDATES = '/config/atualizacoes';
const MANUAL = '/config/manual';
const STATUS = '/config/status';
const WHATSAPP = '/config/whatsapp';

const headings = {
  preferences: m.native_settings_group_preferences,
  projects: m.native_settings_group_projects,
  agents: m.native_settings_group_agents,
  accounts: m.native_settings_group_accounts,
  integrations: m.native_settings_group_integrations,
  machines: m.native_settings_group_machines,
  system: m.native_settings_group_system,
} satisfies Record<keyof typeof settings.groups, () => string>;
type Group = keyof typeof headings;
const groupIds = Object.keys(headings) as Group[];

// A busca também precisa achar as páginas dos grupos fechados.
const DEVICE: Page[] = [
  { route: '/config/geral', page: 'general', title: m.native_settings_page_general,
    rows: [m.config_idioma_rotulo, m.lista_agrupar, m.delivery_mode_title] },
  { route: '/config/aparencia', page: 'appearance', title: m.native_settings_page_appearance,
    rows: [m.config_tema_curto, m.native_settings_accent, m.config_fundo_curto, m.config_fundo_escolher,
      m.config_fundo_transparencia, m.config_fundo_solidez, m.config_aparencia_pensamento_tools] },
  // Vale para todas as máquinas próprias de uma vez: por isso fica fora do grupo do servidor escolhido.
  { route: '/config/sessions', page: 'sessions', title: m.settings_sessions_title, rows: [m.session_auto_hide_label] },
  // Vale para todas as máquinas próprias (o interruptor é um só), como Sessões.
  { route: '/config/assistant', page: 'assistant', title: m.assistant_title,
    rows: [m.assistant_page_how_title, m.assistant_page_where_title, m.assistant_page_apps_title, m.assistant_page_when_title,
      m.assistant_page_model_title, m.assistant_page_activity_title] },
  { route: '/connect', page: 'connect', title: m.connect_title, rows: [m.connect_password_title, m.connect_end_sessions] },
  // Leem o servidor ativo, mas são do aparelho: o filtro é o do celular.
  { route: UPDATES, page: 'updates', title: m.updates_history_title, rows: [] },
  { route: MANUAL, page: 'manual', title: m.manual_title, rows: [] },
  { route: '/config/sobre', page: 'about', title: m.native_settings_page_about,
    rows: [m.atualizar_versao, m.config_sobre_servidor, m.atualizar_versao_servidor, m.native_tours_menu_title] },
];
// O diário é do servidor escolhido no seletor, não do aparelho.
const SERVER: Page[] = [
  { route: '/config/scheduled-tasks', page: 'scheduled', title: m.scheduled_title, rows: [m.scheduled_new, m.scheduled_when] },
  { route: '/config/memoria', page: 'memory', anchor: 'settings-private-memory', title: m.dream_title, rows: [m.memory_beta_title, m.memory_beta_notes, m.dream_machine, m.dream_projects, m.dream_suggestions] },
  { route: '/config/usage-log', page: 'diary', title: m.native_settings_page_diary, rows: [] },
  { route: '/config/maquinas', page: 'servers', title: m.native_settings_page_servers,
    rows: [m.sessao_adicionar_servidor, m.config_maquinas_testar] },
  { route: STATUS, page: 'status', title: m.status_title,
    rows: [m.status_days_title, m.status_machines_title, m.status_sessions_title, m.status_slow_title, m.status_host_title, m.status_outside_title] },
  { route: '/config/sync', page: 'sync', title: m.native_settings_page_sync, rows: [] },
  { route: '/config/convidados', page: 'guests', title: m.convidados_titulo,
    rows: [m.convidados_adicionar, m.guests_legacy_title] },
  { route: '/config/company', page: 'company', anchor: 'settings-company', title: m.native_settings_page_company,
    rows: [m.company_create_section, m.company_join_section, m.company_invites_section] },
  { route: '/config/webhooks', page: 'webhooks', anchor: 'settings-webhooks', title: m.native_settings_page_webhooks,
    rows: [m.webhooks_new, m.webhooks_section_machine, m.webhooks_section_session] },
  { route: '/config/shared-config', page: 'shared_config', title: m.shared_config_title, rows: [] },
  { route: '/config/contas', page: 'accounts', title: m.native_settings_page_accounts,
    rows: [m.contas_atualizar, m.contas_secao_claude, m.contas_secao_modelos, m.contas_secao_outros] },
  { route: '/config/limit-switch', page: 'limit_switch', anchor: 'settings-limit-switch', title: m.settings_limit_switch,
    rows: [m.limit_switch_enabled, m.limit_switch_cross_harness, m.limit_switch_order_title, m.limit_switch_accounts_title] },
  { route: '/config/plugins', page: 'plugins', title: m.plugins_title,
    rows: [m.plugins_tab_installed, m.plugins_tab_discover, m.plugins_tab_marketplaces, m.plugins_check] },
  { route: '/config/integrations', page: 'integrations', title: m.integrations_title,
    rows: [m.integrations_search_row_catalog, m.integrations_search_row_custom, m.integrations_search_row_configured] },
  { route: '/config/api-keys', page: 'api_keys', anchor: 'settings-api-keys', title: m.api_keys_title, rows: [m.api_keys_new, m.api_keys_migration_title] },
  { route: '/config/cofre', page: 'vault', title: m.vault_app_title, rows: [m.vault_app_where, m.vault_app_add] },
  { route: WHATSAPP, page: 'whatsapp', title: m.native_settings_page_whatsapp,
    rows: [m.native_whatsapp_intro_title, m.native_whatsapp_risk_title, m.native_whatsapp_pair_title, m.native_whatsapp_media_title,
      m.native_whatsapp_usage_title, m.native_whatsapp_remove] },
  { route: '/config/resource-catalog', page: 'resource_catalog', title: m.native_settings_page_resource_catalog, rows: [] },
  { route: '/config/orchestration', page: 'orchestration', title: m.native_settings_page_orchestration, rows: [] },
  { route: '/config/orchestration-history', page: 'orchestration_history', title: m.orq_history_title, rows: [] },
  { route: '/config/harnesses', page: 'harnesses', title: m.native_settings_page_harnesses, rows: [] },
  { route: '/config/voice', page: 'voice', title: m.native_settings_page_voice, rows: [] },
  { route: '/config/jev', page: 'jev', title: m.jev_title, rows: [] },
  { route: '/config/bench', page: 'bench', title: m.native_settings_page_bench, rows: [m.native_bench_run_now, m.bench_mobile_last_run, m.native_bench_cases_review_title] },
  { route: '/config/notifications', page: 'notifications', title: m.native_settings_page_notifications, rows: [] },
  { route: '/config/shortcuts', page: 'shortcuts', title: m.native_settings_page_shortcuts, rows: [] },
  { route: '/config/attachments', page: 'attachments', title: m.native_settings_page_attachments, rows: [] },
  { route: '/config/worktrees', page: 'worktrees', title: m.worktrees_titulo, rows: [] },
  { route: '/config/placement', page: 'placement', title: m.native_settings_page_placement,
    rows: [m.native_placement_when, m.native_placement_limits, m.native_placement_projects, m.native_placement_schedules, m.native_placement_clone] },
  { route: '/config/advanced', page: 'advanced', title: m.native_settings_page_advanced, rows: [] },
];

function search(query: string, device: Page[]) {
  const q = fold(query.trim());
  const found: Array<{ key: string; destination: Page; label: string }> = [];
  for (const p of [...device, ...SERVER]) {
    const title = p.title();
    if (fold(title).includes(q)) found.push({ key: p.route, destination: p, label: title });
    for (const row of p.rows) {
      const r = row();
      const terms = row === m.native_tours_menu_title ? [r, m.tutorials_all()] : [r];
      if (terms.some((term) => fold(term).includes(q))) found.push({ key: `${p.route}:${r}`, destination: p, label: `${title} › ${r}` });
    }
  }
  return found;
}

export default function ConfigIndex() {
  useEffect(() => useSessions.getState().retain(), []);
  const router = useRouter();
  const focused = useIsFocused();
  const c = useSettingsColors();
  const [query, setQuery] = useState('');
  const searching = query.trim() !== '';
  const headerHeight = useHeaderHeight();
  const scroll = useRef<ScrollView>(null);
  const viewport = useRef({ height: 0, content: 0, y: 0 });
  const [more, setMore] = useState(false);
  const [atTop, setAtTop] = useState(true);
  function measure(change: Partial<typeof viewport.current>) {
    const view = Object.assign(viewport.current, change);
    setAtTop(view.y <= 0);
    setMore(view.height > 0 && view.content > view.height + Math.max(0, view.y) + 1);
  }
  const [expanded, setExpanded] = useState<ReadonlySet<Group>>(() => new Set<Group>(['preferences']));
  const reveal = useRef<SettingsPageId | null>(null);
  function toggle(id: Group, first: Page | undefined) {
    reveal.current = expanded.has(id) ? null : first?.page ?? null;
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }
  function open({ route, page }: Page) {
    const group = groupIds.find((id) => settings.groups[id].includes(page));
    if (group && searching) reveal.current = page;
    if (group && !expanded.has(group)) setExpanded((previous) => new Set(previous).add(group));
    router.push(route as never);
  }
  const docs = useDocsEntry(useServers((s) => s.active()));
  const device = docs.visible ? DEVICE : DEVICE.filter((p) => p.route !== UPDATES && p.route !== MANUAL);
  const whatsappSeen = useWhatsAppSeen((s) => s.seen);
  const newBadge = docs.count === 1 ? m.updates_history_new_one() : docs.count > 1 ? m.updates_history_new_count({ n: String(docs.count) }) : undefined;
  const found = searching ? search(query, device) : [];
  // O ponto da linha Status só segue o servidor: vermelho fora do ar. O celular não vê a subida.
  const { theme } = useUnistyles();
  const activeId = useServers((s) => s.activeId);
  const offline = useSessions((s) => s.byServer.find((b) => b.server.id === activeId)?.error === 'offline');
  const statusDot = offline ? { color: theme.tokens.status.error, label: m.status_dot_down() } : undefined;

  const available = new Map<string, Page>([...device, ...SERVER].map((p) => [p.page, p]));
  const about = available.get('about');

  function menuItem(p: Page) {
    const item = <SettingsMenuItem key={p.route} page={p.page} label={p.title()}
      dot={p.route === STATUS ? statusDot : undefined}
      badge={p.route === UPDATES ? newBadge : p.route === WHATSAPP && !whatsappSeen ? m.native_settings_nav_new() : undefined}
      onPress={() => open(p)} />;
    return p.anchor ? <TourAnchor key={p.route} id={focused ? p.anchor : null}>{item}</TourAnchor> : item;
  }

  return (
    <Screen edges={['left', 'right', 'bottom']}>
      <View style={[styles.panel, { marginTop: headerHeight }]}>
        <View style={[styles.search, { borderColor: c.border, backgroundColor: c.inset }]}>
          <Icon name="Search" size={14} color={c.faint} />
          <TextInput
            value={query}
            onChangeText={setQuery}
            placeholder={m.native_settings_search()}
            placeholderTextColor={c.faint}
            accessibilityLabel={m.native_settings_search()}
            autoCorrect={false}
            autoCapitalize="none"
            clearButtonMode="while-editing"
            returnKeyType="search"
            style={[styles.searchInput, { color: c.text }]}
          />
        </View>

        <View style={styles.server}>
          <Text style={[styles.serverLabel, { color: c.muted }]}>{m.native_settings_group_server()}</Text>
          <ServerPicker />
        </View>
        <ScrollView ref={scroll} style={styles.scroll} contentContainerStyle={styles.list} persistentScrollbar
          onLayout={(event) => measure({ height: event.nativeEvent.layout.height })}
          onContentSizeChange={(_, content) => measure({ content })}
          onScroll={(event) => measure({ y: event.nativeEvent.contentOffset.y })} scrollEventThrottle={100}
          contentInsetAdjustmentBehavior={Platform.OS === 'ios' ? 'automatic' : undefined}
          keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets>
          {searching ? (
            found.length === 0
              ? <Text style={[styles.none, { color: c.muted }]}>{m.native_settings_search_none()}</Text>
              : found.map((f) => <SettingsMenuItem key={f.key} page={f.destination.page} label={f.label} onPress={() => open(f.destination)} />)
          ) : groupIds.map((id) => {
            const pages = settings.groups[id].map((key) => available.get(key)).filter((p): p is Page => !!p);
            const shown = expanded.has(id);
            const badge = id === 'system' ? newBadge : id === 'integrations' && !whatsappSeen ? m.native_settings_nav_new() : undefined;
            const dot = (id === 'system' && statusDot) || (badge ? { color: c.accentText, label: badge } : undefined);
            return (
              <Fragment key={id}>
                <TourAnchor id={focused && atTop && id === 'preferences' ? 'settings-groups' : null}>
                  <SettingsGroupButton title={headings[id]()} expanded={shown} count={pages.length}
                    dot={shown ? undefined : dot} onPress={() => toggle(id, pages[0])} />
                </TourAnchor>
                {shown && pages.map((item) => (
                  <View key={item.page} style={styles.pages} onLayout={({ nativeEvent: { layout } }) => {
                    if (reveal.current !== item.page) return;
                    reveal.current = null;
                    const view = viewport.current;
                    const bottom = layout.y + layout.height;
                    if (layout.y < view.y || bottom > view.y + view.height) {
                      scroll.current?.scrollTo({ y: Math.max(0, layout.y - 44), animated: false });
                    }
                  }}>
                    {menuItem(item)}
                  </View>
                ))}
              </Fragment>
            );
          })}
        </ScrollView>
        {!searching && about ? (
          <View style={[styles.about, { borderColor: c.border }]}>
            <View style={styles.scroll}>{menuItem(about)}</View>
            {more ? (
              <Pressable accessibilityRole="button" accessibilityLabel={m.native_settings_more_below()} style={styles.more}
                onPress={() => scroll.current?.scrollTo({ y: viewport.current.y + viewport.current.height * 0.8, animated: false })}>
                <Text style={[styles.moreLabel, { color: c.muted }]}>{m.native_settings_more_below()}</Text>
                <Icon name="ChevronDown" size={16} color={c.muted} />
              </Pressable>
            ) : null}
          </View>
        ) : null}
      </View>
    </Screen>
  );
}

/** "• nome ⌄" do grupo Servidor: troca a máquina que o grupo configura, como a lista de Servidores. */
function ServerPicker() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const byServer = useSessions((s) => s.byServer);
  const todos = useServers((s) => s.servers);
  const servers = useMemo(() => ownServers(todos), [todos]);
  const activeId = useServers((s) => s.activeId);
  const active = servers.find((s) => s.id === activeId) ?? null;
  if (!active) return null;
  const bucket = byServer.find((b) => b.server.id === activeId);
  const color = bucket?.error ? theme.tokens.status.error : bucket?.loaded ? theme.tokens.status.success : theme.tokens.text.muted;
  const connectionLabel = bucket?.error
    ? bucket.error === 'offline' ? m.lista_servidor_offline({ label: active.label }) : `${active.label}, ${bucket.error}`
    : bucket?.loaded ? `${active.label}, ${m.native_connected()}` : active.label;
  const label = (
    <View style={styles.picker} accessible={servers.length < 2} accessibilityLabel={connectionLabel}>
      <View style={[styles.dot, { backgroundColor: color }]} />
      <Text style={[styles.pickerText, { color: c.text }]} numberOfLines={1}>{active.label}</Text>
      {servers.length > 1 ? <Icon name="ChevronDown" size={12} color={c.muted} /> : null}
    </View>
  );
  // Uma máquina só: nada para trocar, o nome fica sem a seta.
  if (servers.length < 2) return label;
  return (
    <MenuView
      title={m.native_settings_group_server()}
      actions={servers.map((s) => ({
        id: s.id,
        title: s.label,
        state: s.id === activeId ? ('on' as const) : ('off' as const),
        // O menu nativo do Android só aceita ícone de recurso; a bolinha de cor fica no iOS.
        ...(Platform.OS === 'ios' ? { image: 'circle.fill', imageColor: serverColor(s.id) } : {}),
      }))}
      onPressAction={({ nativeEvent }) => useServers.getState().setActive(nativeEvent.event)}
    >
      <Pressable accessibilityRole="button" accessibilityLabel={connectionLabel} accessibilityHint={m.native_settings_switch_server()} hitSlop={8}>
        {label}
      </Pressable>
    </MenuView>
  );
}

const styles = StyleSheet.create((theme) => ({
  panel: { flex: 1, paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[2] },
  server: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2] },
  serverLabel: { flex: 1, fontSize: theme.base.text.xs },
  scroll: { flex: 1 },
  pages: { paddingLeft: theme.base.space[3] },
  about: { borderTopWidth: 1, flexDirection: 'row', alignItems: 'center' },
  more: { minHeight: 44, minWidth: 44, maxWidth: '50%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[2] },
  moreLabel: { flexShrink: 1, fontSize: theme.base.text.xs },
  search: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[2],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
  },
  searchInput: { flex: 1, minHeight: 44, fontSize: theme.base.text.sm, padding: 0 },
  list: { gap: theme.base.space[0.5] },
  none: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[2], fontSize: theme.base.text.xs },
  picker: { maxWidth: 180, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  pickerText: { flexShrink: 1, fontSize: theme.base.text.xs },
}));
