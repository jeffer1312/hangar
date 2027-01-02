import { fold, OUTSIDE_APPS, outsideAppName } from '@hangar/core';
import settings from '@hangar/core/src/settings-pages.json';
import * as m from '@hangar/core/src/paraglide/messages';
import type { SettingsPageId } from './settingsPages';

export type PageScope =
  | 'device'
  | 'server'
  | 'own_machines'
  | 'assistant_server'
  | 'connect_account'
  | 'saved_machines';

export type SettingsPageEntry = {
  route: string;
  page: SettingsPageId;
  scope: PageScope;
  anchor?: string;
  title: () => string;
  /** O que a página faz, no lugar de onde ela vale. */
  hint?: () => string;
  rows: Array<() => string>;
};

export const UPDATES_ROUTE = '/config/atualizacoes';
export const MANUAL_ROUTE = '/config/manual';
export const STATUS_ROUTE = '/config/status';
export const WHATSAPP_ROUTE = '/config/whatsapp';

export const headings = {
  preferences: m.native_settings_group_preferences,
  projects: m.native_settings_group_projects,
  agents: m.native_settings_group_agents,
  accounts: m.native_settings_group_accounts,
  integrations: m.native_settings_group_integrations,
  machines: m.native_settings_group_machines,
  system: m.native_settings_group_system,
} satisfies Record<keyof typeof settings.groups, () => string>;

export type Group = keyof typeof headings;
export const groupIds = Object.keys(headings) as Group[];

export const PRIMARY_GROUPS: readonly Group[] = ['preferences', 'projects', 'agents', 'accounts', 'integrations'];
export const INFRA_GROUPS: readonly Group[] = ['machines', 'system'];

/** Página representativa que empresta selo e cor de área a cada grupo na raiz. */
export const GROUP_SEAL_PAGE: Record<Group, SettingsPageId> = {
  preferences: 'appearance',
  projects: 'sessions',
  agents: 'assistant',
  accounts: 'accounts',
  integrations: 'integrations',
  machines: 'servers',
  system: 'status',
};

export const QUICK_ACCESS_PAGES: readonly SettingsPageId[] = ['appearance', 'accounts', 'memory', 'servers'];

export function isGroupId(id: unknown): id is Group {
  return typeof id === 'string' && Object.prototype.hasOwnProperty.call(headings, id);
}

export function groupOfPage(page: SettingsPageId): Group {
  return groupIds.find((id) => settings.groups[id].includes(page)) ?? 'system';
}

export function groupSubtitle(pages: readonly SettingsPageEntry[]): string {
  return pages.map((p) => p.title()).join(', ');
}

export function pageScopeSubtitle(scope: PageScope, serverLabel?: string | null): string {
  switch (scope) {
    case 'device': return m.native_settings_scope_device();
    case 'own_machines': return m.native_settings_scope_own_machines();
    case 'assistant_server': return m.native_settings_scope_assistant_server();
    case 'connect_account': return m.native_settings_scope_connect_account();
    case 'saved_machines': return m.native_settings_scope_saved_machines();
    case 'server': return serverLabel ? m.config_modal_em({ nome: serverLabel }) : m.native_settings_group_server();
  }
}

export const DEVICE_PAGES: SettingsPageEntry[] = [
  { route: '/config/geral', page: 'general', scope: 'device', title: m.native_settings_page_general,
    rows: [m.config_idioma_rotulo, m.lista_agrupar, m.delivery_mode_title] },
  { route: '/config/aparencia', page: 'appearance', scope: 'device', title: m.native_settings_page_appearance,
    rows: [m.config_tema_curto, m.native_settings_accent, m.config_fundo_curto, m.config_fundo_escolher,
      m.config_fundo_transparencia, m.config_fundo_solidez, m.mobile_tools_setting, m.config_aparencia_pensamento_tools] },
  { route: '/config/sessions', page: 'sessions', scope: 'own_machines', title: m.settings_sessions_title,
    rows: [m.session_auto_hide_label] },
  { route: '/config/assistant', page: 'assistant', scope: 'assistant_server', title: m.assistant_title,
    rows: [m.assistant_page_how_title, m.assistant_page_where_title, m.assistant_page_apps_title,
      m.assistant_page_when_title, m.assistant_page_model_title, m.assistant_page_activity_title] },
  { route: '/connect', page: 'connect', scope: 'connect_account', title: m.connect_title,
    rows: [m.connect_password_title, m.connect_end_sessions] },
  // Leem o servidor ativo, mas são do aparelho: o filtro é o do celular.
  { route: UPDATES_ROUTE, page: 'updates', scope: 'device', title: m.updates_history_title, rows: [] },
  { route: MANUAL_ROUTE, page: 'manual', scope: 'device', title: m.manual_title, rows: [] },
  { route: '/config/sobre', page: 'about', scope: 'device', title: m.native_settings_page_about,
    rows: [m.atualizar_versao, m.config_sobre_servidor, m.atualizar_versao_servidor, m.native_tours_menu_title] },
];

export const SERVER_PAGES: SettingsPageEntry[] = [
  { route: '/config/scheduled-tasks', page: 'scheduled', scope: 'server', title: m.scheduled_title,
    rows: [m.scheduled_new, m.scheduled_when] },
  { route: '/config/memoria', page: 'memory', scope: 'server', anchor: 'settings-private-memory', title: m.dream_title,
    rows: [m.memory_beta_title, m.memory_beta_notes, m.dream_machine, m.dream_projects, m.dream_suggestions] },
  { route: '/config/usage-log', page: 'diary', scope: 'server', title: m.native_settings_page_diary, rows: [] },
  { route: '/config/maquinas', page: 'servers', scope: 'saved_machines', title: m.native_settings_page_servers,
    rows: [m.sessao_adicionar_servidor, m.config_maquinas_testar] },
  { route: '/config/heavy-commands', page: 'heavy_commands', scope: 'own_machines', anchor: 'settings-heavy-commands', title: m.heavy_title,
    rows: [m.heavy_role_help, m.heavy_role_sandbox] },
  { route: STATUS_ROUTE, page: 'status', scope: 'server', title: m.status_title,
    rows: [m.status_days_title, m.status_machines_title, m.status_sessions_title, m.status_slow_title, m.status_host_title, m.status_outside_title] },
  { route: '/config/convidados', page: 'guests', scope: 'server', title: m.convidados_titulo,
    rows: [m.convidados_adicionar, m.guests_legacy_title] },
  { route: '/config/company', page: 'company', scope: 'server', anchor: 'settings-company', title: m.native_settings_page_company,
    rows: [m.company_create_section, m.company_join_section, m.company_invites_section] },
  { route: '/config/webhooks', page: 'webhooks', scope: 'server', anchor: 'settings-webhooks', title: m.native_settings_page_webhooks,
    rows: [m.webhooks_new, m.webhooks_section_machine, m.webhooks_section_session] },
  { route: '/config/contas', page: 'accounts', scope: 'server', title: m.native_settings_page_accounts,
    rows: [m.contas_atualizar, m.contas_secao_claude, m.contas_secao_modelos, m.contas_secao_outros] },
  { route: '/config/limit-switch', page: 'limit_switch', scope: 'server', anchor: 'settings-limit-switch', title: m.settings_limit_switch,
    rows: [m.limit_switch_enabled, m.limit_switch_cross_harness, m.limit_switch_order_title, m.limit_switch_accounts_title] },
  { route: '/config/plugins', page: 'plugins', scope: 'server', title: m.plugins_title,
    rows: [m.plugins_tab_installed, m.plugins_tab_discover, m.plugins_tab_marketplaces, m.plugins_check] },
  { route: '/config/integrations', page: 'integrations', scope: 'server', title: m.integrations_title,
    rows: [m.integrations_search_row_catalog, m.integrations_search_row_custom, m.integrations_search_row_configured] },
  // Quem procura digita o nome do app.
  { route: '/config/outside-apps', page: 'outside_apps', scope: 'own_machines', anchor: 'settings-outside-apps', title: m.outside_apps_title,
    hint: m.outside_apps_hint, rows: OUTSIDE_APPS.map((app) => () => outsideAppName(app)) },
  { route: '/config/api-keys', page: 'api_keys', scope: 'server', anchor: 'settings-api-keys', title: m.api_keys_title,
    rows: [m.api_keys_new, m.api_keys_migration_title] },
  { route: '/config/cofre', page: 'vault', scope: 'server', title: m.vault_app_title,
    rows: [m.vault_app_where, m.vault_app_add] },
  { route: WHATSAPP_ROUTE, page: 'whatsapp', scope: 'server', title: m.native_settings_page_whatsapp,
    rows: [m.native_whatsapp_intro_title, m.native_whatsapp_risk_title, m.native_whatsapp_pair_title,
      m.native_whatsapp_media_title, m.native_whatsapp_usage_title, m.native_whatsapp_remove, m.whatsapp_number_agent,
      m.whatsapp_watched_title, m.whatsapp_agent_who_title, m.whatsapp_agent_call_title] },
  { route: '/config/resource-catalog', page: 'resource_catalog', scope: 'server', title: m.native_settings_page_resource_catalog, rows: [] },
  { route: '/config/orchestration', page: 'orchestration', scope: 'server', title: m.native_settings_page_orchestration, rows: [] },
  { route: '/config/orchestration-history', page: 'orchestration_history', scope: 'server', title: m.orq_history_title, rows: [] },
  { route: '/config/harnesses', page: 'harnesses', scope: 'server', title: m.native_settings_page_harnesses, rows: [] },
  { route: '/config/voice', page: 'voice', scope: 'server', title: m.native_settings_page_voice, rows: [] },
  { route: '/config/jev', page: 'jev', scope: 'server', title: m.jev_title, rows: [] },
  { route: '/config/bench', page: 'bench', scope: 'server', anchor: 'settings-bench', title: m.native_settings_page_bench, rows: [m.bench_mobile_now, m.bench_mobile_runs, m.bench_mobile_review_title, m.native_bench_tab_duel, m.native_bench_duel_ranking] },
  { route: '/config/notifications', page: 'notifications', scope: 'server', title: m.native_settings_page_notifications, rows: [] },
  { route: '/config/shortcuts', page: 'shortcuts', scope: 'server', title: m.native_settings_page_shortcuts, rows: [] },
  { route: '/config/attachments', page: 'attachments', scope: 'server', title: m.native_settings_page_attachments, rows: [] },
  { route: '/config/project-folders', page: 'project_folders', scope: 'server', anchor: 'settings-project-folders', title: m.native_settings_page_project_folders,
    hint: m.mobile_project_folders_hint, rows: [m.native_project_folders_add, m.native_project_folders_listed, m.native_project_folders_type] },
  { route: '/config/worktrees', page: 'worktrees', scope: 'server', title: m.worktrees_titulo, rows: [] },
  { route: '/config/placement', page: 'placement', scope: 'server', title: m.native_settings_page_placement,
    rows: [m.native_placement_when, m.native_placement_limits, m.native_placement_projects, m.native_placement_schedules, m.native_placement_clone] },
  { route: '/config/advanced', page: 'advanced', scope: 'server', title: m.native_settings_page_advanced, rows: [] },
  { route: '/config/beta', page: 'beta', scope: 'server', title: m.native_settings_page_beta,
    rows: [m.native_settings_coordination_beta] },
];

/** `benchAvailable`: a Bancada é de uso específico e só aparece no servidor que já a usa (o `available` do evento `bench`). */
export function availablePages(docsVisible: boolean, benchAvailable: boolean): Map<SettingsPageId, SettingsPageEntry> {
  const device = docsVisible ? DEVICE_PAGES : DEVICE_PAGES.filter((p) => p.route !== UPDATES_ROUTE && p.route !== MANUAL_ROUTE);
  const server = benchAvailable ? SERVER_PAGES : SERVER_PAGES.filter((p) => p.page !== 'bench');
  return new Map<SettingsPageId, SettingsPageEntry>([...device, ...server].map((p) => [p.page, p]));
}

export function groupPages(id: Group, available: ReadonlyMap<SettingsPageId, SettingsPageEntry>): SettingsPageEntry[] {
  return settings.groups[id]
    .map((key) => available.get(key as SettingsPageId))
    .filter((p): p is SettingsPageEntry => !!p);
}

export type SettingsSearchHit = {
  key: string;
  destination: SettingsPageEntry;
  label: string;
  groupTitle: string;
};

export function searchSettings(query: string, available: ReadonlyMap<SettingsPageId, SettingsPageEntry>): SettingsSearchHit[] {
  const q = fold(query.trim());
  if (!q) return [];
  const found: SettingsSearchHit[] = [];
  for (const p of available.values()) {
    const title = p.title();
    const groupTitle = headings[groupOfPage(p.page)]();
    if (fold(title).includes(q) || fold(groupTitle).includes(q)) {
      found.push({ key: p.route, destination: p, label: title, groupTitle });
    }
    for (const row of p.rows) {
      const r = row();
      const terms = row === m.native_tours_menu_title ? [r, m.tutorials_all()] : [r];
      if (terms.some((term) => fold(term).includes(q))) {
        found.push({ key: `${p.route}:${r}`, destination: p, label: `${title} › ${r}`, groupTitle });
      }
    }
  }
  return found;
}
