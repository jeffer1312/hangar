import { useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  errorText, folderLabel, launchEffortLevels, launchFromCard, machineLabel, ownUpdatableServers, providerName, type AssistantDismissReason,
  type AssistantTaskSuggestion, type Provider, type Server,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon, type IconName } from '../../ui/Icon';
import { StateDot } from '../../ui/StateDot';
import { haptic } from '../../ui/haptics';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { isDemoUrl } from '../../net/demo';
import { useSettingsColors, withAlpha } from '../config/colors';
import { ProviderTrack } from '../create/ProviderChoice';
import { recentCwds, samePath } from '../create/folderGroups';
import { effortLabel } from '../pills/pills';
import { Button } from './AssistantPageParts';
import { AssistantMark } from './AssistantMark';
import { effortFor, folderChoices, machineChange, machineForServer } from './suggestion';
import { accountsKey, checkTypedFolder, loadAccounts, loadModels, loadProjects, loadProviders, modelsKey, projectsKey, providersKey, typedFolder, useLoaded,
  type Loaded, type TypedFolder } from './suggestionData';
import { SuggestionIdentities, SuggestionIdentitiesLoading, useChoiceServer, type SuggestionHandlers } from './SuggestionCard';
import {
  chooseNewSession, closeSuggestionSheet, currentLaunch, editLaunch, setSendTarget, useSuggestionState, type SuggestionSheetHint, type SuggestionSheetPart,
} from './suggestionState';
import * as m from '@hangar/core/src/paraglide/messages';

const RECENT_FOLDERS = 12;

/** As folhas da frase de sugestão, uma por conversa: as listas só montam na primeira abertura. */
export function SuggestionSheets({ handlers, onDismiss }: {
  handlers: SuggestionHandlers; onDismiss: (card: AssistantTaskSuggestion, reason: AssistantDismissReason) => void;
}) {
  const sheet = useSuggestionState((s) => s.sheet);
  const listOpen = !!sheet && sheet.part !== 'dismiss';
  const dismissOpen = sheet?.part === 'dismiss';
  // O TrueSheet desenha os filhos mesmo fechado: cada folha nasce na primeira abertura e o conteúdo some ao fechar.
  const [listShown, setListShown] = useState(false);
  const [dismissShown, setDismissShown] = useState(false);
  if (listOpen && !listShown) setListShown(true);
  if (dismissOpen && !dismissShown) setDismissShown(true);
  const [last, setLast] = useState(sheet);
  if (sheet && sheet !== last) setLast(sheet);
  const shownSheet = sheet ?? last;
  return <>
    {listShown ? <Sheet open={listOpen} sizes={['medium', 'large']} scrollable onDismiss={closeSuggestionSheet}>
      {listOpen && shownSheet && shownSheet.part !== 'dismiss'
        ? <PartList key={`${shownSheet.card.id}:${shownSheet.part}`} card={shownSheet.card} part={shownSheet.part} hint={shownSheet.hint}
          handlers={handlers} /> : null}
    </Sheet> : null}
    {dismissShown ? <Sheet open={dismissOpen} sizes={['auto']} onDismiss={closeSuggestionSheet}>
      {shownSheet ? <DismissMenu card={shownSheet.card} onPick={(reason) => { closeSuggestionSheet(); onDismiss(shownSheet.card, reason); }} /> : null}
    </Sheet> : null}
  </>;
}

const TITLES: Record<Exclude<SuggestionSheetPart, 'dismiss'>, () => string> = {
  machine: m.assistant_suggest_machine_title, cwd: m.assistant_suggest_folder_title, agent: m.assistant_suggest_agent_title,
  account: m.assistant_suggest_account_title, target: m.assistant_suggest_target_title,
};
const REASON: Record<Exclude<SuggestionSheetPart, 'dismiss'>, 'machine' | 'cwd' | 'agent' | 'account' | null> = {
  machine: 'machine', cwd: 'cwd', agent: 'agent', account: 'account', target: null,
};

function PartList({ card, part, hint, handlers }: {
  card: AssistantTaskSuggestion; part: Exclude<SuggestionSheetPart, 'dismiss'>; hint?: SuggestionSheetHint; handlers: SuggestionHandlers;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  const key = REASON[part];
  // O motivo do Assistente para o alvo é o da máquina: foi ela que achou a sessão.
  const reason = key ? card.reasons?.[key] : card.reasons?.machine;
  return <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.fill}>
    <ScrollView style={styles.fill} contentContainerStyle={[styles.inner, { paddingBottom: insets.bottom + theme.base.space[3] }]}
      keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
      <Text style={styles.title} accessibilityRole="header">{TITLES[part]()}</Text>
      {hint === 'pick-folder' && part === 'cwd' ? <View style={styles.hint} accessibilityLiveRegion="polite">
        <Icon name="Folder" size={14} color={c.accent} />
        <Text style={[styles.hintText, { color: c.accentText }]}>{m.assistant_suggest_pick_folder_first()}</Text>
      </View> : null}
      {reason ? <View style={[styles.why, { borderBottomColor: c.border }]} accessible accessibilityLabel={m.assistant_suggest_why_label({ why: reason })}>
        <Icon name="Sparkles" size={14} color={c.accent} />
        <Text style={styles.whyText}>{reason}</Text>
      </View> : null}
      {part === 'machine' ? <MachinePart card={card} handlers={handlers} />
        : part === 'cwd' ? <FolderPart card={card} handlers={handlers} />
        : part === 'agent' ? <AgentPart card={card} handlers={handlers} />
        : part === 'account' ? <AccountPart card={card} handlers={handlers} />
        : <TargetPart card={card} handlers={handlers} />}
    </ScrollView>
  </KeyboardAvoidingView>;
}

/** A linha de opção: ícone, nome (e a explicação embaixo), o que está à direita e o ✓ da escolhida. */
function Option({ icon, label, desc, meta, selected, disabled, danger, role = 'radio', onPress }: {
  icon?: ReactNode; label: string; desc?: string; meta?: ReactNode; selected?: boolean; disabled?: boolean; danger?: boolean;
  /** `button`: a linha faz uma ação (o descarte), não escolhe um valor. */
  role?: 'radio' | 'button'; onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <Pressable onPress={() => { haptic.selection(); onPress(); }} disabled={disabled} accessibilityRole={role}
    accessibilityLabel={[label, desc].filter(Boolean).join(', ')}
    accessibilityState={role === 'radio' ? { selected: !!selected, checked: !!selected, disabled: !!disabled } : { disabled: !!disabled }}
    style={({ pressed }) => [styles.option, { backgroundColor: selected ? c.accentDim : pressed ? withAlpha(theme.tokens.text.primary, 0.06) : 'transparent' },
      disabled && styles.off]}>
    {icon ? <View style={[styles.optionIcon, { backgroundColor: withAlpha(theme.tokens.text.primary, 0.05), borderColor: c.border }]}>{icon}</View> : null}
    <View style={styles.optionText}>
      <Text style={[styles.optionLabel, danger && { color: theme.tokens.status.error }]} numberOfLines={1}>{label}</Text>
      {desc ? <Text style={styles.optionDesc} numberOfLines={2}>{desc}</Text> : null}
    </View>
    {meta ? <View style={styles.optionMeta}>{meta}</View> : null}
    <View style={styles.check}>{selected ? <Icon name="Check" size={16} color={c.accent} /> : null}</View>
  </Pressable>;
}

const Section = ({ children }: { children: string }) => <Text style={styles.section} accessibilityRole="header">{children}</Text>;
const MetaText = ({ children }: { children: string }) => <Text style={styles.metaText} numberOfLines={1}>{children}</Text>;

function Search({ value, onChange, placeholder }: { value: string; onChange: (v: string) => void; placeholder: string }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <View style={[styles.search, { borderColor: c.border, backgroundColor: withAlpha(theme.tokens.text.primary, 0.04) }]}>
    <Icon name="Search" size={14} color={c.faint} />
    <TextInput value={value} onChangeText={onChange} placeholder={placeholder} accessibilityLabel={placeholder} placeholderTextColor={c.faint}
      autoCorrect={false} autoCapitalize="none" returnKeyType="search" style={styles.searchInput} />
  </View>;
}

function Loading<T>({ value, children }: { value: Loaded<T> & { retry: () => void }; children: (data: T) => ReactNode }) {
  const { theme } = useUnistyles();
  if (value.status === 'loading') return <View style={styles.state}><ActivityIndicator /><Text style={styles.empty}>{m.assistant_loading()}</Text></View>;
  if (value.status === 'error') return <View style={styles.state}>
    <Text style={[styles.empty, { color: theme.tokens.status.error }]}>{m.assistant_suggest_load_failed({ error: value.error })}</Text>
    <Button label={m.assistant_retry()} onPress={value.retry} />
  </View>;
  return <>{children(value.data)}</>;
}

const matches = (q: string, ...texts: (string | null | undefined)[]) => !q || texts.some((t) => t?.toLowerCase().includes(q));
const choose = (fn: () => void) => { fn(); closeSuggestionSheet(); };

function useChosen(card: AssistantTaskSuggestion) {
  useSuggestionState((s) => s.edits[card.id]);
  return currentLaunch(card);
}

function MachinePart({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const choice = useChosen(card);
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  const servers = useServers((s) => s.servers);
  const tags = useSessions((s) => s.tags);
  const byServer = useSessions((s) => s.byServer);
  const records = useSessions((s) => s.byServerRecord);
  const { serverId: current, identities } = useChoiceServer(choice.machine, handlers.ownerServerId);
  const reading = useContext(SuggestionIdentitiesLoading);
  const owner = handlers.ownerServerId;
  const cwd = choice.cwd;
  const rows = useMemo(() => ownUpdatableServers(servers).filter((s) => !isDemoUrl(`${s.baseUrl}/`)).map((server) => {
    const offline = byServer.find((b) => b.server.id === server.id)?.error === 'offline';
    // "Tem a pasta" só quando uma sessão de lá já usou a pasta; sem isso não dá para saber.
    const has = !!cwd && (listedRows(records?.[server.id]) ?? []).some((s) => !!s.cwd && samePath(s.cwd, cwd));
    const ident = server.id === owner ? null : identities.get(server.id);
    const unknown = ident === undefined;
    return { server, label: machineLabel(server, tags?.[server.id] ?? null), offline, has, unknown,
      unavailable: unknown && !reading.has(server.id), recent: recentCwds(listedRows(records?.[server.id]), RECENT_FOLDERS) };
  }).filter((r) => matches(q, r.label)), [servers, byServer, records, tags, identities, reading, owner, cwd, q]);
  return <>
    <Search value={query} onChange={setQuery} placeholder={m.assistant_suggest_search_machine()} />
    {rows.length ? <Section>{m.assistant_suggest_machines()}</Section> : <Text style={styles.empty}>{m.assistant_suggest_no_match({ query })}</Text>}
    {rows.map((r) => <Option key={r.server.id} label={r.label} selected={r.server.id === current}
      disabled={r.offline || r.unknown} icon={<Icon name="Monitor" size={14} color={c.muted} />}
      meta={<View style={styles.metaRow}>
        <View style={[styles.dot, { backgroundColor: r.offline ? c.faint : theme.tokens.status.success }]} />
        <MetaText>{r.offline ? m.assistant_page_offline() : r.unavailable ? m.assistant_suggest_machine_unavailable()
          : r.unknown ? m.assistant_loading() : r.has ? m.assistant_suggest_has_folder() : ''}</MetaText>
      </View>}
      onPress={() => choose(() => editLaunch(card, machineChange(choice, machineForServer(r.server.id, owner, identities), r.recent)))} />)}
  </>;
}

function FolderPart({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const choice = useChosen(card);
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  const { serverId, server } = useChoiceServer(choice.machine, handlers.ownerServerId);
  const tags = useSessions((s) => (serverId ? s.tags?.[serverId] ?? null : null));
  const sessions = useSessions((s) => (serverId ? s.byServerRecord?.[serverId] : undefined));
  const recent = useMemo(() => recentCwds(listedRows(sessions), RECENT_FOLDERS), [sessions]);
  const { suggested, recent: others } = folderChoices(launchFromCard(card).cwd, choice.cwd, recent);
  // As pastas de projeto da máquina, como na Nova sessão: o que não é sugerido nem recente. Sem busca, as primeiras.
  const projects = useLoaded(projectsKey(server), () => loadProjects(server!));
  const known = new Set([...suggested, ...others]);
  const shownProjects = (projects.status === 'ok' ? projects.data.folders : []).filter((p) => !known.has(p) && matches(q, p)).slice(0, q ? PROJECTS_SHOWN : 30);
  const row = (path: string) => matches(q, path) ? <Option key={path} label={folderLabel(path)} desc={path} selected={choice.cwd === path}
    icon={<Icon name="Folder" size={14} color={c.muted} />} onPress={() => choose(() => editLaunch(card, { cwd: path }))} /> : null;
  const typedPath = typedFolder(query);
  const typed = typedPath && ![...suggested, ...others, ...shownProjects].includes(typedPath) ? typedPath : null;
  const shownSuggested = suggested.filter((p) => matches(q, p));
  const shownRecent = others.filter((p) => matches(q, p));
  // A leitura das raízes que falhou ou veio pela metade fica à vista, com o tentar de novo.
  const projectsError = projects.status === 'error' ? projects.error : projects.status === 'ok' ? projects.data.error : null;
  const projectsLoading = !!server && projects.status === 'loading';
  return <>
    <Search value={query} onChange={setQuery} placeholder={m.assistant_suggest_search_folder()} />
    {typed ? <TypedFolderRow typed={typed} server={server} roots={projects.status === 'ok' ? projects.data.roots : projects.status === 'error' ? null : undefined}
      onPick={(path) => choose(() => editLaunch(card, { cwd: path }))} /> : null}
    {projectsLoading ? <View style={styles.state}><ActivityIndicator /><Text style={styles.empty}>{m.assistant_loading()}</Text></View> : null}
    {projectsError ? <View style={styles.state}>
      <Text style={[styles.empty, { color: theme.tokens.status.error }]}>{m.assistant_suggest_load_failed({ error: projectsError })}</Text>
      <Button label={m.assistant_retry()} onPress={projects.retry} />
    </View> : null}
    {shownSuggested.length ? <><Section>{m.assistant_suggest_suggested()}</Section>{shownSuggested.map(row)}</> : null}
    {shownRecent.length ? <><Section>{m.assistant_suggest_recent_on({ machine: server ? machineLabel(server, tags) : choice.machine ?? '' })}</Section>
      {shownRecent.map(row)}</> : null}
    {shownProjects.length ? <><Section>{m.assistant_suggest_projects_on({ machine: server ? machineLabel(server, tags) : choice.machine ?? '' })}</Section>
      {shownProjects.map(row)}</> : null}
    {!shownSuggested.length && !shownRecent.length && !shownProjects.length && !typed && !projectsLoading ? <Text style={styles.empty}>
      {q ? m.assistant_suggest_no_match({ query }) : m.assistant_suggest_no_recent()}</Text> : null}
  </>;
}

/** Teto das pastas de projeto que a busca mostra: a máquina pode ter centenas. */
const PROJECTS_SHOWN = 50;
/** A espera depois da última tecla antes de conferir o caminho digitado na máquina. */
const TYPED_WAIT_MS = 300;

/** A linha do caminho digitado: escolhível quando a máquina o tem; senão diz por que não. Confere 300 ms depois da última
 * tecla, sem guardar cada prefixo. Sem a máquina ou sem as raízes dela (`roots` nulo: a leitura falhou) não há como conferir:
 * vale como foi digitado. `roots` indefinido: ainda lendo. */
function TypedFolderRow({ typed, server, roots, onPick }: { typed: string; server: Server | undefined; roots: string[] | null | undefined;
  onPick: (path: string) => void }) {
  const c = useSettingsColors();
  const [found, setFound] = useState<{ typed: string; result: TypedFolder } | null>(null);
  const unchecked = !server || roots === null;
  useEffect(() => {
    if (unchecked || !roots) return;
    const abort = new AbortController();
    const timer = setTimeout(() => {
      void checkTypedFolder(server, typed, roots, abort.signal)
        .catch((e: unknown) => ({ state: 'failed', error: errorText(e) }) as TypedFolder)
        .then((result) => { if (!abort.signal.aborted) setFound({ typed, result }); });
    }, TYPED_WAIT_MS);
    return () => { clearTimeout(timer); abort.abort(); };
  }, [server, typed, roots, unchecked]);
  const icon = <Icon name="FolderPlus" size={14} color={c.muted} />;
  if (unchecked) return <Option label={m.assistant_suggest_use_path({ path: typed })} icon={icon} onPress={() => onPick(typed)} />;
  const result = found?.typed === typed ? found.result : null;
  if (!result) return <Option label={m.assistant_suggest_checking_path({ path: typed })} icon={icon} disabled onPress={() => {}} />;
  if (result.state === 'use') return <Option label={m.assistant_suggest_use_path({ path: result.path })} icon={icon} onPress={() => onPick(result.path)} />;
  const label = result.state === 'failed' ? m.assistant_suggest_load_failed({ error: result.error })
    : result.state === 'outside' ? m.assistant_suggest_path_outside({ path: typed }) : m.assistant_suggest_path_missing({ path: typed });
  return <Option label={label} icon={icon} disabled onPress={() => {}} />;
}

function AgentPart({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const c = useSettingsColors();
  const choice = useChosen(card);
  const { server } = useChoiceServer(choice.machine, handlers.ownerServerId);
  const [tab, setTab] = useState<Provider>((choice.provider as Provider | null) ?? 'claude');
  const probe = useLoaded(providersKey(server), () => loadProviders(server!));
  const sameAgent = tab === (choice.provider ?? 'claude');
  // Trocar de agente volta a conta à automática: a lista do outro agente é a da conta padrão.
  const account = sameAgent ? choice.account : null;
  const models = useLoaded(modelsKey(server, tab, account), () => loadModels(server!, tab, account));
  // Trocar de agente leva a escolha para o novo e volta conta, modelo e esforço ao padrão dele.
  const switchTo = sameAgent ? {} : { provider: tab, model: null, effort: null, account: null };
  const model = sameAgent ? choice.model : null;
  const list = models.status === 'ok' ? models.data : [];
  const efforts = launchEffortLevels(tab, list, model ?? '');
  // No mesmo agente o esforço escolhido segue com o modelo novo só se ele o aceita; trocar de agente já o zera.
  const keepEffort = (next: string) => (sameAgent ? { effort: effortFor(choice.effort, launchEffortLevels(tab, list, next)) } : {});
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  // A busca é dos modelos de um agente: trocar de aba começa do zero.
  const pickTab = (next: Provider) => { setTab(next); setQuery(''); };
  const showDefault = matches(q, m.assistant_suggest_model_default());
  return <>
    <Search value={query} onChange={setQuery} placeholder={m.assistant_suggest_search_model()} />
    <ProviderTrack value={tab} onChange={pickTab} probe={probe.status === 'ok' ? probe.data : null} />
    <Section>{m.assistant_suggest_model()}</Section>
    {showDefault ? <Option label={m.assistant_suggest_model_default()} desc={m.assistant_suggest_model_default_hint({ agent: providerName(tab) })}
      selected={sameAgent && (!choice.model || choice.model.toLowerCase() === 'default')}
      onPress={() => choose(() => editLaunch(card, { ...switchTo, provider: tab, model: null, ...keepEffort('') }))} /> : null}
    <Loading value={models}>{(data) => {
      // O "Default" do catálogo é o mesmo "padrão" acima: uma linha só.
      const shown = data.filter((x) => x.id.toLowerCase() !== 'default' && !(x.name ?? '').toLowerCase().startsWith('default (') && matches(q, x.name, x.id));
      if (!shown.length && !showDefault) return <Text style={styles.empty}>{m.assistant_suggest_no_match({ query })}</Text>;
      return shown.map((x) => <Option key={`${x.provider ?? ''}/${x.id}`} label={x.name ?? x.id}
        desc={x.name && x.name !== x.id ? x.id : undefined} selected={sameAgent && (choice.model === x.id || choice.model === x.alias)}
        onPress={() => choose(() => editLaunch(card, { ...switchTo, provider: tab, model: x.id, ...keepEffort(x.id) }))} />);
    }}</Loading>
    {efforts.length ? <>
      <Section>{m.assistant_suggest_effort()}</Section>
      <Option label={m.assistant_suggest_model_default()} selected={sameAgent && !choice.effort} icon={<Icon name="Zap" size={14} color={c.muted} />}
        onPress={() => choose(() => editLaunch(card, { ...switchTo, provider: tab, effort: null }))} />
      {efforts.map((e) => <Option key={e} label={effortLabel(e)} selected={sameAgent && choice.effort === e} icon={<Icon name="Zap" size={14} color={c.muted} />}
        onPress={() => choose(() => editLaunch(card, { ...switchTo, provider: tab, effort: e }))} />)}
    </> : null}
  </>;
}

function AccountPart({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const choice = useChosen(card);
  const { server } = useChoiceServer(choice.machine, handlers.ownerServerId);
  const agent = choice.provider ?? 'claude';
  const key = accountsKey(server, choice.provider);
  const accounts = useLoaded(key, () => loadAccounts(server!, choice.provider));
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  const showAuto = matches(q, m.assistant_suggest_auto_title());
  return <>
    <Search value={query} onChange={setQuery} placeholder={m.assistant_suggest_search_account()} />
    <Section>{m.assistant_suggest_accounts_of({ agent: providerName(agent as Provider) })}</Section>
    {showAuto ? <Option label={m.assistant_suggest_auto_title()}
      desc={m.assistant_suggest_auto_hint()} selected={!choice.account}
      icon={<AssistantMark size={15} color={c.text} running={!choice.account} breathe={false} halo={false} />} onPress={() => choose(() => editLaunch(card, { account: null }))} /> : null}
    {key ? <Loading value={accounts}>{(data) => {
      const shown = data.filter((a) => matches(q, a.label));
      if (!shown.length && !showAuto) return <Text style={styles.empty}>{m.assistant_suggest_no_match({ query })}</Text>;
      return shown.map((a) => <Option key={a.id} label={a.label} selected={choice.account === a.id}
      icon={<Icon name="User" size={14} color={c.muted} />}
      meta={a.usedPct === null ? undefined : <View style={styles.metaRow}>
        <View style={[styles.bar, { backgroundColor: withAlpha(theme.tokens.text.primary, 0.08) }]}>
          <View style={[styles.barFill, { width: `${Math.max(0, 100 - a.usedPct)}%`, backgroundColor: theme.tokens.status.success }]} />
        </View>
        <MetaText>{m.assistant_suggest_used({ pct: String(a.usedPct) })}</MetaText>
      </View>}
      onPress={() => choose(() => editLaunch(card, { account: a.id }))} />);
    }}</Loading>
      : <Text style={styles.empty}>{m.assistant_suggest_no_accounts({ agent: providerName(agent as Provider) })}</Text>}
  </>;
}

function TargetPart({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const c = useSettingsColors();
  const target = useSuggestionState((s) => s.targets[card.id]) ?? card.send_to ?? '';
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  const rows = useSessions((s) => listedRows(s.rows));
  const servers = useServers((s) => s.servers);
  const tags = useSessions((s) => s.tags);
  const identities = useContext(SuggestionIdentities);
  const owner = handlers.ownerServerId;
  // A sessão da dona vai pelo nome; a de outra máquina, por "identificador::nome", como o servidor entende.
  const live = useMemo(() => rows.filter((r) => r.state !== 'dead' && !r.outside).flatMap((r) => {
    const own = r.serverId === owner;
    const ident = own ? null : identities.get(r.serverId);
    if (!own && !ident) return [];
    const server = servers.find((s) => s.id === r.serverId);
    return [{ value: own ? r.name : `${ident}::${r.name}`, name: r.name, state: r.state, at: r.last_activity ?? 0,
      machine: server ? machineLabel(server, tags?.[server.id] ?? null) : '' }];
  }).sort((a, b) => b.at - a.at), [rows, servers, tags, owner, identities]);
  const suggested = card.send_to ?? '';
  const shown = live.filter((s) => matches(q, s.name, s.machine));
  const top = shown.filter((s) => s.value === suggested);
  const rest = shown.filter((s) => s.value !== suggested);
  const row = (s: (typeof live)[number]) => <Option key={s.value} label={s.name} desc={s.machine} selected={s.value === target}
    icon={<Icon name="SquareTerminal" size={14} color={c.muted} />} meta={<StateDot state={s.state} />}
    onPress={() => choose(() => setSendTarget(card.id, s.value))} />;
  return <>
    <Search value={query} onChange={setQuery} placeholder={m.assistant_suggest_search_session()} />
    {top.length ? <><Section>{m.assistant_suggest_suggested()}</Section>{top.map(row)}</> : null}
    {rest.length ? <><Section>{m.assistant_suggest_live_sessions()}</Section>{rest.map(row)}</> : null}
    {!shown.length ? <Text style={styles.empty}>{q ? m.assistant_suggest_no_match({ query }) : m.assistant_suggest_no_sessions()}</Text> : null}
    {/* A sessão sugerida pode ter morrido: o cartão abre uma nova com a máquina, a pasta e o agente dele. */}
    <Option label={m.assistant_suggest_new_session()} desc={m.assistant_suggest_new_session_hint()} role="button"
      icon={<Icon name="Plus" size={14} color={c.muted} />} onPress={() => choose(() => chooseNewSession(card.id))} />
  </>;
}

function DismissMenu({ card, onPick }: { card: AssistantTaskSuggestion; onPick: (reason: AssistantDismissReason) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const items: { reason: AssistantDismissReason; icon: IconName; label: string; desc: string; danger?: boolean }[] = [
    { reason: 'done', icon: 'Check', label: m.assistant_suggest_dismiss_done(), desc: m.assistant_suggest_dismiss_done_hint() },
    { reason: 'later', icon: 'Clock', label: m.assistant_suggest_dismiss_later(), desc: m.assistant_suggest_dismiss_later_hint() },
    { reason: 'never', icon: 'X', label: m.assistant_suggest_dismiss_never(), desc: m.assistant_suggest_dismiss_never_hint(), danger: true },
  ];
  return <View style={[styles.inner, { paddingBottom: insets.bottom + theme.base.space[3] }]}>
    <Text style={styles.title} accessibilityRole="header" numberOfLines={2}>{card.title}</Text>
    {items.map((it) => <Option key={it.reason} label={it.label} desc={it.desc} danger={it.danger}
      icon={<Icon name={it.icon} size={14} color={it.danger ? theme.tokens.status.error : c.muted} />} role="button" onPress={() => onPick(it.reason)} />)}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  inner: { padding: theme.base.space[3], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, marginBottom: theme.base.space[1] },
  why: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2], paddingBottom: theme.base.space[2], marginBottom: theme.base.space[1],
    borderBottomWidth: 1 },
  whyText: { flex: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  hint: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingBottom: theme.base.space[1] },
  hintText: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  search: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], marginBottom: theme.base.space[1] },
  searchInput: { flex: 1, padding: 0, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  section: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, letterSpacing: 0.8, textTransform: 'uppercase',
    color: theme.tokens.text.muted, paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[1] },
  option: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm },
  off: { opacity: 0.42 },
  optionIcon: { width: 26, height: 26, borderRadius: theme.base.radius.xs, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  optionText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  optionLabel: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  optionDesc: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  optionMeta: { flexShrink: 0, maxWidth: '45%' },
  metaRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  metaText: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  bar: { width: 54, height: 4, borderRadius: theme.base.radius.xs, overflow: 'hidden' },
  barFill: { height: 4, borderRadius: theme.base.radius.xs },
  check: { width: 20, alignItems: 'center' },
  state: { alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[4] },
  empty: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, textAlign: 'center', paddingVertical: theme.base.space[3] },
}));
