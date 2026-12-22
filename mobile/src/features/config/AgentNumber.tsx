import { useEffect, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { ActivityIndicator, AppState, Pressable, ScrollView, Switch, Text, TextInput, View } from 'react-native';
import { SvgXml } from 'react-native-svg';
import { MenuView } from '@react-native-menu/menu';
import { useIsFocused } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  ZAP_CALL_WATCH_MS, ZAP_POLL_MS, addWatched, addZapAllowed, changeZapOwner, createZapAccount, disconnectZap, discoverAssistant, formatPhone, getCodexAccountsForServer, hangUpZapCall, installZap,
  isGroupJid, jidDigits, maskPhone, pairZapCode, pairZapQr, pauseZap, providerName, removeZapAllowed, resumeZap, uninstallZap, updateZap,
  watchedOf, zapAllowedPeople, zapCodeMinutesLeft, zapFailedJob, zapJobRunning, zapOwnerRefusal, zapPhoneDigits, zapPhoneError, zapStepIndex, zapSteps, zapView,
  type CodexAccount, type Server, type WatchedContact, type WhatsappNumber, type WhatsappOverview, type ZapState, type ZapStep, type ZapView,
} from '@hangar/core';
import { InstallItems } from '../accounts/InstallItems';
import { Segmented } from './Segmented';
import { useInputStyle } from './ServerConfigParts';
import { ContactSheet, SmallButton, WatchedCard, contactName, type ContactOption } from './WatchedContacts';
import { LiveCallStrip } from './LiveCallStrip';
import { Button, Card, Check, Problem } from './WhatsAppParts';
import { useSettingsColors, withAlpha } from './colors';
import { chainZapReads, useZapStore, zapErrorText, type ZapAct } from './zapStore';
import { useServers } from '../../stores/servers';
import { superficie } from '../../theme/superficie';
import { Icon, type IconName } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

// Configurações › WhatsApp: o seletor "Número" e o perfil do número de agente (o zap), que o Assistente atende.

export type Tone = 'success' | 'warning' | 'error' | 'accent' | 'muted';

const STEP_LABEL: Record<ZapStep, () => string> = {
  download: m.whatsapp_agent_step_download,
  account: m.whatsapp_agent_step_account,
  service: m.whatsapp_agent_step_service,
  start: m.whatsapp_agent_step_start,
};

/** Como o número de agente aparece numa palavra: no seletor e no atalho da página do Assistente. */
export function agentStateWord(view: ZapView): string {
  switch (view) {
    case 'unsupported': return m.whatsapp_agent_pill_unavailable();
    case 'elsewhere': return m.whatsapp_agent_pill_elsewhere();
    case 'working': return m.whatsapp_agent_pill_installing();
    case 'not_installed': return m.whatsapp_agent_state_not_installed();
    case 'no_account': return m.whatsapp_agent_pill_no_account();
    case 'paused': return m.whatsapp_agent_state_paused();
    case 'unreachable': return m.whatsapp_agent_pill_off();
    case 'pairing': return m.whatsapp_agent_pill_pairing();
    case 'connected': return m.whatsapp_agent_state_connected();
  }
}

const TONE: Record<ZapView, Tone> = {
  unsupported: 'error', elsewhere: 'muted', working: 'accent', not_installed: 'muted', no_account: 'warning', paused: 'warning',
  unreachable: 'error', pairing: 'warning', connected: 'success',
};

/** O pílula do número de agente no seletor: o número quando há sessão, senão o estado; sem instalação, o "+". */
export function agentPill(zap: ZapState): { add: boolean; tone: Tone; sub: string } {
  const view = zapView(zap);
  const masked = zap.number ? maskPhone(zap.number) : '';
  const sub = (view === 'connected' || view === 'paused') && masked ? masked : agentStateWord(view);
  return { add: view === 'not_installed', tone: TONE[view], sub };
}

export function useToneColor() {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return (tone: Tone) => (tone === 'success' ? theme.tokens.status.success : tone === 'warning' ? theme.tokens.status.warning
    : tone === 'error' ? theme.tokens.status.error : tone === 'accent' ? c.accent : c.faint);
}

/** "Número": o pessoal e o de agente, cada um com o seu perfil. */
export function NumberPicker({ value, onChange, personal, agent }: {
  value: WhatsappNumber; onChange: (n: WhatsappNumber) => void;
  personal: { tone: Tone; sub: string }; agent: { add: boolean; tone: Tone; sub: string };
}) {
  const c = useSettingsColors();
  const toneColor = useToneColor();
  const pill = (n: WhatsappNumber, children: ReactNode, label: string) => {
    const on = value === n;
    return <Pressable key={n} onPress={() => { if (!on) { haptic.selection(); onChange(n); } }} accessibilityRole="radio"
      accessibilityLabel={label} accessibilityState={{ selected: on }}
      style={({ pressed }) => [styles.pill, { borderColor: on ? c.accent : c.border, backgroundColor: on ? c.accentDim : pressed ? c.hover : 'transparent' }]}>
      {children}
    </Pressable>;
  };
  const personalName = m.whatsapp_number_personal();
  const agentName = m.whatsapp_number_agent();
  return <Card>
    <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_number_label()}</Text>
    <View style={styles.pills} accessibilityRole="radiogroup" accessibilityLabel={m.whatsapp_number_label()}>
      {pill('personal', <>
        <View style={[styles.dot, { backgroundColor: toneColor(personal.tone) }]} />
        <Text style={[styles.strong, { color: c.text }]}>{personalName}</Text>
        {personal.sub ? <Text style={[styles.small, { color: c.muted }]}>{personal.sub}</Text> : null}
      </>, personal.sub ? `${personalName} ${personal.sub}` : personalName)}
      {agent.add ? pill('agent', <Text style={[styles.strong, { color: c.accentText }]}>{m.whatsapp_number_agent_add()}</Text>, m.whatsapp_number_agent_add())
        : pill('agent', <>
          <View style={[styles.dot, { backgroundColor: toneColor(agent.tone) }]} />
          <Text style={[styles.strong, { color: c.text }]}>{agentName}</Text>
          {agent.sub ? <Text style={[styles.small, { color: c.muted }]}>{agent.sub}</Text> : null}
        </>, agent.sub ? `${agentName} ${agent.sub}` : agentName)}
    </View>
  </Card>;
}

type Confirm = 'disconnect' | 'remove';
/** "+ contato", "+ grupo" e o "Trocar" do dono buscam no zap; o vigiado escolhe entre quem já pode falar. */
type Picking = 'allowed' | 'group' | 'owner' | 'watched';

/** O perfil do número de agente, em todos os estados do `GET /api/zap`. */
export function AgentNumber({ server }: { server: Server }) {
  const c = useSettingsColors();
  const st = useZapStore();
  const focused = useIsFocused();
  const [appActive, setAppActive] = useState(AppState.currentState === 'active');
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [picking, setPicking] = useState<Picking | null>(null);
  const [nextOwner, setNextOwner] = useState<{ jid: string; name: string } | null>(null);
  const [ownerError, setOwnerError] = useState('');
  // O QR dá acesso ao número: pede um por visita, e de novo só quando a pessoa pede.
  const qrAsked = useRef(false);
  const zap = st.zap;
  const view = zap ? zapView(zap) : null;

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => {
      setAppActive(state === 'active');
      if (state === 'active') void useZapStore.getState().loadZap(server);
    });
    return () => sub.remove();
  }, [server]);

  // Tarefa, pareamento e ligação mudam sem aviso do servidor: relê enquanto a tela está à vista.
  useEffect(() => {
    if (!zap || !focused || !appActive || st.busy) return;
    if (!(zapJobRunning(zap) || view === 'pairing' || view === 'connected')) return;
    const wait = view === 'connected' && !zap.call ? ZAP_CALL_WATCH_MS : ZAP_POLL_MS;
    // Em cadeia, não disparo único: a leitura que falha não troca o zap, o efeito não reroda e a cadeia segue.
    return chainZapReads(() => useZapStore.getState().pollZap(server), wait);
  }, [zap, view, focused, appActive, st.busy, server]);

  useEffect(() => {
    if (view !== 'pairing' || st.pairMode !== 'qr' || st.busy || qrAsked.current) return;
    const p = zap?.pairing;
    if (p?.confirmed || p?.qr_expired || (p?.qr_svg && !p.error)) return;
    qrAsked.current = true;
    void st.act(server, 'pair', pairZapQr);
  }, [view, zap, st, server]);

  const { owner, lookupError, retryLookup } = useOwnerMachine(view === 'elsewhere');

  if (!zap) {
    if (st.zapError) return <Problem tone="error" icon="CircleAlert" text={st.zapError} action={m.native_server_retry()}
      onPress={() => { void st.loadZap(server); }} />;
    return <Loading />;
  }

  const act = <T,>(kind: ZapAct, run: (s: Server) => Promise<T>) => { void st.act(server, kind, run); };
  const install = () => { if (st.accepted || zap.accepted_at) act('install', installZap); };
  const createAccount = () => {
    const invalid = zapPhoneError(st.ownerDraft);
    setOwnerError(invalid);
    if (invalid) { haptic.error(); return; }
    act('account', (s) => createZapAccount(s, `+${zapPhoneDigits(st.ownerDraft)}`));
  };
  const update = () => act('update', updateZap);
  const failed = view === 'working' ? null : zapFailedJob(zap);
  const watched = st.overview ? watchedOf(st.overview.watched_contacts, 'agent') : [];

  let body: ReactNode;
  switch (view) {
    case 'unsupported':
      body = <>
        <Problem tone="error" icon="CircleAlert" text={zap.unsupported_reason === 'glibc_too_old'
          ? m.whatsapp_agent_unsupported_glibc() : m.whatsapp_agent_unsupported_platform()} />
        <Card><Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_unsupported_note()}</Text></Card>
      </>;
      break;
    case 'elsewhere':
      body = <>
        <Notice icon="Info" text={owner ? m.whatsapp_agent_elsewhere({ machine: owner.label }) : m.whatsapp_agent_elsewhere_unknown()} />
        {lookupError ? <Problem tone="warning" icon="TriangleAlert" text={lookupError} action={m.native_server_retry()} onPress={retryLookup} /> : null}
        {owner ? <Button kind="ghost" label={m.whatsapp_agent_elsewhere_open({ machine: owner.label })} onPress={() => {
          useZapStore.getState().select(owner, 'agent');
          useServers.getState().setActive(owner.id);
        }} /> : null}
        {zap.installed ? <Card>
          <Text style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_leftover_title({ machine: server.label })}</Text>
          <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_leftover_body()}</Text>
          <Button kind="danger" label={m.whatsapp_agent_leftover_remove()} onPress={() => setConfirm('remove')} disabled={!!st.busy}
            loading={st.busy === 'uninstall'} />
        </Card> : null}
      </>;
      break;
    case 'working':
      body = <Working state={zap} />;
      break;
    case 'not_installed':
      body = <>
        <Card>
          <Text style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_intro_title()}</Text>
          <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_intro_body()}</Text>
        </Card>
        <Risks />
        <Check checked={st.accepted} label={m.whatsapp_agent_accept()} disabled={!!st.busy}
          onToggle={() => { haptic.selection(); st.patch({ accepted: !st.accepted }); }} />
        <Button label={m.whatsapp_agent_install()} onPress={install} disabled={!st.accepted || !!st.busy} loading={st.busy === 'install'} />
      </>;
      break;
    case 'no_account':
      body = <OwnerForm value={st.ownerDraft} error={ownerError} busy={!!st.busy} loading={st.busy === 'account'}
        onChange={(t) => { st.patch({ ownerDraft: t }); setOwnerError(''); }} onSubmit={createAccount} />;
      break;
    case 'unreachable':
      body = <>
        <Problem tone="warning" icon="TriangleAlert" title={m.whatsapp_agent_unreachable_title()} text={m.whatsapp_agent_unreachable_body()}
          action={m.whatsapp_agent_resume()} primary busy={!!st.busy} loading={st.busy === 'resume'} onPress={() => act('resume', resumeZap)} />
        <View style={styles.actions}>
          <SmallButton label={m.whatsapp_agent_remove()} onPress={() => setConfirm('remove')} disabled={!!st.busy} />
        </View>
      </>;
      break;
    case 'pairing':
      body = <Pairing state={zap} server={server} onAskQr={() => { qrAsked.current = true; act('pair', pairZapQr); }} />;
      break;
    case 'connected':
    case 'paused': {
      const paused = view === 'paused';
      body = <>
        <StatusCard state={zap} machine={server.label} paused={paused} onUpdate={update} overview={st.overview} busy={st.busy} />
        <View style={paused ? styles.dim : styles.stack} pointerEvents={paused ? 'none' : 'auto'}>
          <WhoCard server={server} watched={watched} paused={paused} onAdd={() => setPicking('allowed')} onAddGroup={() => setPicking('group')}
            onOwner={() => setPicking('owner')} />
          <NotifyCard server={server} />
          {st.overview ? <WatchedCard number="agent" contacts={watched} disabled={paused}
            onSave={(mine) => { void st.saveWatched(server, 'agent', mine); }} onAdd={() => setPicking('watched')} />
            : st.overviewError ? <Problem tone="error" icon="CircleAlert" text={st.overviewError} /> : null}
          <CallCard server={server} />
        </View>
        <View style={styles.actions}>
          {paused ? <SmallButton tone="primary" label={m.whatsapp_agent_resume()} onPress={() => act('resume', resumeZap)} disabled={!!st.busy} />
            : <SmallButton label={m.whatsapp_agent_pause()} onPress={() => act('pause', pauseZap)} disabled={!!st.busy} />}
          <SmallButton label={m.whatsapp_agent_disconnect()} onPress={() => setConfirm('disconnect')} disabled={!!st.busy} />
          <SmallButton label={m.whatsapp_agent_remove()} onPress={() => setConfirm('remove')} disabled={!!st.busy} />
          {st.busy === 'pause' || st.busy === 'resume' || st.busy === 'disconnect' || st.busy === 'uninstall'
            ? <ActivityIndicator size="small" color={c.accent} /> : null}
        </View>
      </>;
      break;
    }
    default:
      body = null;
  }

  const allowedTaken = new Set([...(st.allowed?.allowed ?? []), ...(st.allowed?.groups ?? []), st.allowed?.owner ?? '']);
  const watchedOptions = (): ContactOption[] => {
    const taken = new Set(watched.map((w) => w.jid));
    const people = st.allowed ? zapAllowedPeople(st.allowed) : [];
    const known = [...Object.entries(st.names).map(([jid, name]) => ({ jid, name })), ...watched];
    return [...people, ...(st.allowed?.groups ?? [])].map((jid) => ({ jid, name: contactName(jid, known), group: isGroupJid(jid),
      sub: isGroupJid(jid) ? m.whatsapp_watched_kind_group() : formatPhone(jidDigits(jid)), taken: taken.has(jid) }));
  };
  const closePicking = () => { setPicking(null); setNextOwner(null); };
  const refuseOwner = (jid: string): string => {
    const why = st.allowed ? zapOwnerRefusal(st.allowed, zap.number, jid) : null;
    return why === 'already' ? m.whatsapp_agent_owner_already() : why === 'agent' ? m.whatsapp_agent_owner_is_agent() : '';
  };
  const saveOwner = () => {
    if (st.allowed && nextOwner) { st.rememberNames([nextOwner]); void st.saveAllowed(server, changeZapOwner(st.allowed, nextOwner.jid)); }
    haptic.success();
    closePicking();
  };
  const pick = (contact: { jid: string; name: string }) => {
    if (picking === 'owner') { haptic.selection(); setNextOwner(contact); return; }
    if ((picking === 'allowed' || picking === 'group') && st.allowed) {
      st.rememberNames([contact]);
      const next = addZapAllowed(st.allowed, contact.jid);
      if (next) void st.saveAllowed(server, next);
    } else if (picking === 'watched' && st.overview) {
      const mine = addWatched(st.overview.watched_contacts, 'agent', contact);
      if (mine) void st.saveWatched(server, 'agent', mine);
    }
    haptic.success();
    closePicking();
  };

  return <View style={styles.stack}>
    {st.unconfirmed && view === 'pairing' ? <Notice icon="TriangleAlert" tone="warning" text={m.whatsapp_agent_unconfirmed()} /> : null}
    {st.actionError ? <Problem tone="error" icon="CircleAlert" text={st.actionError} /> : null}
    {st.saveError ? <Problem tone="error" icon="CircleAlert" text={st.saveError} /> : null}
    {st.zapError ? <Problem tone="warning" icon="TriangleAlert" text={st.zapError} action={m.native_server_retry()}
      onPress={() => { void st.loadZap(server); }} /> : null}
    {failed ? <Problem tone="error" icon="CircleAlert" text={(failed.kind === 'update' ? m.whatsapp_agent_update_failed
      : failed.kind === 'account' ? m.whatsapp_agent_account_failed : m.whatsapp_agent_install_failed)({ reason: failed.detail || failed.code })}
      action={m.native_server_retry()} busy={!!st.busy || (failed.kind === 'install' && !st.accepted && !zap.accepted_at)}
      onPress={failed.kind === 'update' ? update : failed.kind === 'account' ? createAccount : install} /> : null}
    {body}
    {picking === 'owner' ? <ContactSheet open onClose={closePicking} allowGroups={false} title={m.whatsapp_agent_owner_pick_title()}
      notice={m.whatsapp_agent_owner_pick_body()} source={{ kind: 'agent', server, taken: new Set([st.allowed?.owner ?? '']) }} refuse={refuseOwner} onPick={pick}
      labels={{ search: m.whatsapp_agent_owner_search(), pick: m.whatsapp_agent_owner_choose(), taken: m.whatsapp_agent_owner_current() }}
      step={nextOwner && st.allowed ? <NextOwner next={nextOwner} old={st.allowed.owner} onBack={() => setNextOwner(null)} onConfirm={saveOwner} /> : null} />
      : picking ? <ContactSheet open onClose={closePicking} allowGroups allowPeople={picking !== 'group'}
        title={picking === 'watched' ? m.whatsapp_watched_title() : m.whatsapp_agent_who_title()}
        source={picking === 'watched' ? { kind: 'list', options: watchedOptions() } : { kind: 'agent', server, taken: allowedTaken }}
        onPick={pick} /> : null}
    {confirm ? <ConfirmSheet kind={confirm} onClose={() => setConfirm(null)} onConfirm={() => {
      setConfirm(null);
      if (confirm === 'disconnect') { qrAsked.current = false; act('disconnect', disconnectZap); } else act('uninstall', uninstallZap);
    }} /> : null}
  </View>;
}

/** A máquina dona do Assistente, para o "Abrir o …" de quem está em outra. A procura que falhou não é "sem dono": vem
 *  com o erro e o Tentar de novo. */
function useOwnerMachine(on: boolean): { owner: Server | null; lookupError: string | null; retryLookup: () => void } {
  const [found, setFound] = useState<{ owner: Server | null; error: string | null }>({ owner: null, error: null });
  const [tries, setTries] = useState(0);
  useEffect(() => {
    if (!on) return;
    let live = true;
    discoverAssistant(useServers.getState().servers)
      .then((result) => { if (live) setFound({ owner: result.owner?.server ?? null, error: null }); })
      .catch((e: unknown) => { if (live) setFound({ owner: null, error: zapErrorText(e) }); });
    return () => { live = false; };
  }, [on, tries]);
  const retryLookup = () => { setFound({ owner: null, error: null }); setTries((n) => n + 1); };
  return on ? { owner: found.owner, lookupError: found.error, retryLookup } : { owner: null, lookupError: null, retryLookup };
}

function Loading() {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const box = { borderColor: c.border, backgroundColor: superficie(theme, 0.6) };
  return <View style={styles.stack} accessibilityRole="progressbar" accessibilityLabel={m.native_server_loading()}>
    <Text style={[styles.body, { color: c.muted }]}>{m.native_server_loading()}</Text>
    <View style={[styles.ghost, box, { opacity: 0.5 }]} />
    <View style={[styles.ghostTall, box, { opacity: 0.35 }]} />
  </View>;
}

/** Faixa de informação: azul de destaque ou âmbar. */
function Notice({ icon, text, tone = 'accent' }: { icon: IconName; text: string; tone?: 'accent' | 'warning' }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const color = tone === 'warning' ? theme.tokens.status.warning : c.accent;
  return <View accessibilityRole={tone === 'warning' ? 'alert' : undefined}
    style={[styles.notice, { borderColor: withAlpha(color, 0.3), backgroundColor: withAlpha(color, 0.08) }]}>
    <Icon name={icon} size={16} color={color} />
    <Text style={[styles.body, styles.flex, { color: c.text }]}>{text}</Text>
  </View>;
}

function Risks() {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const risks: Array<[string, string, boolean]> = [
    [m.whatsapp_agent_risk_unofficial_title(), m.whatsapp_agent_risk_unofficial(), true],
    [m.whatsapp_agent_risk_reply_title(), m.whatsapp_agent_risk_reply(), false],
    [m.whatsapp_agent_risk_local_title(), m.whatsapp_agent_risk_local(), false],
    [m.whatsapp_agent_risk_where_title(), m.whatsapp_agent_risk_where(), false],
  ];
  return <Card>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_risk_title()}</Text>
    {risks.map(([lead, text, warn]) => <Text key={lead} style={[styles.body, { color: c.muted }]}>
      <Text style={[styles.strong, { color: warn ? theme.tokens.status.warning : c.text }]}>{lead}</Text> {text}
    </Text>)}
  </Card>;
}

function Working({ state }: { state: ZapState }) {
  const c = useSettingsColors();
  const job = state.job;
  const kind = job?.kind ?? 'install';
  const steps = zapSteps(kind);
  return <Card>
    <Text style={[styles.title, { color: c.text }]}>{kind === 'account' ? m.whatsapp_agent_account_working()
      : kind === 'update' ? m.whatsapp_agent_updating() : m.whatsapp_agent_installing()}</Text>
    <View accessibilityLiveRegion="polite">
      <InstallItems at={job ? zapStepIndex(job) : 0} failed={false} labels={steps.map((s) => STEP_LABEL[s]())} />
    </View>
    <Text style={[styles.small, { color: c.muted }]}>{m.whatsapp_agent_installing_note()}</Text>
  </Card>;
}

function OwnerForm({ value, error, busy, loading, onChange, onSubmit }: {
  value: string; error: string; busy: boolean; loading: boolean; onChange: (t: string) => void; onSubmit: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const input = useInputStyle();
  return <Card>
    <Text style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_account_title()}</Text>
    <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_account_body()}</Text>
    <TextInput {...input} value={value} onChangeText={onChange} placeholder={m.native_whatsapp_pair_phone_placeholder()}
      accessibilityLabel={m.whatsapp_agent_account_title()} keyboardType="phone-pad" textContentType="telephoneNumber" autoComplete="tel"
      autoCorrect={false} returnKeyType="done" editable={!busy} onSubmitEditing={onSubmit} />
    {error ? <Text accessibilityRole="alert" style={[styles.small, { color: theme.tokens.status.error }]}>{error}</Text> : null}
    <Button label={m.whatsapp_agent_account_create()} onPress={onSubmit} disabled={busy || !zapPhoneDigits(value)} loading={loading} />
  </Card>;
}

/** Código do zap em dois blocos de quatro, como o WhatsApp mostra. */
const splitCode = (code: string) => (code.length === 8 && !code.includes('-') ? `${code.slice(0, 4)}–${code.slice(4)}` : code);

function Pairing({ state, server, onAskQr }: { state: ZapState; server: Server; onAskQr: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const input = useInputStyle();
  const st = useZapStore();
  const [phoneError, setPhoneError] = useState('');
  // "Trocar o número": o código do servidor continua no estado até o próximo pedido.
  const [changing, setChanging] = useState(false);
  const pairing = state.pairing;
  const code = pairing?.code ?? st.pairCode;
  const again = st.unconfirmed;
  const requestCode = () => {
    const invalid = zapPhoneError(st.pairPhone);
    setPhoneError(invalid);
    if (invalid) { haptic.error(); return; }
    setChanging(false);
    void st.act(server, 'pair', (s) => pairZapCode(s, zapPhoneDigits(st.pairPhone)));
  };
  const keep = again ? <Text style={[styles.small, { color: c.muted }]}>{m.whatsapp_agent_pair_keep()}</Text> : null;

  if (pairing?.confirmed) return <Card>
    <View style={styles.row}>
      <ActivityIndicator size="small" color={c.accent} />
      <Text accessibilityLiveRegion="polite" style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_pair_confirmed()}</Text>
    </View>
  </Card>;

  const error = pairing?.error ? <Problem tone="error" icon="CircleAlert" text={m.whatsapp_agent_pair_error({ error: pairing.error })}
    action={m.native_server_retry()} busy={!!st.busy} onPress={st.pairMode === 'code' ? requestCode : onAskQr} /> : null;

  if (st.pairMode === 'code') {
    if (code && !changing) {
      const left = zapCodeMinutesLeft(code, Date.now());
      return <>{error}<Card>
        <Text style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_code_title()}</Text>
        <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_code_steps()}</Text>
        <Text selectable accessibilityLiveRegion="polite" style={[styles.code, { color: c.text, fontFamily: theme.base.fontMono }]}>{splitCode(code.code)}</Text>
        <Text style={[styles.small, { color: c.muted }]}>
          {m.whatsapp_agent_code_for({ phone: formatPhone(zapPhoneDigits(code.phone)), n: String(left) })}
        </Text>
        <View style={styles.links}>
          <SmallButton label={m.whatsapp_agent_code_change()} onPress={() => { setChanging(true); st.patch({ pairCode: null }); }} disabled={!!st.busy} />
          <SmallButton label={m.whatsapp_agent_code_back_qr()} onPress={() => { st.patch({ pairMode: 'qr', pairCode: null }); onAskQr(); }}
            disabled={!!st.busy} />
        </View>
        {keep}
      </Card></>;
    }
    return <>{error}<Card>
      <Text style={[styles.title, { color: c.text }]}>{again ? m.whatsapp_agent_pair_again_title() : m.whatsapp_agent_pair_title()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_code_phone_hint()}</Text>
      <TextInput {...input} value={st.pairPhone} onChangeText={(t) => { st.patch({ pairPhone: t }); setPhoneError(''); }}
        placeholder={m.native_whatsapp_pair_phone_placeholder()} accessibilityLabel={m.whatsapp_agent_code_phone_hint()} keyboardType="phone-pad"
        textContentType="telephoneNumber" autoComplete="tel" autoCorrect={false} returnKeyType="done" editable={!st.busy}
        onSubmitEditing={requestCode} />
      {phoneError ? <Text accessibilityRole="alert" style={[styles.small, { color: theme.tokens.status.error }]}>{phoneError}</Text> : null}
      <Button label={m.native_whatsapp_pair_request_code()} onPress={requestCode} disabled={!!st.busy || !zapPhoneDigits(st.pairPhone)}
        loading={st.busy === 'pair'} />
      <SmallButton label={m.whatsapp_agent_code_back_qr()} onPress={() => { st.patch({ pairMode: 'qr' }); onAskQr(); }} disabled={!!st.busy} />
      {keep}
    </Card></>;
  }

  const qr = pairing?.qr_svg && !pairing.qr_expired ? pairing.qr_svg : null;
  return <>{error}<Card>
    <Text style={[styles.title, { color: c.text }]}>{again ? m.whatsapp_agent_pair_again_title() : m.whatsapp_agent_pair_title()}</Text>
    <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_pair_steps()}</Text>
    <View style={styles.qr} accessible accessibilityRole="image"
      accessibilityLabel={qr ? m.whatsapp_agent_pair_title() : pairing?.qr_expired ? m.whatsapp_agent_pair_qr_expired() : m.whatsapp_agent_pair_qr_waiting()}>
      {qr ? <SvgXml xml={qr} width="100%" height="100%" />
        : <Text style={[styles.small, styles.qrWaiting]}>{pairing?.qr_expired ? m.whatsapp_agent_pair_qr_expired() : m.whatsapp_agent_pair_qr_waiting()}</Text>}
    </View>
    {pairing?.qr_expired ? <Button label={m.whatsapp_agent_pair_qr_again()} onPress={onAskQr} disabled={!!st.busy} loading={st.busy === 'pair'} /> : null}
    <Text style={[styles.small, { color: c.muted }]}>{m.whatsapp_agent_pair_qr_note()}</Text>
    <SmallButton label={m.whatsapp_agent_pair_use_code()} onPress={() => st.patch({ pairMode: 'code' })} disabled={!!st.busy} />
    {keep}
  </Card></>;
}

/** O cartão do número de agente conectado ou pausado, da página e da animação da novidade. */
export function StatusCard({ state, machine, paused, onUpdate, overview, busy }: {
  state: ZapState; machine: string; paused: boolean; onUpdate: () => void; overview: WhatsappOverview | null; busy: ZapAct | null;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const number = state.number ? maskPhone(state.number) : '';
  const color = paused ? theme.tokens.status.warning : theme.tokens.status.success;
  const o = overview;
  const tiles: Array<[number, string]> = o ? [
    [o.requests_week, m.whatsapp_agent_stat_requests()], [o.text_decisions_week, m.whatsapp_agent_stat_approvals()], [o.calls_week, m.whatsapp_agent_stat_calls()],
  ] : [];
  return <Card>
    <View style={styles.row}>
      <View style={[styles.dot, { backgroundColor: color }]} />
      <Text style={[styles.strong, styles.flex, { color: c.text }]}>
        {paused ? m.whatsapp_agent_paused({ number }) : m.whatsapp_agent_connected({ number })}
      </Text>
    </View>
    <Text style={[styles.body, { color: c.muted }]}>{paused ? m.whatsapp_agent_paused_body() : m.whatsapp_agent_serving({ machine })}</Text>
    {tiles.length ? <View style={styles.tiles}>
      {tiles.map(([value, label]) => <View key={label} style={[styles.tile, { borderColor: c.border, backgroundColor: c.inset }]}
        accessible accessibilityLabel={`${value} ${label}`}>
        <Text style={[styles.tileValue, { color: c.text }]}>{value}</Text>
        <Text style={[styles.small, { color: c.muted }]}>{label}</Text>
      </View>)}
    </View> : null}
    <View style={[styles.versionRow, { borderTopColor: c.border }]}>
      <View style={styles.flex}>
        <Text style={[styles.body, { color: c.text }]}>
          {'zap '}<Text style={styles.strong}>{state.installed_tag ?? ''}</Text>
        </Text>
        <Text style={[styles.small, { color: state.update ? theme.tokens.status.success : c.muted }]}>
          {state.update ? m.whatsapp_agent_update_available({ tag: state.update.latest }) : m.whatsapp_agent_up_to_date()}
        </Text>
      </View>
      {busy === 'update' ? <ActivityIndicator size="small" color={c.accent} /> : null}
      <SmallButton tone={state.update ? 'primary' : 'plain'} label={state.update ? m.whatsapp_agent_update() : m.whatsapp_agent_check_update()}
        onPress={onUpdate} disabled={!!busy || paused} />
    </View>
  </Card>;
}

/** O que muda com o dono novo, antes de gravar. */
function NextOwner({ next, old, onBack, onConfirm }: { next: { jid: string; name: string }; old: string; onBack: () => void; onConfirm: () => void }) {
  const c = useSettingsColors();
  const number = formatPhone(jidDigits(next.jid));
  const points = [m.whatsapp_agent_owner_confirm_talk(), m.whatsapp_agent_owner_confirm_approve(),
    m.whatsapp_agent_owner_confirm_old({ number: formatPhone(jidDigits(old)) })];
  return <>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_owner_confirm_title({ name: next.name })}</Text>
    {number !== next.name ? <Text style={[styles.body, { color: c.muted }]}>{number}</Text> : null}
    {points.map((text) => <Text key={text} style={[styles.body, { color: c.muted }]}>{`• ${text}`}</Text>)}
    <Button label={m.whatsapp_agent_owner_confirm_ok()} onPress={onConfirm} />
    <Button kind="ghost" label={m.whatsapp_agent_owner_confirm_back()} onPress={onBack} />
  </>;
}

function WhoCard({ server, watched, paused, onAdd, onAddGroup, onOwner }: {
  server: Server; watched: WatchedContact[]; paused: boolean; onAdd: () => void; onAddGroup: () => void; onOwner: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const st = useZapStore();
  const allowed = st.allowed;
  const ignored = st.overview?.ignored ?? [];
  const remove = (jid: string) => { if (allowed) { haptic.selection(); void st.saveAllowed(server, removeZapAllowed(allowed, jid)); } };
  // O nome que o zap deu nesta visita, senão o do vigiado, senão o número.
  const known = [...Object.entries(st.names).map(([jid, name]) => ({ jid, name })), ...watched];
  const chip = (jid: string, group: boolean) => {
    const name = contactName(jid, known);
    return <View key={jid} style={[styles.chip, { borderColor: c.borderStrong }]}>
      <Text style={[styles.small, { color: group ? theme.tokens.status.success : c.muted }]}>{name.replace(/^\+/, '').charAt(0).toUpperCase() || '#'}</Text>
      <Text style={[styles.chipText, { color: c.text }]} numberOfLines={1}>{name}</Text>
      <Pressable onPress={() => remove(jid)} hitSlop={12} accessibilityRole="button" accessibilityLabel={m.whatsapp_contact_remove({ name })}>
        <Icon name="X" size={13} color={c.muted} />
      </Pressable>
    </View>;
  };
  return <Card>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_who_title()}</Text>
    <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_who_body()}</Text>
    {allowed ? <>
      <View style={styles.chips}>
        <View style={[styles.chip, { borderColor: c.accent, backgroundColor: c.accentDim }]}>
          <Text style={[styles.chipText, { color: c.accentText }]}>{m.whatsapp_agent_owner_chip({ number: formatPhone(jidDigits(allowed.owner)) })}</Text>
          <Pressable onPress={onOwner} hitSlop={12} accessibilityRole="button" accessibilityLabel={m.whatsapp_agent_owner_change()}>
            <Text style={[styles.small, styles.strong, { color: c.accentText }]}>{m.whatsapp_agent_owner_change()}</Text>
          </Pressable>
        </View>
        {zapAllowedPeople(allowed).map((jid) => chip(jid, false))}
        <SmallButton label={m.whatsapp_contact_add_contact()} onPress={onAdd} />
      </View>
      <View style={styles.groupRow}>
        <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_agent_groups()}</Text>
        <View style={styles.chips}>
          {allowed.groups.map((jid) => chip(jid, true))}
          <SmallButton label={m.whatsapp_contact_add_group()} onPress={onAddGroup} />
        </View>
      </View>
    </> : st.allowedError ? <Problem tone="error" icon="CircleAlert" text={st.allowedError} action={m.native_server_retry()}
      onPress={() => { void useZapStore.getState().load(server); }} /> : paused ? null : <ActivityIndicator size="small" color={c.accent} />}
    {ignored.length ? <View style={[styles.ignored, { borderTopColor: c.border }]}>
      <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_agent_ignored_title()}</Text>
      {ignored.map((p) => {
        const name = contactName(p.jid, [p]);
        return <View key={p.jid} style={styles.row}>
          <Text style={[styles.body, styles.flex, { color: c.text }]} numberOfLines={1}>{name}</Text>
          <SmallButton label={m.whatsapp_agent_unignore()} onPress={() => { void st.unignore(server, p.jid); }} />
        </View>;
      })}
    </View> : null}
  </Card>;
}

function NotifyCard({ server }: { server: Server }) {
  const c = useSettingsColors();
  const st = useZapStore();
  const on = st.settings?.whatsapp_notify;
  if (on === undefined) return st.settingsError ? <Problem tone="error" icon="CircleAlert" text={st.settingsError} /> : null;
  return <Card>
    <View style={styles.row}>
      <View style={styles.flex}>
        <Text style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_notify_title()}</Text>
        <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_notify_body()}</Text>
      </View>
      <Switch value={on} accessibilityLabel={m.whatsapp_agent_notify_title()}
        onValueChange={(v) => { haptic.selection(); void st.saveSettings(server, { whatsapp_notify: v }); }} />
    </View>
  </Card>;
}

/** A conta Codex gravada: `default` é a padrão do catálogo. */
const codexValue = (a: CodexAccount) => (a.is_default ? 'default' : a.id);

function CallCard({ server }: { server: Server }) {
  const st = useZapStore();
  const settings = st.settings;
  const voice = settings?.call_voice ?? 'gemini';
  const [accounts, setAccounts] = useState<{ list: CodexAccount[]; error: string } | null>(null);
  useEffect(() => {
    if (voice !== 'codex') return;
    let live = true;
    getCodexAccountsForServer(server)
      .then((list) => { if (live) setAccounts({ list, error: '' }); })
      .catch((e: unknown) => { if (live) setAccounts({ list: [], error: zapErrorText(e) }); });
    return () => { live = false; };
  }, [voice, server]);
  if (!settings) return null;
  const account = settings.call_voice_account ?? 'default';
  const chosen = accounts?.list.find((a) => codexValue(a) === account);
  const accountName = chosen ? (chosen.is_default ? m.assistant_engines_default() : chosen.name) : account === 'default' ? m.assistant_engines_default() : account;
  const setVoice = (v: 'gemini' | 'codex') => {
    haptic.selection();
    // A ligação pelo Codex exige a conta: sem escolha, vai a padrão.
    void st.saveSettings(server, v === 'codex' ? { call_voice: v, call_voice_account: account } : { call_voice: v });
  };
  const live = <LiveCallStrip call={st.zap?.call} busy={st.busy === 'hang_up'}
    onHangUp={() => { const id = st.zap?.call?.id; if (id) void st.act(server, 'hang_up', (s) => hangUpZapCall(s, id)); }} />;
  return <CallCardView voice={voice} accountName={accountName} accountError={accounts?.error} urgent={settings.call_owner_urgent} live={live}
    onVoice={setVoice} onUrgent={(v) => { haptic.selection(); void st.saveSettings(server, { call_owner_urgent: v }); }}
    menu={(select) => <MenuView title={m.whatsapp_agent_call_codex_pick()}
      actions={(accounts?.list ?? []).map((a) => ({ id: codexValue(a), title: a.is_default ? m.assistant_engines_default() : a.name,
        state: (codexValue(a) === account ? 'on' : 'off') as 'on' | 'off' }))}
      onPressAction={({ nativeEvent }) => {
        if (nativeEvent.event !== account) { haptic.selection(); void st.saveSettings(server, { call_voice_account: nativeEvent.event }); }
      }}>
      {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
      {select}
    </MenuView>} />;
}

/** O cartão "Ligação", da página e da animação da novidade; `menu` embrulha a conta do Codex no menu das contas e `live` é
 *  a faixa da ligação no ar, logo abaixo do título. */
export function CallCardView({ voice, accountName, accountError, urgent, live, onVoice, onUrgent, menu }: {
  voice: 'gemini' | 'codex'; accountName: string; accountError?: string; urgent: boolean | undefined; live?: ReactNode;
  onVoice: (v: 'gemini' | 'codex') => void; onUrgent: (v: boolean) => void; menu?: (select: ReactElement) => ReactNode;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const select = <View accessible accessibilityRole="button" accessibilityLabel={m.whatsapp_agent_call_codex_account({ name: accountName })}
    style={[styles.select, { borderColor: c.borderStrong }]}>
    <Text style={[styles.body, styles.flex, { color: c.text }]}>{m.whatsapp_agent_call_codex_account({ name: accountName })}</Text>
    <Icon name="ChevronDown" size={14} color={c.muted} />
  </View>;
  return <Card>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.whatsapp_agent_call_title()}</Text>
    {live}
    <Text style={[styles.body, { color: c.muted }]}>{m.whatsapp_agent_call_body()}</Text>
    <Text style={[styles.small, { color: c.faint }]}>{m.whatsapp_agent_call_voice()}</Text>
    <Segmented options={[{ v: 'gemini', label: m.whatsapp_agent_call_gemini() }, { v: 'codex', label: providerName('codex') }]}
      value={voice} onChange={onVoice} label={m.whatsapp_agent_call_voice()} />
    {voice === 'gemini' ? <Text style={[styles.small, { color: c.muted }]}>{m.whatsapp_agent_call_gemini_note()}</Text>
      : menu ? menu(select) : select}
    {voice === 'codex' && accountError ? <Text accessibilityRole="alert" style={[styles.small, { color: theme.tokens.status.error }]}>
      {accountError}
    </Text> : null}
    {urgent !== undefined ? <View style={[styles.versionRow, { borderTopColor: c.border }]}>
      <View style={styles.flex}>
        <Text style={[styles.body, { color: c.text }]}>{m.whatsapp_agent_call_urgent()}</Text>
        <Text style={[styles.small, { color: c.muted }]}>{m.whatsapp_agent_call_urgent_hint()}</Text>
      </View>
      <Switch value={urgent} accessibilityLabel={m.whatsapp_agent_call_urgent()} onValueChange={onUrgent} />
    </View> : null}
  </Card>;
}

function ConfirmSheet({ kind, onConfirm, onClose }: { kind: Confirm; onConfirm: () => void; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  const [title, text, ok] = kind === 'disconnect'
    ? [m.whatsapp_agent_disconnect_title(), m.whatsapp_agent_disconnect_body(), m.whatsapp_agent_disconnect()]
    : [m.whatsapp_agent_remove_title(), m.whatsapp_agent_remove_body(), m.whatsapp_agent_remove_ok()];
  return <Sheet open onDismiss={onClose}>
    <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{text}</Text>
      <Button kind="danger" label={ok} onPress={onConfirm} />
      <Button kind="ghost" label={m.native_cancel()} onPress={onClose} />
    </ScrollView>
  </Sheet>;
}

const styles = StyleSheet.create((theme) => ({
  stack: { gap: theme.base.space[3] },
  dim: { gap: theme.base.space[3], opacity: 0.45 },
  flex: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 20 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  strong: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  dot: { width: 9, height: 9, borderRadius: theme.base.radius.full },
  pills: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  // 44 pt: alvo de toque mínimo.
  pill: {
    minHeight: 44, flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[2], borderWidth: 1,
    borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5],
  },
  notice: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3] },
  ghost: { height: 90, borderRadius: theme.base.radius.md, borderWidth: 1 },
  ghostTall: { height: 150, borderRadius: theme.base.radius.md, borderWidth: 1 },
  actions: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  links: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  tiles: { flexDirection: 'row', gap: theme.base.space[2] },
  tile: { flex: 1, minWidth: 0, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[0.5] },
  tileValue: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  versionRow: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderTopWidth: StyleSheet.hairlineWidth,
    paddingTop: theme.base.space[3], marginTop: theme.base.space[1],
  },
  chips: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  chip: {
    minHeight: 36, maxWidth: '100%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderWidth: 1,
    borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3],
  },
  chipText: { fontSize: theme.base.text.sm, flexShrink: 1 },
  groupRow: { gap: theme.base.space[1.5] },
  ignored: { borderTopWidth: StyleSheet.hairlineWidth, paddingTop: theme.base.space[2], gap: theme.base.space[1] },
  select: {
    minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderWidth: 1,
    borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3],
  },
  // Fundo branco fixo: o leitor do WhatsApp não lê o QR sobre o tema escuro.
  qr: {
    width: 200, height: 200, alignSelf: 'center', padding: theme.base.space[2], borderRadius: theme.base.radius.sm, backgroundColor: '#ffffff',
    alignItems: 'center', justifyContent: 'center', marginVertical: theme.base.space[2],
  },
  qrWaiting: { color: '#000000', textAlign: 'center' },
  code: { fontSize: theme.base.text.xl, letterSpacing: 4, textAlign: 'center', fontWeight: theme.base.weight.semibold, paddingVertical: theme.base.space[2] },
  sheet: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[4], gap: theme.base.space[3] },
}));
