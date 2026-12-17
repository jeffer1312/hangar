import { useMemo, useState, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentMcpAgentName,
  catalogCategories,
  catalogGridPresets,
  integrationCategoryLabel,
  integrationIsBroken,
  isUnknownIntegration,
  presetConnection,
  type AgentMcpAgent,
  type AgentMcpScan,
  type AgentMcpServer,
  type IntegrationGroup,
  type IntegrationPreset,
  type IntegrationView,
  type PresetConnection,
} from '@hangar/core';
import { usePalette } from '../assistant/AssistantPageParts';
import { InfoNotice } from '../config/InfoNotice';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { PluginsField } from '../plugins/parts';
import { TourAnchor } from '../tour/TourAnchor';
import { Icon, type IconName } from '../../ui/Icon';
import { FoundAgentServerRow } from './FoundAgentPieces';
import { IntegrationIcon, integrationStatusColor } from './IntegrationIcon';
import { integrationTransportSummary } from './IntegrationRows';
import { ActionButton, Card, Chip, Divider, Dot, SectionHead, StepRow } from './IntegrationPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

// Cor da marca Google (o "G" sobre ela); os serviços usam a marca que o servidor manda.
const GOOGLE_BRAND = { icon: 'google', color: '#4285F4' };

/** Topo: quantas estão conectadas (o estado é o destaque), quantas pedem atenção, quem usa e as duas ações. */
export function IntegrationsHero({ connected, attention, onHow, onAdd }: {
  connected: number; attention: number; onHow: () => void; onAdd: () => void;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  return (
    <Card>
      <View style={styles.heroTop}>
        <View style={[styles.mark, { backgroundColor: p.accA(0.14), borderColor: p.accA(0.26) }]}>
          <Icon name="Plug" size={20} color={p.acc2} />
        </View>
        <View style={styles.heroTexts}>
          <View style={styles.heroLine}>
            <Dot color={connected > 0 ? p.ok : p.ter} />
            <Text style={[styles.heroCount, { color: p.ink }]}>{m.integrations_hero_connected({ n: connected })}</Text>
          </View>
          {attention > 0 ? (
            <Text style={[styles.meta, { color: theme.tokens.status.warning }]}>{m.integrations_hero_attention({ n: attention })}</Text>
          ) : null}
          <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_hero_agents()}</Text>
        </View>
      </View>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_hero_tagline()}</Text>
      <View style={styles.buttons}>
        <ActionButton label={m.integrations_how()} onPress={onHow} />
        <ActionButton kind="primary" label={`+ ${m.integrations_add_service()}`} a11yLabel={m.integrations_add_service()} onPress={onAdd} />
      </View>
    </Card>
  );
}

const HOW: { icon: IconName; title: () => string; body: () => string }[] = [
  { icon: 'Link', title: m.integrations_how_1_title, body: m.integrations_how_1_body },
  { icon: 'Monitor', title: m.integrations_how_2_title, body: m.integrations_how_2_body },
  { icon: 'ShieldCheck', title: m.integrations_how_3_title, body: m.integrations_how_3_body },
];

/** "Como funciona": os três passos e o lado que resume, com o botão que esconde neste aparelho. */
export function HowItWorks({ onHide }: { onHide: () => void }) {
  const p = usePalette();
  return (
    <Card>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.integrations_how()}</Text>
      {HOW.map((step, i) => (
        <StepRow key={step.icon} n={i + 1} title={step.title()} body={step.body()} icon={<Icon name={step.icon} size={15} color={p.acc2} />} />
      ))}
      <Divider />
      <Text style={[styles.strong, { color: p.ink }]}>{m.integrations_how_side_title()}</Text>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_how_side_body()}</Text>
      <View style={styles.buttons}>
        <ActionButton label={m.integrations_how_hide()} onPress={onHide} />
      </View>
    </Card>
  );
}

/** Faixa de uma integração que parou: Ver abre o detalhe; Fazer login (e o texto que pede login) só quando o login a conserta. */
export function AttentionBanner({ item, onView, onLogin }: { item: IntegrationView; onView: () => void; onLogin?: () => void }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  return (
    <Card tone="warning" compact>
      <View style={styles.bannerLine}>
        <Icon name="TriangleAlert" size={16} color={theme.tokens.status.warning} />
        <Text style={[styles.bannerText, { color: p.ink }]}>{onLogin ? m.integrations_attention_banner({ name: item.name }) : m.integrations_attention_broken({ name: item.name })}</Text>
      </View>
      <View style={[styles.buttons, styles.end]}>
        <ActionButton kind="ghost" label={m.integrations_attention_view()} a11yLabel={`${m.integrations_attention_view()} ${item.name}`} onPress={onView} />
        {onLogin ? (
          <ActionButton kind="primary" label={m.integrations_login_again()} a11yLabel={`${m.integrations_login_again()} ${item.name}`} onPress={onLogin} />
        ) : null}
      </View>
    </Card>
  );
}

/** Linha de baixo da integração: a conta ou o endereço; o que trava diz o que fazer. */
function rowSubtitle(item: IntegrationView, theme: ReturnType<typeof useUnistyles>['theme'], p: ReturnType<typeof usePalette>) {
  if (isUnknownIntegration(item)) return { text: m.integrations_unknown_kind(), color: theme.tokens.status.warning };
  if (integrationIsBroken(item)) return { text: m.integrations_status_error(), color: theme.tokens.status.error };
  const text = item.status === 'auth_required' || item.status === 'auth_expired' ? m.integrations_needs_login()
    : item.status === 'disabled' ? m.integrations_status_disabled() : null;
  return text ? { text, color: integrationStatusColor(item.status, theme, p.ter) } : { text: integrationTransportSummary(item), color: p.sub };
}

/** "Suas integrações": cartão com os grupos; tocar abre o detalhe. */
export function MineList({ groups, onOpen, onAdd }: { groups: IntegrationGroup[]; onOpen: (item: IntegrationView) => void; onAdd: () => void }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  return (
    <View style={[styles.list, { backgroundColor: p.s1, borderColor: p.line }]}>
      {groups.map((group) => (
        <View key={group.key ?? '-'}>
          {group.label ? <Text style={[styles.groupLabel, { color: p.ter }]} accessibilityRole="header">{group.label}</Text> : null}
          {group.items.map((item) => {
            const sub = rowSubtitle(item, theme, p);
            return (
              <Pressable key={item.id} accessibilityRole="button" accessibilityLabel={`${item.name}, ${sub.text}`}
                onPress={() => onOpen(item)}
                style={({ pressed }) => [styles.row, { borderTopColor: p.line }, pressed && { backgroundColor: p.s3 }]}>
                <IntegrationIcon brand={item.brand} name={item.name} local={item.transport.kind === 'local_stdio'} status={item.status} />
                <View style={styles.rowTexts}>
                  <Text style={[styles.rowName, { color: p.ink }]} numberOfLines={1}>{item.name}</Text>
                  <Text style={[styles.meta, { color: sub.color }]} numberOfLines={1}>{sub.text}</Text>
                </View>
                <Icon name="ChevronRight" size={17} color={p.ter} />
              </Pressable>
            );
          })}
        </View>
      ))}
      <Pressable accessibilityRole="button" accessibilityLabel={m.integrations_add_service()} onPress={onAdd}
        style={({ pressed }) => [styles.addRow, { borderTopColor: p.line }, pressed && { backgroundColor: p.s3 }]}>
        <Icon name="Plus" size={16} color={p.acc2} />
        <Text style={[styles.addText, { color: p.acc2 }]}>{m.integrations_add_service()}</Text>
      </Pressable>
    </View>
  );
}

/** Estado e ação de um serviço do catálogo, igual no cartão do Google e na grade. */
function ServiceStatus({ preset, state, busy, onConnect, onOpen, connectKind = 'plain' }: {
  preset: IntegrationPreset; state: PresetConnection; busy: boolean;
  onConnect: (preset: IntegrationPreset) => void; onOpen: (item: IntegrationView) => void; connectKind?: 'plain' | 'primary';
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  if (state.kind === 'none') {
    return (
      <View style={[styles.buttons, styles.end]}>
        <ActionButton kind={connectKind} label={m.integrations_connect()} a11yLabel={`${m.integrations_connect()} ${preset.name}`} busy={busy}
          onPress={() => onConnect(preset)} />
      </View>
    );
  }
  if (state.kind === 'connected') {
    const account = state.integration.account_label || integrationTransportSummary(state.integration);
    return (
      <View style={styles.statusBlock}>
        <View style={styles.heroLine}>
          <Dot color={p.ok} />
          <Text style={[styles.meta, styles.flex, { color: p.ok }]} numberOfLines={1}>{m.integrations_connected_as({ account })}</Text>
        </View>
        <View style={styles.buttons}>
          <ActionButton kind="ghost" label={`+ ${m.integrations_connect_another()}`} a11yLabel={`${m.integrations_connect_another()} ${preset.name}`}
            busy={busy} onPress={() => onConnect(preset)} />
        </View>
      </View>
    );
  }
  const tone = state.kind === 'broken' ? theme.tokens.status.error : state.kind === 'needs_login' ? theme.tokens.status.warning : p.ter;
  const label = state.kind === 'broken' ? m.integrations_status_error()
    : state.kind === 'needs_login' ? m.integrations_needs_login() : m.integrations_status_disabled();
  return (
    <View style={[styles.buttons, styles.between]}>
      <View style={[styles.heroLine, styles.flex]}>
        <Dot color={tone} />
        <Text style={[styles.meta, { color: tone }]} numberOfLines={1}>{label}</Text>
      </View>
      <ActionButton label={m.integrations_attention_view()} a11yLabel={`${m.integrations_attention_view()} ${state.integration.name}`}
        onPress={() => onOpen(state.integration)} />
    </View>
  );
}

/**
 * Cartão do Google: cada serviço com o próprio Conectar (cada um é um login separado no Google), os três passos do
 * aviso de app não verificado e a saída pelo projeto próprio. Sem os de um clique no servidor, os de projeto próprio.
 */
export function GoogleCard({ mode, presets, integrations, busyId, ownAvailable, ownVideoMinutes, onConnect, onOpen, onOwn }: {
  mode: 'app' | 'own'; presets: IntegrationPreset[]; integrations: readonly IntegrationView[]; busyId: string | null; ownAvailable: boolean;
  ownVideoMinutes?: number | null;
  onConnect: (preset: IntegrationPreset) => void; onOpen: (item: IntegrationView) => void; onOwn: () => void;
}) {
  const p = usePalette();
  return (
    <Card>
      <View style={styles.heroTop}>
        <IntegrationIcon brand={GOOGLE_BRAND} name={m.integrations_google_title()} />
        <View style={styles.heroTexts}>
          <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{m.integrations_google_title()}</Text>
          <Text style={[styles.meta, { color: p.sub }]}>{mode === 'app' ? m.integrations_google_subtitle() : m.integrations_own_body()}</Text>
        </View>
      </View>
      {presets.map((preset) => {
        const state = presetConnection(preset.id, integrations);
        const name = preset.short_name || preset.name;
        return (
          <View key={preset.id} style={[styles.service, { borderColor: p.line, backgroundColor: p.canvas }]}>
            <View style={styles.heroTop}>
              <IntegrationIcon brand={preset.brand} name={name} />
              <View style={styles.heroTexts}>
                <Text style={[styles.rowName, { color: p.ink }]}>{name}</Text>
                {state.kind === 'none' ? <Text style={[styles.meta, { color: p.sub }]} numberOfLines={2}>{preset.description}</Text> : null}
              </View>
            </View>
            <ServiceStatus preset={preset} state={state} busy={busyId === preset.id} onConnect={onConnect} onOpen={onOpen} connectKind="primary" />
          </View>
        );
      })}
      {mode === 'app' ? (
        <>
          <Divider />
          <StepRow n={1} title={m.integrations_google_step1_title()} body={m.integrations_google_step1_body()} />
          <StepRow n={2} title={m.integrations_google_step2_title()} body={m.integrations_google_step2_body()} />
          <StepRow n={3} title={m.integrations_google_step3_title()} body={m.integrations_google_step3_body()} />
          {ownAvailable ? (
            <>
              <Divider />
              <Text style={[styles.meta, { color: p.sub }]}>{m.integrations_google_own_question()}</Text>
              <Pressable accessibilityRole="button" accessibilityLabel={m.integrations_google_own_link()} hitSlop={8} onPress={onOwn}
                style={styles.linkRow}>
                <Icon name="CirclePlay" size={15} color={p.acc2} />
                <Text style={[styles.link, { color: p.acc2 }]}>{m.integrations_google_own_link()}</Text>
                {ownVideoMinutes ? (
                  <Text style={[styles.meta, { color: p.ter }]}>{`· ${m.integrations_google_own_video_len({ n: ownVideoMinutes })}`}</Text>
                ) : null}
              </Pressable>
            </>
          ) : null}
        </>
      ) : null}
    </Card>
  );
}

/**
 * Busca, filtro por categoria e os cartões dos outros serviços, em uma coluna. A busca mora aqui: digitar não redesenha
 * a página inteira. Sem serviço na grade, não aparece.
 */
export function CatalogSection({ presets, integrations, busyId, onConnect, onOpen }: {
  presets: readonly IntegrationPreset[]; integrations: readonly IntegrationView[]; busyId: string | null;
  onConnect: (preset: IntegrationPreset) => void; onOpen: (item: IntegrationView) => void;
}) {
  const p = usePalette();
  const [query, setQuery] = useState('');
  const [picked, setPicked] = useState<string | null>(null);
  const categories = useMemo(() => catalogCategories(presets), [presets]);
  const hasGrid = useMemo(() => catalogGridPresets(presets).length > 0, [presets]);
  // Filtro que deixou de existir (catálogo ou leitura nova) volta para "Todos" em vez de esconder tudo.
  const category = picked && categories.includes(picked) ? picked : null;
  const shown = useMemo(() => catalogGridPresets(presets, { query, category }), [presets, query, category]);
  if (!hasGrid) return null;
  return (
    <>
      <PluginsField icon="Search" value={query} onChangeText={setQuery} placeholder={m.integrations_search_placeholder()} returnKeyType="search" />
      {categories.length > 1 ? (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.chips}>
          <Chip label={m.integrations_filter_all()} selected={!category} onPress={() => setPicked(null)} />
          {categories.map((c) => (
            <Chip key={c} label={integrationCategoryLabel(c) ?? c} selected={category === c} onPress={() => setPicked(c)} />
          ))}
        </ScrollView>
      ) : null}
      {shown.length === 0 ? (
        <InfoNotice text={m.integrations_catalog_none_match()} />
      ) : shown.map((preset) => {
        const card = (
          <Card key={preset.id} compact>
            <View style={styles.heroTop}>
              <IntegrationIcon brand={preset.brand} name={preset.name} />
              <View style={styles.heroTexts}>
                <Text style={[styles.rowName, { color: p.ink }]}>{preset.name}</Text>
                <Text style={[styles.meta, { color: p.sub }]} numberOfLines={2}>{preset.description}</Text>
              </View>
            </View>
            <ServiceStatus preset={preset} state={presetConnection(preset.id, integrations)} busy={busyId === preset.id} onConnect={onConnect}
              onOpen={onOpen} />
          </Card>
        );
        return preset.id === 'slack-app' ? <TourAnchor key={preset.id} id="settings-integrations-slack">{card}</TourAnchor> : card;
      })}
    </>
  );
}

/** Rodapé do catálogo: MCP próprio pelo endereço ou comando, e reler a lista. */
export function CustomFooter({ onCustom, onRefresh, refreshing }: { onCustom: () => void; onRefresh: () => void; refreshing: boolean }) {
  const p = usePalette();
  return (
    <Card compact>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_custom_footer()}</Text>
      <View style={styles.buttons}>
        <ActionButton label={m.integrations_add_custom()} onPress={onCustom} />
        <ActionButton kind="ghost" label={m.integrations_refresh()} busy={refreshing} onPress={onRefresh} />
      </View>
    </Card>
  );
}

/** "Encontradas nos seus agentes": filtro por agente, adicionar, já adicionada e não suportado, como antes. */
export function FoundSection({ found, foundError, shown, agents, agent, onAgent, onAdd, onRetry }: {
  found: AgentMcpScan | null; foundError: string; shown: AgentMcpServer[]; agents: AgentMcpAgent[]; agent: AgentMcpAgent | null;
  onAgent: (a: AgentMcpAgent | null) => void; onAdd: (s: AgentMcpServer) => void; onRetry: () => void;
}) {
  const group: ReactNode = (
    <MachineGroup>
      {!found && foundError ? (
        <>
          <MachineRow title={m.integrations_found_error()} description={foundError} danger />
          <MachineRow title={m.integrations_retry()} action onPress={onRetry} />
        </>
      ) : !found ? (
        <MachineRow title={m.integrations_found_loading()} />
      ) : found.servers.length === 0 ? (
        <MachineRow title={m.integrations_found_empty()} description={m.integrations_found_empty_hint()} />
      ) : (
        shown.map((item) => <FoundAgentServerRow key={item.suggested_id} server={item} onAdd={onAdd} />)
      )}
    </MachineGroup>
  );
  return (
    <>
      <SectionHead title={m.integrations_found_heading()} hint={m.integrations_found_hint()} />
      {found && foundError ? <Notice text={foundError} error /> : null}
      {found && found.unreadable.length > 0 ? (
        <InfoNotice text={m.integrations_found_unreadable({ files: found.unreadable.map((u) => u.file).join(', ') })} />
      ) : null}
      {agents.length > 1 ? (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.chips}
          accessibilityLabel={m.integrations_found_filter()}>
          <Chip label={m.integrations_found_filter_all()} selected={!agent} onPress={() => onAgent(null)} />
          {agents.map((a) => <Chip key={a} label={agentMcpAgentName(a)} selected={agent === a} onPress={() => onAgent(a)} />)}
        </ScrollView>
      ) : null}
      {/* A dica diz "toque para adicionar": só aponta a seção quando há o que adicionar. */}
      {found && found.servers.length > 0 ? <TourAnchor id="settings-integrations-found">{group}</TourAnchor> : group}
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  heroTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  heroTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  heroLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  heroCount: { ...theme.type.heading },
  mark: { width: 44, height: 44, borderRadius: theme.base.radius.md, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  strong: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 20 },
  meta: { ...theme.type.meta },
  flex: { flex: 1, minWidth: 0 },
  buttons: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  end: { justifyContent: 'flex-end' },
  between: { justifyContent: 'space-between', flexWrap: 'nowrap' },
  bannerLine: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  bannerText: { flex: 1, fontSize: theme.base.text.sm, lineHeight: 20 },
  list: { borderRadius: theme.base.radius.lg, borderWidth: 1, overflow: 'hidden' },
  groupLabel: { ...theme.type.caption, fontWeight: theme.base.weight.semibold, textTransform: 'uppercase', letterSpacing: 0.6,
    paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1] },
  row: { minHeight: 60, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2], borderTopWidth: 1 },
  rowTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  rowName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  addRow: { minHeight: 48, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5], borderTopWidth: 1 },
  addText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  service: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  statusBlock: { gap: theme.base.space[1] },
  linkRow: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 32 },
  link: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  chips: { gap: theme.base.space[2], paddingHorizontal: theme.base.space[1] },
}));
