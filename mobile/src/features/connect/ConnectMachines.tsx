import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Alert, AppState, Platform, Pressable, Text, View } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from 'react-native-reanimated';
import Constants from 'expo-constants';
import { useFocusEffect, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AccountDevice, ConnectMachine, LinkedLogin, Server } from '@hangar/core';
import { keptClear, useKept, useKeptPage } from '../config/keptState';
import { InfoNotice } from '../config/InfoNotice';
import { Pill } from '../config/PageHeader';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Field, MachineSheet, MachineSheetHeading, Notice, styles as machineStyles, useMachineAction } from '../machines/parts';
import { Toggle } from '../assistant/AssistantPageParts';
import { ownServers, useServers } from '../../stores/servers';
import { prefs } from '../../stores/prefs';
import { accessRequests, accountPhones, deviceLegend, looksLikeEmail, machineLegend, needsEntry, readInstallCode, requestLegend,
  testGroup, useConnect, type ConnectState } from './connectStore';
import { legendProps } from './ConnectLegend';
import { EmailCodeStep, validCode } from './EmailCodeStep';
import { ConnectMark } from './ConnectHero';
import { ComputerDetail } from './ComputerDetail';
import { useAppleLogin } from './appleLogin';
import { AppleMark } from './AppleMark';
import { GoogleMark } from './GoogleMark';
import { useGoogleWaiting } from './useGoogleWaiting';
import { MachineState, addToApp, stateLabel, useMachineStatus } from './MachineState';
import { messageStyles } from '../login/messageStyles';
import { TourAnchor } from '../tour/TourAnchor';
import { TutorialLink } from '../tutorials/TutorialLink';
import { shareInstall } from '../demo/installLink';
import { openDemo } from '../demo/openDemo';
import { isDemoServer } from '../../net/demo';
import { DemoButton, Step } from '../demo/parts';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

const DEVICES_REFRESH_MS = 10_000;
const APPLE_RELAY = '@privaterelay.appleid.com';
const EMAIL_BANNER_KEY = 'cp_connect_email_banner_v1:';
// O aviso adiado volta depois deste prazo: a conta sem e-mail não recupera a senha.
const EMAIL_BANNER_SNOOZE_MS = 7 * 24 * 60 * 60_000;

function confirm(title: string, body: string, label: string, onYes: () => void, destructive = false) {
  Alert.alert(title, body, [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: label, style: destructive ? 'destructive' : 'default', onPress: onYes },
  ]);
}

/** Enquanto a pessoa olha a conta, a liberação deste aparelho, o pedido de outro e o computador novo aparecem sozinhos:
 *  fora da tela, ou com o app no fundo, não consulta. */
export function useAccountPolling() {
  // O relógio refaz as legendas ("há 5 min") mesmo quando nenhuma lista muda.
  const [, setClock] = useState(0);
  useFocusEffect(useCallback(() => {
    const timer = setInterval(() => {
      if (AppState.currentState !== 'active') return;
      void useConnect.getState().refreshDevices();
      void useConnect.getState().refreshMachines();
    }, DEVICES_REFRESH_MS);
    const clock = setInterval(() => { if (AppState.currentState === 'active') setClock(Date.now()); }, 60_000);
    return () => { clearInterval(timer); clearInterval(clock); };
  }, []));
}

export function ConnectMachines() {
  const c = useSettingsColors();
  const machines = useConnect((s) => s.machines);
  const error = useConnect((s) => s.machinesError);
  const loading = useConnect((s) => s.loadingMachines);
  const entries = useConnect((s) => s.entries);
  const servers = useServers((s) => s.servers);
  const enabled = useMemo(() => ownServers(servers).filter((s) => !s.disabled), [servers]);
  const status = useConnect((s) => s.device?.status);
  useEffect(() => {
    void useConnect.getState().refreshMachines();
    void useConnect.getState().refreshDevices();
    void useConnect.getState().refreshEmail();
  }, []);
  // Os ajustes só respondem a aparelho liberado.
  useEffect(() => { if (status === 'approved') void useConnect.getState().refreshSettings(); }, [status]);
  useAccountPolling();
  const waiting = machines?.filter((machine) => entries[machine.machine_id]?.phase === 'waiting') ?? [];
  // Conta lida e sem computador: a tela mostra como instalar. Computador que entrou pelo QR ou pelo endereço já tem o
  // Hangar: só falta ligar o Connect nele.
  const noComputer = machines?.length === 0 && (status === 'pending' || status === 'approved') && ownServers(servers).every(isDemoServer);
  // Quem entrou pelo e-mail ganhou um nome sorteado, que não diz nada a ele.
  const shownName = useConnect((s) => s.email?.email ?? s.settings?.apple?.email ?? s.account?.name ?? '');
  const [editingEmail, setEditingEmail] = useState(false);
  const [emailSaved, setEmailSaved] = useState('');
  const editEmail = () => { haptic.selection(); setEmailSaved(''); setEditingEmail(true); };
  const banner = useEmailBanner();
  const [detail, setDetail] = useState<ConnectMachine | null>(null);
  const listed = detail ? machines?.find((machine) => machine.machine_id === detail.machine_id) : undefined;
  return <>
    <View style={[styles.header, { borderColor: c.border }]}>
      <ConnectMark size={40} />
      <View style={styles.headerText}>
        <Text accessibilityRole="header" style={[styles.headerTitle, { color: c.text }]}>{m.connect_title()}</Text>
        <Text style={[styles.headerSub, { color: c.muted }]}>{shownName}</Text>
      </View>
    </View>
    {/* O pedido esperando vem antes de tudo: quem pediu está com o celular na mão agora. */}
    {status === 'approved' ? <AccessRequests /> : null}
    {noComputer ? <InstallFirst onEmail={editEmail} /> : <DeviceState />}
    {banner.shown ? <EmailBanner onAdd={editEmail} onLater={banner.later} /> : null}
    {/* Máquina sem a versão nova ainda pede a aprovação nela mesma. */}
    {waiting.map((machine) => <View key={machine.machine_id} style={styles.waiting}>
      <ActivityIndicator color={c.accent} />
      <View style={styles.waitingText}><Notice text={m.connect_waiting_notice({ name: machine.name })} /></View>
    </View>)}
    {noComputer ? null : <SectionCard icon="Monitor" title={m.connect_account_computers_title()} subtitle={m.connect_computers_subtitle()}>
      {machines === null && !error ? <MachineRow title={loading ? m.mobile_machines_busy() : m.comum_carregando()} /> : null}
      {machines?.length === 0 ? <>
        <MachineRow title={m.connect_machines_empty()} />
        <TutorialLink topic="tutorial-connect" />
      </> : null}
      {machines?.map((machine) => <MachineItem key={machine.machine_id} machine={machine} onOpen={() => setDetail(machine)} />)}
    </SectionCard>}
    <Notice text={error} error />
    {/* Puxar para atualizar não se vê: o erro traz o caminho à mostra. */}
    {error ? <MachineGroup>
      <MachineRow title={m.mobile_machines_retry()} action disabled={loading} onPress={() => { void useConnect.getState().refreshMachines(); }} />
    </MachineGroup> : null}
    {status === 'approved' ? <RequireApproval /> : null}
    {status === 'approved' ? <AccountPhones /> : null}
    <ConnectRecovery servers={enabled} />
    <MachineHelp>{`${m.connect_footer_password()} ${m.connect_footer_dbip()}`}</MachineHelp>
    <AccountRows onEmail={editEmail} bannerShown={banner.shown} />
    <Notice text={emailSaved} />
    {editingEmail ? <EmailSheet onClose={() => setEditingEmail(false)}
      onConfirmed={() => { setEditingEmail(false); setEmailSaved(m.connect_email_confirmed()); }} /> : null}
    {detail ? <ComputerSheet key={detail.machine_id} machine={listed ?? detail} gone={machines !== null && !listed}
      onClose={() => setDetail(null)} /> : null}
  </>;
}

/** Desligado, quem prova o e-mail entra direto; ligado, espera a liberação num aparelho que já está. */
function RequireApproval() {
  const on = useConnect((s) => s.settings?.require_approval);
  const action = useMachineAction();
  if (on === undefined) return null;
  const change = (next: boolean) => {
    void action.run(async () => {
      try { await useConnect.getState().setRequireApproval(next); }
      catch (error) { haptic.error(); throw error; }
    }, () => {});
  };
  return <>
    <MachineGroup>
      <MachineRow title={m.connect_require_approval_title()} description={m.connect_require_approval_hint()}
        trailing={<Toggle value={on} disabled={action.busy} label={m.connect_require_approval_title()} onChange={change} />} />
    </MachineGroup>
    <Notice text={action.error} error />
  </>;
}

/** Conta sem senha nem e-mail que a pessoa conheça: nenhum, ou o de repasse da Apple. */
const onlyAppleOpens = ({ email, settings }: ConnectState) =>
  settings?.has_password === false && !!settings.apple && !!email && (!email.email || email.email.endsWith(APPLE_RELAY));

/** Com o que a pessoa entra no computador, onde não há Apple; `null`: ainda não tem com o quê. */
const computerLogin = (s: ConnectState) =>
  onlyAppleOpens(s) ? s.settings?.google?.email ?? null : s.email?.email ?? s.settings?.google?.email ?? s.account?.name ?? '';

/** A troca de e-mail pede a senha ou, na conta que só a Apple abre, a folha dela neste aparelho. */
function useEmailEditable() {
  const appleHere = !!useAppleLogin();
  return useConnect((s) => s.settings?.has_password !== false || (appleHere && onlyAppleOpens(s)));
}

/** Conta sem e-mail não recupera a senha: o aviso pode ser adiado por uma semana, por conta. Com um pendente, a linha da conta já diz. */
function useEmailBanner() {
  const name = useConnect((s) => s.account?.name ?? '');
  const missing = useConnect((s) => !!s.email && !s.email.email && !s.email.pending && s.settings?.has_password !== false);
  const [dismissed, setDismissed] = useState('');
  const key = EMAIL_BANNER_KEY + name;
  const shown = missing && dismissed !== name && Date.now() >= (prefs.getNumber(key) ?? 0) + EMAIL_BANNER_SNOOZE_MS;
  const later = () => {
    haptic.selection();
    try { prefs.set(key, Date.now()); } catch { /* sem gravar, some só até a próxima abertura */ }
    setDismissed(name);
  };
  return { shown, later };
}

function EmailBanner({ onAdd, onLater }: { onAdd: () => void; onLater: () => void }) {
  return <>
    <InfoNotice text={m.connect_email_banner()} />
    <MachineGroup>
      {/* Com o aviso à mostra a linha da conta sai, e a dica do tour aponta este botão. */}
      <TourAnchor id="connect-email">
        <MachineRow title={m.connect_email_add()} action onPress={onAdd} />
      </TourAnchor>
      <MachineRow title={m.connect_email_later()} onPress={onLater} />
    </MachineGroup>
  </>;
}

/** Este aparelho na conta: esperando a liberação, sem acesso, ou o erro que impediu saber. */
function DeviceState() {
  const status = useConnect((s) => s.device?.status);
  const error = useConnect((s) => s.deviceError);
  const tap = (work: () => Promise<void>) => () => { haptic.selection(); void work(); };
  if (error) return <>
    <Notice text={error} error />
    <MachineGroup><MachineRow title={m.mobile_machines_retry()} action onPress={tap(() => useConnect.getState().refreshDevices())} /></MachineGroup>
  </>;
  if (status === 'pending') return <ReleaseCard />;
  // Sem a conta, a tela volta à entrada: o código ou o Google provam de novo quem é, e o aparelho entra liberado.
  if (status === 'revoked') return <>
    <Notice text={m.connect_device_revoked_notice()} error />
    <MachineGroup><MachineRow title={m.connect_reenter()} action onPress={tap(() => useConnect.getState().signOut().catch((e: Error) => { toast.erro(e.message); }))} /></MachineGroup>
  </>;
  return null;
}

function useInstallCode() {
  const [code, setCode] = useState('');
  useEffect(() => {
    let alive = true;
    void readInstallCode().then((value) => { if (alive) setCode(value); });
    return () => { alive = false; };
  }, []);
  return code;
}

// Lido letra a letra: o leitor de tela juntaria o código numa palavra.
const spelled = (code: string) => code.replace('-', '').split('').join(' ');

/** Os passos que faltam a quem criou a conta pelo celular. */
function InstallFirst({ onEmail }: { onEmail: () => void }) {
  const router = useRouter();
  const login = useConnect(computerLogin);
  const emailEditable = useEmailEditable();
  const c = useSettingsColors();
  const code = useInstallCode();
  const pending = useConnect((s) => s.device?.status === 'pending');
  const deviceError = useConnect((s) => s.deviceError);
  const withoutServers = useServers((s) => s.servers.length === 0);
  return <>
    <View style={[styles.install, { borderColor: c.border }]}>
      <Text accessibilityRole="header" style={[styles.installTitle, { color: c.text }]}>{m.connect_install_missing()}</Text>
      <Text style={[styles.installText, { color: c.muted }]}>{m.connect_install_missing_body()}</Text>
      <Step n={1} done title={m.connect_step_account()} />
      <Step n={2} title={m.connect_step_install()} text={m.connect_step_install_body()}>
        <DemoButton kind="primary" icon="Share" label={m.install_send()} onPress={() => { void shareInstall(); }} />
        <DemoButton kind="link" label={m.connect_step_command()} onPress={() => router.push('/install' as never)} />
      </Step>
      {login === null ? <Step n={3} title={m.connect_step_email()} text={m.connect_step_email_body()}>
        {emailEditable ? <DemoButton label={m.connect_email_add()} onPress={onEmail} /> : null}
      </Step> : <Step n={3} title={m.connect_step_sign_in({ name: login })} text={m.connect_step_sign_in_body()} />}
      {pending ? <Step n={4} title={m.install_release_title()} text={m.connect_step_release_body()}>
        {code ? <Text selectable accessibilityLabel={spelled(code)} style={[styles.installCode, { color: c.text }]}>{code}</Text> : null}
      </Step> : null}
      <View style={styles.installWait}>
        <ActivityIndicator size="small" color={c.accent} />
        <Text style={[styles.installText, styles.waitingText, { color: c.muted }]}>{m.connect_waiting_computer()}</Text>
      </View>
    </View>
    <Notice text={deviceError} error />
    {withoutServers ? <DemoButton label={m.connect_demo_meanwhile()} onPress={() => openDemo(router)} /> : null}
    <DemoButton kind="link" label={m.demo_question()} onPress={() => router.push('/help' as never)} />
  </>;
}

/** A liberação vale uma vez para a conta toda; o código deixa quem libera conferir que é este celular. */
function ReleaseCard() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const code = useInstallCode();
  const warn = theme.tokens.status.warning;
  return <View style={styles.release}>
    <Text accessibilityRole="header" style={[styles.releaseTitle, { color: c.text }]}>{m.connect_release_title()}</Text>
    <View style={[styles.releaseBox, { borderColor: warn, backgroundColor: withAlpha(warn, 0.12) }]}>
      <View style={styles.releaseHead}>
        <ActivityIndicator color={warn} />
        <Text style={[styles.releaseStrong, { color: warn }]}>{m.connect_release_waiting()}</Text>
      </View>
      <Text style={[styles.releaseText, { color: warn }]}>{m.connect_release_body()}</Text>
    </View>
    {code ? <>
      <Text style={[styles.releaseHint, { color: c.muted }]}>{m.connect_release_code()}</Text>
      <Text selectable accessibilityLabel={spelled(code)} style={[styles.code, { color: c.text }]}>{code}</Text>
    </> : null}
  </View>;
}

/** Linha de um computador da conta: a situação dele à direita, e o toque abre o menu. */
function MachineItem({ machine, onOpen }: { machine: ConnectMachine; onOpen: () => void }) {
  const status = useMachineStatus(machine);
  const { meta, metaLabel } = legendProps(machineLegend(machine));
  // `accent` sem valor só tira a seta: à direita já está a situação.
  return <MachineRow title={machine.name} meta={meta} metaLabel={[metaLabel, stateLabel(status)].filter(Boolean).join(', ')} description={status.error}
    valueTone="accent" trailing={<MachineState machine={machine} status={status} />} onPress={onOpen} />;
}

/** Menu de um computador. `gone`: ele saiu da conta com o menu aberto. */
function ComputerSheet({ machine, gone, onClose }: { machine: ConnectMachine; gone: boolean; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const status = useMachineStatus(machine);
  const entering = useConnect((s) => ['asking', 'waiting'].includes(s.entries[machine.machine_id]?.phase ?? ''));
  const blocked = useConnect((s) => s.device?.status === 'pending' || s.device?.status === 'revoked');
  const remove = useMachineAction();
  const [open, setOpen] = useState(true);
  const close = () => setOpen(false);
  const leave = () => {
    haptic.selection();
    useConnect.getState().removeFromApp(machine);
    close();
  };
  const askRemove = () => confirm(m.connect_computer_remove_title({ name: machine.name }), m.connect_computer_remove_body(),
    m.connect_computer_remove(), () => {
      void remove.run(async () => {
        try { await useConnect.getState().removeMachine(machine); }
        catch (error) { haptic.error(); throw error; }
        haptic.success();
      }, close);
    }, true);
  const canAdd = !blocked && (status.kind === 'removed' || status.kind === 'failed' || status.kind === 'refused');
  return <Sheet open={open && !gone} sizes={['auto']} onDismiss={onClose}>
    <View style={[styles.menu, { paddingBottom: insets.bottom + 16 }]}>
      <MachineSheetHeading title={machine.name} onClose={close} />
      <ComputerDetail next={canAdd ? { title: stateLabel(status), reason: status.error, onPress: () => { close(); addToApp(machine); } } : null}
        busy={remove.busy} removeDisabled={blocked || entering || remove.busy}
        onLeave={status.kind === 'removed' || entering ? undefined : leave} onRemove={askRemove} />
      <Notice text={remove.error} error />
    </View>
  </Sheet>;
}

/** O caminho de volta de quem foi recusado: pedir a entrada de novo, ou religar o Connect sobre a senha guardada. */
export function ConnectRecovery({ servers }: { servers: Server[] }) {
  const router = useRouter();
  const action = useMachineAction();
  useEffect(() => { void useConnect.getState().load(); }, []);
  const refused = servers.filter(needsEntry);
  const off = servers.filter((s) => s.connectOff && !s.disabled);
  const reenter = (server: Server) => {
    void useConnect.getState().reenter(server);
    router.push('/connect' as never);
  };
  const turnOn = (server: Server) => action.run(() => useConnect.getState().turnOnConnect(server), () => {},
    (on) => (on ? m.connect_turned_on() : m.connect_turn_on_pending()));
  return <>
    {refused.length || off.length ? <MachineGroup>
      {refused.map((server) => <MachineRow key={server.id} title={server.label} description={m.connect_refused_help()}
        value={m.connect_reenter()} onPress={() => reenter(server)} />)}
      {off.map((server) => <MachineRow key={server.id} title={server.label} description={m.connect_off_help()}
        value={m.connect_turn_on()} disabled={action.busy} onPress={() => { void turnOn(server); }} />)}
    </MachineGroup> : null}
    <Notice text={action.error} error /><Notice text={action.message} />
  </>;
}

/** Liberar, Recusar e Tirar o acesso de aparelhos da conta, com a mesma confirmação nas listas. */
function useAnswerDevice() {
  const action = useMachineAction();
  const run = (work: () => Promise<void>) => {
    void action.run(async () => {
      try { await work(); }
      catch (failed) { haptic.error(); throw failed; }
      haptic.success();
    }, () => {});
  };
  const answer = (row: AccountDevice, approve: boolean) => run(() => useConnect.getState().answerDevice(row.device_id, approve));
  const release = (row: AccountDevice) => Alert.alert(m.connect_account_device_release_title({ name: row.name }), m.connect_account_device_release_body(), [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: m.connect_account_device_release(), onPress: () => answer(row, true) },
  ]);
  const revokeAll = (rows: AccountDevice[]) => run(() => useConnect.getState().revokeDevices(rows.map((row) => row.device_id)));
  return { action, answer, release, revokeAll };
}

/** Os pedidos esperando liberação, no topo da tela: quem pediu está com o aparelho na mão agora. */
function AccessRequests() {
  const c = useSettingsColors();
  const rows = useConnect((s) => s.devices.rows);
  const self = useConnect((s) => s.device?.id);
  const { action, answer, release } = useAnswerDevice();
  const pending = accessRequests(rows, self);
  return <>
    {pending.length ? <SectionCard icon="Smartphone" tone="warning" title={m.connect_requests_title()} count={String(pending.length)}
      subtitle={m.connect_request_help()}>
      {pending.map((row) => <Fragment key={row.device_id}>
        {/* O código é o que o aparelho que pediu mostra: quem libera confere que é ele. */}
        <MachineRow title={m.connect_request_title({ name: row.name })} {...legendProps(requestLegend(row))}
          leading={<Icon name={row.kind === 'machine' ? 'Laptop' : 'Smartphone'} size={18} color={c.muted} />} />
        <MachineRow title={m.connect_account_device_release()} accessibilityLabel={m.connect_request_release_label({ name: row.name })}
          action disabled={action.busy} onPress={() => release(row)} />
        <MachineRow title={m.connect_device_deny()} accessibilityLabel={m.connect_request_deny_label({ name: row.name })}
          danger action disabled={action.busy} onPress={() => answer(row, false)} />
      </Fragment>)}
    </SectionCard> : null}
    <Notice text={action.error} error />
  </>;
}

/** Celulares com acesso: liberados na conta, entram em todos os computadores dela; o liberado perde o acesso daqui. */
function AccountPhones() {
  const { rows, error } = useConnect((s) => s.devices);
  const selfId = useConnect((s) => s.device?.id);
  const { action, answer, revokeAll } = useAnswerDevice();
  const { self, phones, tests, total } = accountPhones(rows, selfId);
  const revoke = (row: AccountDevice) => confirm(m.connect_device_revoke_title({ name: row.name }), m.connect_account_device_revoke_body(),
    m.connect_device_revoke(), () => answer(row, false), true);
  const group = tests.length ? testGroup(tests) : null;
  const many = tests.length > 1;
  const revokeTests = () => (many
    ? confirm(m.connect_phones_test_revoke_title({ n: tests.length }), m.connect_phones_test_revoke_body(), m.connect_phones_test_revoke({ n: tests.length }),
      () => revokeAll(tests), true)
    : revoke(tests[0]));
  return <>
    {/* A dica do tour aponta a lista: cidade, uso e liberação dizem quem entrou. */}
    <TourAnchor id="connect-phones">
      <SectionCard icon="Smartphone" title={m.connect_devices_all()} count={rows ? String(total) : undefined} subtitle={m.connect_phones_hint()}>
        {rows === null && !error ? <MachineRow title={m.comum_carregando()} /> : null}
        {rows && !total ? <MachineRow title={m.connect_phones_empty()} /> : null}
        {self ? <MachineRow title={Constants.deviceName || self.name} value={m.connect_device_this()} {...legendProps(deviceLegend(self))} /> : null}
        {phones.map((row) => <MachineRow key={row.device_id} title={row.name} {...legendProps(deviceLegend(row))}
          value={m.connect_device_revoke()} disabled={action.busy} onPress={() => revoke(row)} />)}
        {group ? <MachineRow title={group.name} badge={m.connect_phones_test({ n: tests.length })} {...legendProps(group.legend)}
          accessibilityLabel={`${group.name}, ${m.connect_phones_test({ n: tests.length })}`}
          value={many ? m.connect_phones_test_revoke({ n: tests.length }) : m.connect_device_revoke()} disabled={action.busy} onPress={revokeTests} /> : null}
      </SectionCard>
    </TourAnchor>
    {/* Com a lista antiga na tela, o erro avisa que ela pode estar velha. */}
    <Notice text={error} error />
    {error ? <MachineGroup>
      <MachineRow title={m.mobile_machines_retry()} action onPress={() => { void useConnect.getState().refreshDevices(); }} />
    </MachineGroup> : null}
    <Notice text={action.error} error />
  </>;
}

/** O Google ou a Apple que também abre esta conta. `login` `undefined`: ajuste ainda não lido. */
function LinkedLoginRow({ title, mark, login, waiting = false, action, onLink, onUnlink }: {
  title: string; mark: ReactNode; login: LinkedLogin | null | undefined; waiting?: boolean; action: ReturnType<typeof useMachineAction>;
  onLink: () => Promise<void>; onUnlink: () => Promise<void>;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const linking = waiting && !login;
  const reduced = useReducedMotion();
  const flash = useSharedValue(0);
  // Só o vínculo feito agora pisca.
  const before = useRef(login);
  useEffect(() => {
    if (login && before.current === null && !reduced) flash.value = withSequence(withTiming(1, { duration: 400 }), withTiming(0, { duration: 1200 }));
    before.current = login;
  }, [login, reduced, flash]);
  const flashing = useAnimatedStyle(() => ({ opacity: flash.value }));
  const run = (work: () => Promise<void>) => {
    haptic.selection();
    void action.run(async () => {
      try { await work(); }
      catch (error) { haptic.error(); throw error; }
    }, () => {});
  };
  const label = login ? m.connect_google_unlink() : m.connect_google_link();
  return <View>
    <Animated.View pointerEvents="none" style={[styles.linkFlash, { backgroundColor: withAlpha(theme.tokens.status.success, 0.16) }, flashing]} />
    {/* Só o texto é tocável: desvincular age direto, e a linha inteira pegaria toque sem querer. */}
    <MachineRow title={title} leading={mark}
      // O espaço guarda a altura da linha enquanto a dica some.
      description={login ? login.email : linking ? ' ' : m.connect_google_hint_short()}
      trailing={linking ? <Text accessibilityLiveRegion="polite" style={[styles.linkAction, { color: c.accentText }]}>{m.connect_google_linking()}</Text>
        : login && !login.removable ? null
          : <Pressable accessibilityRole="button" accessibilityLabel={`${label}, ${title}`} accessibilityState={{ disabled: action.busy }}
            disabled={action.busy} hitSlop={14} onPress={() => run(login ? onUnlink : onLink)}
            style={({ pressed }) => ({ opacity: pressed || action.busy ? 0.5 : 1 })}>
            <Text style={[styles.linkAction, { color: login ? c.muted : c.accentText }]}>{label}</Text>
          </Pressable>} />
  </View>;
}

function GoogleRow({ action }: { action: ReturnType<typeof useMachineAction> }) {
  const { linkGoogle, unlinkGoogle } = useConnect.getState();
  return <LinkedLoginRow title={m.connect_google()} mark={<GoogleMark size={26} />} login={useConnect((s) => s.settings?.google)}
    waiting={useGoogleWaiting()} action={action} onLink={linkGoogle} onUnlink={unlinkGoogle} />;
}

function AppleRow({ action }: { action: ReturnType<typeof useMachineAction> }) {
  const { linkApple, unlinkApple } = useConnect.getState();
  return <LinkedLoginRow title={m.connect_apple()} mark={<AppleMark size={26} />} login={useConnect((s) => s.settings?.apple)}
    action={action} onLink={linkApple} onUnlink={unlinkApple} />;
}

function AccountRows({ onEmail, bannerShown }: { onEmail: () => void; bannerShown: boolean }) {
  const name = useConnect((s) => s.account?.name);
  // A troca de senha pede a atual, que a conta aberta pelo e-mail, pelo Google ou pela Apple não tem.
  const withPassword = useConnect((s) => s.settings?.has_password !== false);
  const emailEditable = useEmailEditable();
  const email = useConnect((s) => s.email);
  const emailError = useConnect((s) => s.emailError);
  const emailSupported = useConnect((s) => s.emailSupported);
  const appleHere = !!useAppleLogin();
  // No iPhone o Google só aparece ao lado da Apple, como na entrada.
  const withGoogle = useConnect((s) => (Platform.OS === 'android' || appleHere) && !!s.settings?.google_available);
  // Já vinculada, a linha aparece em qualquer aparelho, para desvincular.
  const withApple = useConnect((s) => !!s.settings?.apple || (appleHere && !!s.settings?.apple_available));
  const googleTaken = useConnect((s) => s.googleTaken);
  const appleTaken = useConnect((s) => s.appleTaken);
  const [changing, setChanging] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const action = useMachineAction();
  const endSessions = () => confirm(m.connect_end_sessions(), m.connect_end_sessions_body(), m.connect_end_sessions(),
    () => { void action.run(() => useConnect.getState().endSessions(), () => {}); }, true);
  return <>
    <MachineGroup>
      <MachineRow title={m.connect_account()} value={email?.email ?? name} />
      {!emailSupported || email?.email && !email.pending ? null : <MachineRow title={m.connect_email()}
        value={email ? email.email ?? undefined : emailError ? undefined : m.comum_carregando()}
        description={email?.pending ? m.connect_email_pending({ email: email.pending }) : undefined} />}
      {withApple ? <AppleRow action={action} /> : null}
      {withGoogle ? <GoogleRow action={action} /> : null}
      {/* O aviso no topo já traz "Cadastrar e-mail": a linha não repete o botão. */}
      {!emailSupported || bannerShown || !emailEditable ? null : <TourAnchor id="connect-email">
        <MachineRow title={email?.email ? m.connect_email_change() : m.connect_email_add()} disabled={action.busy} onPress={onEmail} />
      </TourAnchor>}
      {withPassword ? <MachineRow title={m.connect_password_title()} disabled={action.busy} onPress={() => setChanging(true)} /> : null}
      <MachineRow title={m.connect_sign_out()} action disabled={action.busy} onPress={() => { void action.run(() => useConnect.getState().signOut(), () => {}); }} />
      <MachineRow title={m.connect_end_sessions()} danger action disabled={action.busy} onPress={endSessions} />
      <TourAnchor id="connect-delete-account">
        <MachineRow title={m.connect_delete_account()} danger action disabled={action.busy} onPress={() => setDeleting(true)} />
      </TourAnchor>
    </MachineGroup>
    {withApple && appleTaken ? <View style={messageStyles.errorBox}>
      <Text accessibilityRole="alert" style={messageStyles.errorText}>{m.connect_apple_taken({ email: appleTaken })}</Text>
    </View> : null}
    {withGoogle && googleTaken ? <View style={messageStyles.errorBox}>
      <Text accessibilityRole="alert" style={messageStyles.errorText}>{m.connect_google_taken({ email: googleTaken })}</Text>
    </View> : null}
    <MachineHelp>{m.connect_sign_out_help()}</MachineHelp>
    <Notice text={emailError} error />
    <Notice text={action.error} error />
    {changing ? <PasswordSheet onClose={() => setChanging(false)} /> : null}
    {deleting ? <DeleteAccountSheet appleHere={appleHere} onClose={() => setDeleting(false)} /> : null}
  </>;
}

function DeleteAccountSheet({ appleHere, onClose }: { appleHere: boolean; onClose: () => void }) {
  const name = useConnect((s) => s.email?.email ?? s.account?.name ?? '');
  const hasPassword = useConnect((s) => s.settings?.has_password);
  // Aparelho não liberado não lê o ajuste: com e-mail na conta, o código fica à mão ao lado da senha.
  const canUseCode = useConnect((s) => !!s.email?.email);
  const [codeChosen, setCodeChosen] = useState(false);
  const byApple = useConnect((s) => appleHere && s.settings?.has_password === false && !!s.settings.apple);
  // Sem senha, sem e-mail que receba o código e sem a Apple neste aparelho, nada aqui prova que é o dono.
  const elsewhere = useConnect((s) => !byApple && s.settings?.has_password === false && s.email?.email === null);
  const byCode = !byApple && (codeChosen || hasPassword === false);
  const [password, setPassword] = useState('');
  const [requestId, setRequestId] = useState('');
  const [code, setCode] = useState('');
  const [open, setOpen] = useState(true);
  const dismissed = useRef<(() => void) | null>(null);
  // Já fechada (arrastada durante o pedido) não volta a avisar: a saída da conta não espera por ela.
  const closed = useRef(false);
  useEffect(() => () => { closed.current = true; }, []);
  const action = useMachineAction();
  const ready = !action.busy && (byApple || (byCode ? !!requestId && validCode(code) : !!password));
  const sendCode = () => {
    haptic.selection();
    void action.run(async () => {
      try { return await useConnect.getState().requestDeletionCode(); }
      catch (error) { haptic.error(); throw error; }
    }, (id) => { setCodeChosen(true); setRequestId(id); setCode(''); });
  };
  // A folha nativa desmontada ainda aberta fica presa na tela: ela fecha antes de a conta sair e a tela trocar.
  const closeFirst = () => closed.current ? Promise.resolve() : new Promise<void>((resolve) => {
    const ceiling = setTimeout(resolve, 5000);
    dismissed.current = () => { clearTimeout(ceiling); resolve(); };
    setOpen(false);
  });
  const onDismiss = () => { closed.current = true; dismissed.current?.(); onClose(); };
  const submit = () => {
    if (!ready) return;
    void action.run(async () => {
      let result;
      try {
        const { deleteAccount, deleteAccountWithApple } = useConnect.getState();
        result = await (byApple ? deleteAccountWithApple(closeFirst) : deleteAccount(byCode ? { requestId, code: code.trim() } : password, closeFirst));
      }
      catch (error) { haptic.error(); throw error; }
      if (result === 'deleted') haptic.success();
    }, () => {});
  };
  return <MachineSheet title={m.connect_delete_account()} onClose={onDismiss} onCloseTap={() => setOpen(false)} open={open}>
    <View style={machineStyles.content}>
      <InfoNotice text={m.connect_delete_account_body({ name })} />
      {byCode || byApple ? null : <Field label={m.connect_delete_account_password()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
        textContentType="password" autoComplete="current-password" returnKeyType="go" onSubmitEditing={submit} />}
      {elsewhere ? <Notice text={m.connect_delete_account_on_iphone()} /> : null}
      {requestId ? <>
        <MachineHelp>{m.login_code_sent({ email: name })}</MachineHelp>
        <Field label={m.connect_email_code()} value={code} onChangeText={setCode} editable={!action.busy} keyboardType="number-pad"
          textContentType="oneTimeCode" autoComplete="one-time-code" maxLength={6} returnKeyType="go" onSubmitEditing={submit} />
      </> : null}
      <Notice text={action.error} error />
      {elsewhere ? null : <View style={machineStyles.actions}>
        {byCode || (hasPassword === undefined && canUseCode) ? <Pill label={requestId ? m.connect_email_resend() : m.connect_reset_send()} disabled={action.busy} onPress={sendCode} /> : null}
        {byCode && !requestId ? null : <Pill danger label={action.busy ? m.mobile_machines_busy() : byApple ? m.connect_delete_account_apple() : m.connect_delete_account_confirm()} disabled={!ready} onPress={submit} />}
      </View>}
    </View>
  </MachineSheet>;
}

function EmailSheet({ onClose, onConfirmed }: { onClose: () => void; onConfirmed: () => void }) {
  const name = useConnect((s) => s.account?.name ?? '');
  const title = useConnect((s) => (s.email?.email ? m.connect_email_change() : m.connect_email_add()));
  const withPassword = useConnect((s) => s.settings?.has_password !== false);
  // O e-mail digitado volta com a folha, por conta; a senha não.
  const k = useKeptPage('connect-email', name);
  const [email, setEmail] = useKept(k('email'), '');
  const [password, setPassword] = useState('');
  // Para onde o código foi: a etapa seguinte e o reenviar usam este, não o campo.
  const [sentTo, setSentTo] = useState('');
  const action = useMachineAction();
  const ready = !action.busy && looksLikeEmail(email) && (!withPassword || !!password);
  const submit = () => {
    if (!ready) return;
    void action.run(async () => {
      const { changeEmail, addEmailWithApple } = useConnect.getState();
      try {
        if (withPassword) await changeEmail(name, password, email);
        else if (!await addEmailWithApple(email)) return false;
      } catch (error) { haptic.error(); throw error; }
      haptic.success();
      return true;
    }, (sent) => { if (sent) setSentTo(email.trim()); });
  };
  return <MachineSheet title={title} onClose={onClose}>
    <View style={machineStyles.content}>
      {sentTo ? <EmailCodeStep name={name} email={sentTo} password={withPassword ? password : null} onDone={() => { keptClear(k('')); onConfirmed(); }} onLater={onClose} /> : <>
        <Field label={m.connect_email()} value={email} onChangeText={setEmail} editable={!action.busy} keyboardType="email-address"
          textContentType="emailAddress" autoComplete="email" returnKeyType={withPassword ? 'next' : 'go'} onSubmitEditing={withPassword ? undefined : submit} />
        {withPassword ? <Field label={m.connect_email_current_password()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
          textContentType="password" autoComplete="current-password" returnKeyType="go" onSubmitEditing={submit} /> : null}
        <Notice text={action.error} error />
        <View style={machineStyles.actions}>
          <Pill label={action.busy ? m.mobile_machines_busy() : title} disabled={!ready} onPress={submit} />
        </View>
      </>}
    </View>
  </MachineSheet>;
}

function PasswordSheet({ onClose }: { onClose: () => void }) {
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const action = useMachineAction();
  const ready = !action.busy && !!current && !!next;
  const submit = () => {
    if (!ready) return;
    // Os campos só esvaziam quando a troca deu certo: senha atual errada se corrige sem redigitar as duas.
    void action.run(async () => {
      try { await useConnect.getState().changePassword(current, next); }
      catch (error) { haptic.error(); throw error; }
      haptic.success();
    }, () => { setCurrent(''); setNext(''); }, m.connect_password_changed());
  };
  return <MachineSheet title={m.connect_password_title()} onClose={onClose}>
    <View style={machineStyles.content}>
      <Field label={m.connect_password_current()} value={current} onChangeText={setCurrent} editable={!action.busy} secureTextEntry
        textContentType="password" autoComplete="current-password" returnKeyType="next" />
      <Field label={m.connect_password_new()} value={next} onChangeText={setNext} editable={!action.busy} secureTextEntry
        textContentType="newPassword" autoComplete="new-password" returnKeyType="go" onSubmitEditing={submit} />
      <InfoNotice text={m.connect_password_help()} />
      <Notice text={action.error} error /><Notice text={action.message} />
      <View style={machineStyles.actions}>
        <Pill label={action.busy ? m.mobile_machines_busy() : m.connect_password_title()} disabled={!ready} onPress={submit} />
      </View>
    </View>
  </MachineSheet>;
}

const styles = StyleSheet.create((theme) => ({
  header: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[4], borderRadius: theme.base.radius.md, borderWidth: 1 },
  headerText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  headerTitle: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  headerSub: { fontSize: theme.base.text.sm },
  menu: { gap: theme.base.space[4], paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  linkFlash: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0 },
  linkAction: { ...theme.type.control },
  waiting: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4] },
  waitingText: { flex: 1, minWidth: 0 },
  release: { gap: theme.base.space[3] },
  install: { gap: theme.base.space[4], padding: theme.base.space[4], borderRadius: theme.base.radius.lg, borderWidth: 1 },
  installTitle: { ...theme.type.title },
  installText: { fontSize: theme.base.text.sm, lineHeight: 21 },
  installCode: { ...theme.type.title, fontFamily: theme.type.mono.fontFamily, letterSpacing: 2 },
  installWait: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  releaseTitle: { ...theme.type.heading },
  releaseBox: { gap: theme.base.space[1.5], padding: theme.base.space[4], borderRadius: theme.base.radius.md, borderWidth: 1 },
  releaseHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  releaseStrong: { ...theme.type.control },
  releaseText: { ...theme.type.meta },
  releaseHint: { ...theme.type.meta, textAlign: 'center' },
  code: { ...theme.type.title, fontFamily: theme.type.mono.fontFamily, letterSpacing: 4, textAlign: 'center' },
}));
