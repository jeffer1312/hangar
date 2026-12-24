import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { agentPickerRows, modelFavoriteKey, parseStatusLine, PICKER_FAVORITES, providerName, type AgentAccount, type ClaudeProviderSource, type PickerRow, type Provider } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { useSessions } from '../stores/sessions';
import { useServers } from '../stores/servers';
import { ensureAgentModels, useAgentModels } from '../stores/agentModels';
import { sessionAccountLabel } from './sessionAccountLabel';
import { SessionAccountSummary } from './SessionAccountSummary';
import { ClaudeProviderSettings, useClaudeProviderEngines } from './ClaudeProviderSettings';
import { canTransferSession } from './ConversationTransfer';
import { Sheet } from '../ui/Sheet';
import { tallSheetHeight } from '../ui/sheetHeight';
import { UsagePanel } from './UsagePanel';
import { SessionSettingsContent, SessionSettingsFrame, SessionSettingsLink } from './SessionSettingsFrame';
import { EffortSection, Empty, Failure, Notice, Probe, Segments, Separator, Skeleton, Title, type EffortView } from './SessionSettingsParts';
import { SettingsList } from '../ui/SettingsList';
import { Icon, type IconName } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { reportTourAction } from '../features/tour/anchors';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { useModelControl } from '../features/pills/modelControl';
import { ModelPicker, pickerRow, PICKER_PROVIDERS, type PickerTab } from '../features/pills/ModelPicker';
import { useModelHandoff } from '../features/pills/useModelHandoff';
import { useEffortControl } from '../features/pills/effortControl';
import { SPEED_TIERS, speedHint, speedLabel, useServiceTierControl, type Tier } from '../features/pills/serviceTierControl';
import { haptic } from '../ui/haptics';
import { usePermissionControl } from '../features/pills/permissionControl';
import { approvalShortLabel, useCodexApproval } from '../features/pills/codexApproval';
import { permissionLabel } from '../features/pills/permissionLabel';
import { modelItemKey, reconcileChosen, type Chosen } from '../features/pills/pills';

interface Props {
  serverId: string;
  name: string;
  provider: string | null;
  headless: boolean;
  openRequest?: { which: 'model' | 'effort' | 'mode' | 'account' | 'usage'; n: number } | null;
  /** Id da peça para o tour: o próprio botão da pílula, sem nó a mais entre ela e o Enviar. */
  tourAnchor?: string;
}

const MODE_ICON: Record<string, IconName> = {
  yolo: 'ShieldCheck', manual: 'Hand', auto: 'Sparkles', acceptEdits: 'Pencil', plan: 'Diamond', bypassPermissions: 'Zap', dontAsk: 'ShieldOff',
};
const APPROVAL_ICON: Record<string, IconName> = { 'Ask for approval': 'Hand', 'Approve for me': 'Sparkles', 'Full Access': 'Zap' };
const SWITCHABLE_HARNESSES = ['claude', 'codex', 'kimi', 'antigravity'];
const NO_ACCOUNTS: AgentAccount[] = [];

export function SessionSettingsButton({ serverId, name, provider, headless, openRequest, tourAnchor }: Props) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const server = useServers((s) => s.servers.find((row) => row.id === serverId) ?? null);
  const session = useSessions((s) => s.rows.find((row) => row.serverId === serverId && row.name === name) ?? null);
  const isSwitchableHarness = !!provider && SWITCHABLE_HARNESSES.includes(provider);
  const ownSession = session?.guest_kind !== 'pair' && !!server && !server.removed && !server.invite && !server.inviteEnded;
  const canSwitchAccount = isSwitchableHarness && ownSession;
  // O OpenCode não tem conta para trocar, mas a conversa dele vai para outro agente.
  const canTransferHarness = (isSwitchableHarness || provider === 'opencode') && ownSession && !session?.engine && session?.state !== 'dead' && session?.handoff?.state !== 'running' && canTransferSession(session);
  const account = session ? sessionAccountLabel(session) : null;
  const displayedAccount = account ?? (canSwitchAccount && provider ? providerName(provider as Provider) : null);
  const chat = chatStore(serverId, name);
  const statusLine = chat.use((s) => s.statusLine);
  // A sessão leva o esforço que a lista resolveu, que vale também sem a barra do Hangar.
  const statusModel = useMemo(() => parseStatusLine(statusLine, session), [statusLine, session]);
  const [chosen, setChosen] = useState<Chosen>({});
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<'model' | 'session' | 'usage'>('model');
  const [detail, setDetail] = useState<'mode' | 'approval' | null>(null);
  const own = provider ?? 'claude';
  const [pickerTab, setPickerTab] = useState(own);
  const [applyingModel, setApplyingModel] = useState<string | null>(null);
  const [providerBusy, setProviderBusy] = useState(false);
  const providerInventory = useClaudeProviderEngines(server, open && provider === 'claude' && canSwitchAccount && !!session?.lifecycle_id);
  const source = provider === 'claude' && session?.lifecycle_id && session.jsonl && !session.guest_kind && canSwitchAccount
    ? { lifecycle_id: session.lifecycle_id, jsonl: session.jsonl, headless: !!session.headless, engine: session.engine ?? null,
      engine_account: session.engine_account ?? null, engine_binding: session.engine_binding ?? null } : null;
  const providerCatalog = source && server && providerInventory.result?.inventory?.claude_provider_switch ? providerInventory.result.inventory : null;
  const applyProviderModel = (origin: ClaudeProviderSource) => {
    const current = useSessions.getState().rows.find(row => row.serverId === serverId && row.name === name);
    const connected = useServers.getState().servers.find(row => row.id === serverId);
    if (current?.jsonl !== origin.jsonl || current.lifecycle_id !== origin.lifecycle_id || current.provider !== 'claude'
      || connected?.baseUrl !== server?.baseUrl || connected?.token !== server?.token) return;
    setChosen({}); setPickerTab(own); setOpen(false);
  };
  const afterDismiss = useRef<(() => void) | null>(null);
  const { height } = useWindowDimensions();
  const close = useCallback(() => { if (!providerBusy) setOpen(false); }, [providerBusy]);
  const navigateAfterClose = (path: string) => {
    afterDismiss.current = () => router.push(path as never);
    close();
  };
  useEffect(() => {
    setChosen((cur) => {
      const next = cur.model && cur.model === session?.model ? { ...cur, model: null } : reconcileChosen(statusModel, cur);
      return next.model === cur.model ? cur : next;
    });
  }, [statusModel, session?.model]);
  const isCodex = provider === 'codex';
  const isClaude = !provider || provider === 'claude';
  const permission = usePermissionControl({ serverId, name,
    provider: isCodex ? 'codex' : isClaude ? 'claude' : provider === 'antigravity' ? 'antigravity' : provider === 'kimi' ? 'kimi'
      : provider === 'opencode' ? 'opencode' : null });
  const approval = useCodexApproval({ serverId, name, headless, enabled: isCodex });
  const choose = useCallback((next: Chosen) => { setChosen(next); setTab('model'); setDetail(null); }, []);
  const model = useModelControl({ serverId, name, provider, chosen, onChosen: choose, close });
  const effort = useEffortControl({ serverId, name, provider, model: model.model, chosen, onChosen: choose, close });
  const fast = useServiceTierControl({ serverId, name, provider, model: model.model, open });
  useEffect(() => {
    if (!openRequest?.n || (openRequest.which === 'effort' && effort.hidden)) return;
    openAt(openRequest.which === 'usage' ? 'usage' : openRequest.which === 'mode' || openRequest.which === 'account' ? 'session' : 'model');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openRequest?.n]);
  useEffect(() => {
    if (!open) return;
    void model.load();
    if (isCodex && headless) void approval.load();
    // Só ao abrir: recarregar a cada statusline nova piscaria a lista aberta.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => {
    if (open) void effort.load();
    // Os níveis acompanham o modelo, sem reler a cada atualização de tokens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, model.model]);
  const plan = permission.current === 'plan';
  const icon = permission.current
    ? (isCodex && !plan ? (approval.current ? APPROVAL_ICON[approval.current] : undefined) : MODE_ICON[permission.current])
    : undefined;
  const modeText = permission.current
    ? (isCodex ? (plan ? m.chat_mode_plan() : m.chat_mode_normal()) : permissionLabel(permission.current, provider ?? undefined)) : null;
  const pickMode = async (mo: string) => {
    if (mo === permission.current || await permission.select(mo)) setDetail(null);
  };
  const pickApproval = async (mo: string) => {
    if (mo === approval.current || await approval.select(mo)) setDetail(null);
  };
  const accountHeader = <>
      <Title text={m.cota_conta_ativa()} />
      {open && displayedAccount && session && server && !server.removed && !server.invite && !server.inviteEnded ? <SessionAccountSummary
        key={JSON.stringify([serverId, name, server.baseUrl, server.token, session.conta, session.engine, session.jsonl])}
        server={server} session={session} label={displayedAccount}
        onPress={canSwitchAccount ? () => navigateAfterClose(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}/account`) : undefined} />
        : displayedAccount ? <Text style={styles.note}>{displayedAccount}</Text> : null}
      <Separator />
    </>;
  const modeControls = permission.enabled ? <>
      {permission.options.length ? <SettingsList comfortable searchable={false}
        items={permission.options.map((mo) => ({ id: mo, label: isCodex ? (mo === 'plan' ? m.chat_mode_plan() : m.chat_mode_normal()) : permissionLabel(mo, provider ?? undefined), selected: mo === permission.current, disabled: permission.applying }))}
        onPick={(mo) => void pickMode(mo)} /> : null}
      {permission.probing ? <Skeleton rows={1} /> : permission.canProbe ? <Probe hint={m.native_mode_probe_hint()} onPress={() => void permission.probe()} />
        : permission.noCycle ? <Empty text={m.permissao_sem_ciclo()} /> : null}
      <Notice text={permission.notice} />
    </> : null;
  const approvalControls = permission.enabled && isCodex ? <>
      {approval.loading ? <Skeleton rows={3} /> : approval.error ? <Failure text={approval.error} onRetry={() => void approval.load()} />
        : approval.modes ? (approval.modes.length ? <SettingsList comfortable searchable={false}
          items={approval.modes.map((mo) => ({ id: mo.name, label: approvalShortLabel(mo.name), hint: mo.desc, selected: mo.name === approval.current, disabled: approval.applying }))}
          onPick={(mo) => void pickApproval(mo)} /> : <Empty text={headless ? m.permissao_codex_headless_sem_lista() : m.permissao_codex_sem_lista()} />)
          : <Probe hint={m.native_codex_permission_probe_hint()} onPress={() => void approval.load()} />}
      <Notice text={approval.notice} />
    </> : null;
  // Os modelos dos outros agentes, para levar a conversa a um deles. `null` é servidor sem a rota: ali fica só a tela da conta.
  const agentModels = useAgentModels(server, open && tab === 'model' && canTransferHarness);
  const accounts = (open && agentModels?.data?.agents) || NO_ACCOUNTS;
  // O OpenCode só entra na barra quando a máquina o tem: ele não traz conta, e a aba vazia não diria isso.
  const openCode = !!agentModels?.data && [...agentModels.data.agents, ...agentModels.data.loading, ...agentModels.data.failed].some((it) => it.provider === 'opencode');
  const others = useMemo(() => canTransferHarness && agentModels?.data !== null
    ? [...SWITCHABLE_HARNESSES, ...(openCode ? ['opencode'] : [])].filter((it) => it !== own) : [],
    [canTransferHarness, agentModels?.data === null, openCode, own]);
  const handoff = useModelHandoff({ server, session, accounts, failed: agentModels?.data?.failed, onDone: close });
  const pendingKey = handoff.pending ? modelFavoriteKey(handoff.pending.agent, handoff.pending.id) : null;
  const pickerRows = useMemo(() => [...model.items.map((item) => pickerRow(own, item)), ...agentPickerRows(accounts, others)],
    [model.items, accounts, others, own]);
  const providersFailed = !!source && !!providerInventory.result?.failed;
  // "Tentar de novo" esvazia o resultado: a aba aberta espera a releitura no lugar.
  const providersReading = !!source && pickerTab === PICKER_PROVIDERS && !providerInventory.result;
  const tabs: PickerTab[] = [{ id: PICKER_FAVORITES }, { id: own }, ...others.map((id) => ({ id })),
    ...(providerCatalog || providersFailed || providersReading ? [{ id: PICKER_PROVIDERS }] : [])];
  // A aba pode sumir com a folha aberta: outra conversa, provedor que saiu, servidor sem a rota.
  const shownTab = tabs.some((it) => it.id === pickerTab) ? pickerTab : own;
  const openTab = (id: string) => { handoff.choose(null); setPickerTab(id); };
  const openAt = (next: typeof tab) => { setTab(next); setDetail(null); openTab(own); setOpen(true); };
  const pickRow = async (row: PickerRow) => {
    if (row.agent !== own) {
      // A aba dos provedores não tem pé, e é nele que a troca se confirma.
      if (shownTab === PICKER_PROVIDERS) openTab(own);
      handoff.choose(row);
      return;
    }
    // O aviso da troca aparece na aba do próprio agente ou nos favoritos.
    if (shownTab === PICKER_FAVORITES) handoff.choose(null); else openTab(own);
    const item = model.items.find((it) => modelItemKey(it) === row.id);
    if (!item || item.selected || applyingModel) return;
    setApplyingModel(modelFavoriteKey(row.agent, row.id));
    try { await model.select(item); } finally { setApplyingModel(null); }
  };
  const elsewhere = others.includes(shownTab);
  const read = !!agentModels?.data && !agentModels.data.loading.some((it) => it.provider === shownTab);
  const found = accounts.some((it) => it.provider === shownTab);
  const failed = !!agentModels?.error || !!agentModels?.data?.failed.some((it) => it.provider === shownTab);
  const retryOthers = () => { if (server) void ensureAgentModels(server, true); };
  const status = shownTab === own ? { loading: model.loading, error: model.error, onRetry: () => void (model.refresh ?? model.load)() }
    : shownTab === PICKER_FAVORITES ? { loading: model.loading || (!!others.length && !agentModels?.data && !agentModels?.error),
      error: model.error, onRetry: () => void (model.refresh ?? model.load)() }
    : !elsewhere || found ? {}
      : failed ? { error: m.criar_modelos_erro(), onRetry: retryOthers }
        : { loading: !read, emptyText: m.mobile_picker_no_account({ agent: providerName(shownTab as Provider) }) };
  const pendingAgent = handoff.pending ? providerName(handoff.pending.agent as Provider) : '';
  const footer = handoff.pending ? <>
      <EffortSection model={handoff.pending.label} effort={{ hidden: !handoff.levels.length, applying: handoff.busy,
        items: handoff.levels.map((level) => ({ label: level, selected: level === handoff.effort })),
        select: async (level) => handoff.setEffort(level), clear: () => handoff.setEffort('') }} />
      {handoff.account && handoff.pending.agent === 'opencode' ? null
        : <Text style={styles.note}>{handoff.account ? m.mobile_picker_handoff_account({ account: handoff.account.label }) : m.mobile_picker_no_account({ agent: pendingAgent })}</Text>}
      {(handoff.account?.used_pct ?? 0) >= 95 ? <Text style={[styles.note, styles.warning]}>{m.native_session_transfer_quota_low({ pct: Math.round(handoff.account!.used_pct!) })}</Text> : null}
      <Notice text={handoff.error} />
      <Pressable onPress={() => void handoff.start()} disabled={handoff.busy || !handoff.account} accessibilityRole="button"
        accessibilityLabel={m.mobile_picker_handoff_go({ agent: pendingAgent })} accessibilityState={{ disabled: handoff.busy || !handoff.account, busy: handoff.busy }}
        style={({ pressed }) => [styles.go, (pressed || handoff.busy || !handoff.account) && styles.busy]}>
        {handoff.busy ? <ActivityIndicator size="small" color={theme.ink.onAccent} /> : <Text style={styles.goText}>{m.mobile_picker_handoff_go({ agent: pendingAgent })}</Text>}
      </Pressable>
    </> : <EffortSection effort={{ ...effort, hidden: own === 'antigravity' }} model={model.display} />;
  const providersPane = !source || shownTab !== PICKER_PROVIDERS ? null
    : providersReading ? <Skeleton rows={3} />
    : providersFailed ? <Failure text={m.native_claude_provider_read_failed()} onRetry={providerInventory.reload} />
    : server && providerCatalog ? <ClaudeProviderSettings key={JSON.stringify([serverId, name])} server={server} name={name} source={source}
        ready={session?.state === 'idle'} inventory={providerCatalog} onBusy={setProviderBusy}
        onApplied={applyProviderModel} onCancel={() => setPickerTab(own)} reloadProviders={providerInventory.reload} /> : null;
  return <SessionSettingsControl tourAnchor={tourAnchor} onOpen={() => { reportTourAction('model'); openAt('model'); }}
    model={model} effort={effort} fast={fast} plan={plan} icon={icon} modeText={modeText}
    panel={<Sheet open={open} onDismiss={() => {
      const action = afterDismiss.current;
      afterDismiss.current = null;
      close();
      action?.();
    }} sizes={['auto']} dismissible={!providerBusy && !handoff.busy}>
      <SessionSettingsFrame height={tallSheetHeight(height)}
        title={detail === 'mode' ? m.native_ctl_mode_title() : m.composer_codex_approval()}
        tab={detail ? undefined : tab} onTab={next => { setTab(next); setDetail(null); }}
        locked={providerBusy || handoff.busy} onBack={detail ? () => setDetail(null) : undefined} onClose={() => { if (!handoff.busy) close(); }}>
          {tab === 'model' ? <ModelPicker tabs={tabs} tab={shownTab} onTab={openTab} rows={pickerRows} onPick={(row) => void pickRow(row)}
            selectedKey={pendingKey} busyKey={applyingModel} disabled={providerBusy || handoff.busy} notice={shownTab === own || shownTab === PICKER_FAVORITES ? model.notice : null} {...status}
            othersError={others.length && agentModels?.error ? m.criar_modelos_erro() : null} onRetryOthers={retryOthers}
            onRefresh={shownTab === own && model.refresh ? () => void model.refresh?.() : undefined} pane={providersPane}
            header={elsewhere && found ? <Text style={styles.handoffNote}>{m.mobile_picker_handoff_note({ agent: providerName(shownTab as Provider) })}</Text> : null}
            footer={shownTab === PICKER_PROVIDERS ? null : footer} /> : tab === 'session' ? <SessionSettingsContent>
            {detail === 'mode' ? modeControls : detail === 'approval' ? approvalControls : <>
              {accountHeader}
              {permission.enabled ? <SessionSettingsLink label={m.native_ctl_mode_title()} value={modeText ?? '—'} onPress={() => setDetail('mode')} /> : null}
              <FastControl fast={fast} comfortable />
              {permission.enabled && isCodex ? <SessionSettingsLink label={m.composer_codex_approval()} value={approval.current ? approvalShortLabel(approval.current) : m.native_ctl_probe()} onPress={() => setDetail('approval')} /> : null}
            </>}
          </SessionSettingsContent>
            : <UsagePanel serverId={serverId} name={name} showTitle={false}
              onOpenLimits={() => navigateAfterClose(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}/codex-limits`)} />}
      </SessionSettingsFrame>
    </Sheet>} />;
}

type ModelView = Pick<ReturnType<typeof useModelControl>, 'display' | 'items' | 'select'> &
  Partial<Pick<ReturnType<typeof useModelControl>, 'failed' | 'loading' | 'error' | 'notice' | 'load' | 'refresh'>>;
export type FastView = Pick<ReturnType<typeof useServiceTierControl>, 'tier' | 'available' | 'choose'> &
  Partial<Pick<ReturnType<typeof useServiceTierControl>, 'hidden' | 'fast' | 'ultrafast' | 'loading' | 'applying' | 'error' | 'notice' | 'load'>>;

// A criação entrega escolhas locais; só o controlador do chat conhece uma sessão viva.
export function SessionSettingsControl({ onOpen, model, effort, fast, plan = false, icon, glyph, leading, modeText, panel, tourAnchor }: {
  onOpen: () => void;
  model: Pick<ModelView, 'display' | 'failed'>; effort: Pick<EffortView, 'hidden' | 'value'>; fast: Pick<FastView, 'tier'>;
  // `glyph`: o chip mostra só ele e a seta; modelo e esforço seguem no valor lido e no painel.
  // `leading`: vem antes do modelo e do esforço, como o logo do agente na pílula do PC.
  plan?: boolean; icon?: IconName; glyph?: ReactNode; leading?: ReactNode; modeText?: string | null;
  // Em função quando o painel se prende à pílula; `null` na miniatura, que só mostra.
  panel: ReactNode | ((anchor: View | null) => ReactNode);
  tourAnchor?: string;
}) {
  const { theme } = useUnistyles();
  const anchor = useRef<View | null>(null);
  const tour = useTourAnchor(tourAnchor ?? null);
  const tourRef = tour.ref;
  const setAnchor = useCallback((view: View | null) => { anchor.current = view; tourRef(view); }, [tourRef]);
  const tint = plan ? theme.tokens.accent.base : theme.tokens.text.secondary;
  const effortText = !plan && !effort.hidden && effort.value ? effort.value : null;
  return <>
    <Pressable ref={setAnchor} onLayout={tour.onLayout} onPress={onOpen} hitSlop={{ top: 7, bottom: 7 }}
      style={({ pressed }) => [styles.chip, { backgroundColor: plan ? theme.tokens.accent.dim : pressed ? theme.tokens.bg.hover : theme.tokens.fillSubtle }]}
      accessibilityRole="button" accessibilityLabel={m.composer_session_settings()} accessibilityHint={m.composer_session_settings_hint()}
      accessibilityValue={{ text: [modeText, model.display, effortText, fast.tier !== 'default' ? speedLabel(fast.tier) : null].filter(Boolean).join(', ') }}>
      {icon ? <Icon name={icon} size={13} color={tint} /> : null}
      {leading}
      {glyph ?? <Text style={styles.chipText} numberOfLines={1}>
        {plan ? <Text style={[styles.chipStrong, { color: tint }]}>{`${m.chat_mode_plan()} · `}</Text> : null}
        <Text style={[plan ? { color: tint } : styles.chipStrong, !plan && { color: model.failed ? theme.tokens.status.error : theme.tokens.text.primary }]}>{model.display}</Text>
        {effortText ? <Text style={{ color: theme.tokens.text.secondary }}>{` ${effortText}`}</Text> : null}
        {fast.tier !== 'default' ? <Text style={{ color: theme.tokens.text.secondary }}>{` · ${speedLabel(fast.tier)}`}</Text> : null}
      </Text>}
      <Icon name="ChevronDown" size={13} color={tint} />
    </Pressable>
    {typeof panel === 'function' ? panel(anchor.current) : panel}
  </>;
}

export function FastControl({ fast, comfortable = false }: { fast: FastView; comfortable?: boolean }) {
  const { theme } = useUnistyles();
  if (fast.hidden) return null;
  const hint = !fast.available ? m.native_ctl_fast_unavailable()
    : [speedHint(fast.tier), fast.ultrafast ? null : m.native_ctl_speed_ultrafast_unavailable()].filter(Boolean).join(' ');
  const tiers = SPEED_TIERS.map((tier) => ({ id: tier, label: speedLabel(tier), selected: fast.tier === tier,
    hint: !fast.available ? m.native_ctl_fast_unavailable() : tier === 'ultrafast' && !fast.ultrafast ? m.native_ctl_speed_ultrafast_unavailable() : speedHint(tier),
    disabled: !fast.available || !!fast.applying || (tier === 'ultrafast' && !fast.ultrafast) || (tier === 'priority' && fast.fast === false) }));
  return <>
    <Text style={comfortable ? styles.settingText : styles.speedLabel}>{m.native_ctl_speed()}</Text>
    {fast.loading ? <Skeleton rows={1} /> : fast.error ? <Failure text={fast.error} onRetry={() => void fast.load?.()} /> : <>
      {comfortable ? <View style={styles.efforts} accessibilityRole="radiogroup" accessibilityLabel={m.native_ctl_speed()}>
        {tiers.map(({ id: tier, selected, disabled }) => {
          return <Pressable key={tier} disabled={disabled} hitSlop={{ top: 4, bottom: 4 }}
            onPress={() => { if (selected) return; haptic.selection(); void fast.choose(tier); }}
            style={({ pressed }) => [styles.effort, styles.share,
              { backgroundColor: selected ? theme.tokens.accent.dim : pressed ? theme.tokens.fillSubtle : 'transparent' }, disabled && styles.busy]}
            accessibilityRole="radio" accessibilityLabel={speedLabel(tier)}
            accessibilityState={{ selected, checked: selected, disabled, busy: selected && !!fast.applying }}>
            <Text style={[styles.effortText, selected && styles.effortOn]} numberOfLines={1}>{speedLabel(tier)}</Text>
          </Pressable>;
        })}
      </View> : <Segments items={tiers} label={m.native_ctl_speed()} onPick={(id) => { haptic.selection(); void fast.choose(id as Tier); }} />}
      {comfortable ? <Text style={styles.note}>{hint}</Text> : null}
    </>}
    {fast.applying ? <Skeleton rows={1} /> : null}<Notice text={fast.notice} />
  </>;
}
const styles = StyleSheet.create((theme) => ({
  settingText: { flex: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  chip: { flexShrink: 1, minWidth: 0, height: 30, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2] },
  chipText: { flexShrink: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  chipStrong: { fontWeight: theme.base.weight.semibold },
  efforts: { flexDirection: 'row', gap: theme.base.space[0.5], paddingHorizontal: theme.base.space[1], paddingBottom: theme.base.space[0.5] },
  effort: { minHeight: 30, justifyContent: 'center', alignItems: 'center', paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm },
  share: { flex: 1, minWidth: 0, paddingHorizontal: theme.base.space[0.5] },
  effortText: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  effortOn: { color: theme.tokens.text.primary, fontWeight: theme.base.weight.semibold },
  busy: { opacity: 0.6 },
  note: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  warning: { color: theme.tokens.status.warning },
  speedLabel: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  handoffNote: { marginBottom: theme.base.space[1.5], padding: theme.base.space[3], fontSize: theme.base.text.xs, color: theme.tokens.text.secondary,
    borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.fillSubtle },
  go: { minHeight: 50, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.accent.base },
  goText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent },
}));
