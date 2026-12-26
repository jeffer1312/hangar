import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Alert, AppState, Text, View } from 'react-native';
import Constants from 'expo-constants';
import { useFocusEffect, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AccountDevice, ConnectMachine, Server } from '@hangar/core';
import { CheckRow } from '../config/CheckRow';
import { keptClear, useKept, useKeptPage } from '../config/keptState';
import { InfoNotice } from '../config/InfoNotice';
import { Pill } from '../config/PageHeader';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Field, MachineSheet, Notice, styles as machineStyles, useMachineAction } from '../machines/parts';
import { ownServers, useServers } from '../../stores/servers';
import { prefs } from '../../stores/prefs';
import { accessRequests, accountPhones, deviceLegend, looksLikeEmail, machineLegend, missingMachines, needsEntry, readInstallCode, requestLegend,
  sameMachine, testGroup, useConnect } from './connectStore';
import { legendProps } from './ConnectLegend';
import { EmailCodeStep } from './EmailCodeStep';
import { ConnectMark } from './ConnectHero';
import { ComputerDetail } from './ComputerDetail';
import { TourAnchor } from '../tour/TourAnchor';
import { TutorialLink } from '../tutorials/TutorialLink';
import { LoginSubmit } from '../login/LoginFields';
import { shareInstall } from '../demo/installLink';
import { openDemo } from '../demo/openDemo';
import { isDemoServer } from '../../net/demo';
import { DemoButton, Step } from '../demo/parts';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';

const DEVICES_REFRESH_MS = 10_000;
const EMAIL_BANNER_KEY = 'cp_connect_email_banner_v1:';
// O aviso adiado volta depois deste prazo: a conta sem e-mail não recupera a senha.
const EMAIL_BANNER_SNOOZE_MS = 7 * 24 * 60 * 60_000;

function confirm(title: string, body: string, label: string, onYes: () => void, destructive = false) {
  Alert.alert(title, body, [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: label, style: destructive ? 'destructive' : 'default', onPress: onYes },
  ]);
}

/** Conta lida e sem computador: sem ele ninguém libera este celular, então a tela mostra como instalar. */
const needsComputer = (s: ReturnType<typeof useConnect.getState>) => s.machines?.length === 0
  && (s.device?.status === 'pending' || s.device?.status === 'approved');

export function ConnectMachines({ onDone }: { onDone: () => void }) {
  const c = useSettingsColors();
  const machines = useConnect((s) => s.machines);
  const error = useConnect((s) => s.machinesError);
  const loading = useConnect((s) => s.loadingMachines);
  const entries = useConnect((s) => s.entries);
  const servers = useServers((s) => s.servers);
  const enabled = useMemo(() => ownServers(servers).filter((s) => !s.disabled), [servers]);
  const status = useConnect((s) => s.device?.status);
  // Pendente ou sem acesso, o serviço recusa o bilhete: entrar fica para depois da liberação.
  const blocked = status === 'pending' || status === 'revoked';
  const mounted = useRef(true);
  const refresh = () => {
    void useConnect.getState().refreshMachines();
    void useConnect.getState().refreshDevices();
    void useConnect.getState().refreshEmail();
  };
  useEffect(() => {
    mounted.current = true;
    refresh();
    return () => { mounted.current = false; };
  }, []);
  // A liberação deste aparelho e o pedido de outro chegam enquanto a pessoa olha esta tela: fora dela, ou com o app no
  // fundo, não consulta.
  // O relógio refaz as legendas ("há 5 min") mesmo quando nenhuma lista muda.
  const [, setClock] = useState(0);
  useFocusEffect(useCallback(() => {
    const timer = setInterval(() => {
      if (AppState.currentState !== 'active') return;
      void useConnect.getState().refreshDevices();
      // Sem computador na conta, é ele que a pessoa espera: a tela muda sozinha quando ele entra.
      if (useConnect.getState().machines?.length === 0) void useConnect.getState().refreshMachines();
    }, DEVICES_REFRESH_MS);
    const clock = setInterval(() => { if (AppState.currentState === 'active') setClock(Date.now()); }, 60_000);
    return () => { clearInterval(timer); clearInterval(clock); };
  }, []));
  const entered = () => { if (mounted.current) onDone(); };
  const waiting = machines?.filter((machine) => entries[machine.machine_id]?.phase === 'waiting') ?? [];
  const own = ownServers(servers);
  // Computador que entrou pelo QR ou pelo endereço já tem o Hangar: só falta ligar o Connect nele.
  const noComputer = useConnect(needsComputer) && own.every(isDemoServer);
  // Ligada, fora deste aparelho e sem pedido: vem marcada, e a pessoa tira a que não quer. Guardar só as desmarcadas
  // deixa marcada a máquina que liga depois.
  const [unpicked, setUnpicked] = useState<ReadonlySet<string>>(() => new Set());
  const choosable = missingMachines(machines, servers).filter((machine) => !entries[machine.machine_id]);
  const picked = choosable.filter((machine) => !unpicked.has(machine.machine_id));
  const toggle = (id: string) => setUnpicked((before) => {
    const next = new Set(before);
    if (!next.delete(id)) next.add(id);
    return next;
  });
  const enterPicked = () => {
    haptic.selection();
    const ids = picked.map((machine) => machine.machine_id);
    void useConnect.getState().enterAll(ids).then((saved) => {
      if (!mounted.current) return;
      const failed = ids.some((id) => useConnect.getState().entries[id]?.phase === 'failed');
      if (failed) haptic.error();
      // Entrou em todas as escolhidas: segue para o app. Alguma falhou: fica, e a linha dela diz o motivo.
      if (saved.length && !failed) { haptic.success(); onDone(); }
      else refresh();
    });
  };
  const enterLabel = picked.length === 1 ? m.login_guest_enter_one() : m.login_guest_enter_many({ n: String(picked.length) });
  const account = useConnect((s) => s.account?.name ?? '');
  const [editingEmail, setEditingEmail] = useState(false);
  const [emailSaved, setEmailSaved] = useState('');
  const editEmail = () => { haptic.selection(); setEmailSaved(''); setEditingEmail(true); };
  const banner = useEmailBanner();
  // Pelo id: a lista relida troca os objetos, e o computador que saiu da conta fecha o detalhe sozinho.
  const [detail, setDetail] = useState<string | null>(null);
  const opened = detail ? machines?.find((machine) => machine.machine_id === detail) : undefined;
  useEffect(() => { if (detail && machines && !opened) setDetail(null); }, [detail, machines, opened]);
  return <>
    <View style={[styles.header, { borderColor: c.border }]}>
      <ConnectMark size={40} />
      <View style={styles.headerText}>
        <Text accessibilityRole="header" style={[styles.headerTitle, { color: c.text }]}>{m.connect_title()}</Text>
        <Text style={[styles.headerSub, { color: c.muted }]}>{m.connect_signed_in_as({ name: account })}</Text>
      </View>
    </View>
    {/* O pedido esperando vem antes de tudo: quem pediu está com o celular na mão agora. */}
    {status === 'approved' ? <AccessRequests /> : null}
    {noComputer ? <InstallFirst account={account} /> : <DeviceState />}
    {banner.shown ? <EmailBanner onAdd={editEmail} onLater={banner.later} /> : null}
    {/* Máquina sem a versão nova ainda pede a aprovação nela mesma. */}
    {waiting.map((machine) => <View key={machine.machine_id} style={styles.waiting}>
      <ActivityIndicator color={c.accent} />
      <View style={styles.waitingText}><Notice text={m.connect_waiting_notice({ name: machine.name })} /></View>
    </View>)}
    {status === 'approved' ? <AccountPhones /> : null}
    {noComputer ? null : <SectionCard icon="Laptop" title={m.connect_account_computers_title()} subtitle={m.connect_computers_hint()} count={machines
      ? m.connect_computers_count({ n: machines.length, online: machines.filter((machine) => machine.online).length }) : undefined}>
      {machines === null && !error ? <MachineRow title={loading ? m.mobile_machines_busy() : m.comum_carregando()} /> : null}
      {machines?.length === 0 ? <>
        <MachineRow title={m.connect_machines_empty()} />
        <TutorialLink topic="tutorial-connect" />
      </> : null}
      {machines?.map((machine) => {
        const id = machine.machine_id;
        // O toque marca para entrar; as opções, como Remover da conta, ficam no toque longo.
        if (choosable.includes(machine)) {
          return <CheckRow key={id} title={machine.name} {...legendProps(machineLegend(machine, false))} checked={!unpicked.has(id)}
            disabled={blocked} onToggle={() => toggle(id)} onLongPress={() => setDetail(id)} longPressLabel={m.connect_computer_more({ name: machine.name })} />;
        }
        if (!machine.online && !entries[id] && !own.some((server) => sameMachine(server, machine))) {
          return <MachineRow key={id} title={machine.name} {...legendProps(machineLegend(machine, false))} onPress={() => setDetail(id)} />;
        }
        return <MachineItem key={id} machine={machine} onOpen={() => setDetail(id)} />;
      })}
    </SectionCard>}
    {choosable.length > 0 && !blocked ? <LoginSubmit label={enterLabel} blocked={!picked.length} onPress={enterPicked} /> : null}
    <Notice text={error} error />
    {/* Puxar para atualizar não se vê: o erro traz o caminho à mostra. */}
    {error ? <MachineGroup>
      <MachineRow title={m.mobile_machines_retry()} action disabled={loading} onPress={() => { void useConnect.getState().refreshMachines(); }} />
    </MachineGroup> : null}
    {machines?.length ? <MachineHelp>{choosable.length ? m.connect_computers_tip_checks() : m.connect_computers_tip()}</MachineHelp> : null}
    <ConnectRecovery servers={enabled} />
    <MachineHelp>{`${m.connect_footer_password()} ${m.connect_footer_dbip()}`}</MachineHelp>
    <AccountRows onEmail={editEmail} bannerShown={banner.shown} />
    <Notice text={emailSaved} />
    {editingEmail ? <EmailSheet onClose={() => setEditingEmail(false)}
      onConfirmed={() => { setEditingEmail(false); setEmailSaved(m.connect_email_confirmed()); }} /> : null}
    {opened ? <ComputerSheet key={opened.machine_id} machine={opened} blocked={blocked} onEntered={entered} onDone={onDone}
      onClose={() => setDetail(null)} /> : null}
  </>;
}

/** Conta sem e-mail não recupera a senha: o aviso pode ser adiado por uma semana, por conta. Com um pendente, a linha da conta já diz. */
function useEmailBanner() {
  const name = useConnect((s) => s.account?.name ?? '');
  const missing = useConnect((s) => !!s.email && !s.email.email && !s.email.pending);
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
  if (status === 'revoked') return <>
    <Notice text={m.connect_device_revoked_notice()} error />
    <MachineGroup><MachineRow title={m.connect_device_request_again()} action onPress={tap(() => useConnect.getState().requestDeviceAgain())} /></MachineGroup>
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
function InstallFirst({ account }: { account: string }) {
  const router = useRouter();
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
      <Step n={3} title={m.connect_step_sign_in({ name: account })} text={m.connect_step_sign_in_body()} />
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

/** Linha de um computador da conta: diz o estado, e o toque abre o detalhe com as ações dele. */
function MachineItem({ machine, onOpen }: { machine: ConnectMachine; onOpen: () => void }) {
  const entry = useConnect((s) => s.entries[machine.machine_id]);
  const server = useServers((s) => ownServers(s.servers).find((candidate) => sameMachine(candidate, machine)));
  const refused = server?.disabled ? m.connect_refused_help() : undefined;
  const row = { title: machine.name, ...legendProps(machineLegend(machine, !!server && !refused)) };
  if (entry?.phase === 'asking') return <MachineRow {...row} value={m.mobile_machines_busy()} />;
  if (entry?.phase === 'waiting') return <MachineRow {...row} value={m.connect_waiting()} />;
  if (!machine.online) return <MachineRow {...row} description={entry?.error ?? refused} onPress={onOpen} />;
  if (entry?.phase === 'failed') return <MachineRow {...row} description={entry.error} value={m.mobile_machines_retry()} onPress={onOpen} />;
  if (refused) return <MachineRow {...row} description={refused} value={m.connect_reenter()} onPress={onOpen} />;
  return <MachineRow {...row} value={server ? undefined : m.login_entrar()} onPress={onOpen} />;
}

/** Detalhe de um computador: estado, a ação que cabe agora e Remover da conta. */
function ComputerSheet({ machine, blocked, onEntered, onDone, onClose }: {
  machine: ConnectMachine; blocked: boolean; onEntered: () => void; onDone: () => void; onClose: () => void;
}) {
  const entry = useConnect((s) => s.entries[machine.machine_id]);
  const server = useServers((s) => ownServers(s.servers).find((candidate) => sameMachine(candidate, machine)));
  const remove = useMachineAction();
  const entering = entry?.phase === 'asking' || entry?.phase === 'waiting';
  const enter = () => {
    haptic.selection();
    // A espera aparece na linha da lista: o detalhe fecha para ela ficar à vista.
    onClose();
    void useConnect.getState().enter(machine).then((saved) => {
      if (saved) { haptic.success(); onEntered(); }
      else if (useConnect.getState().entries[machine.machine_id]?.phase === 'failed') haptic.error();
    });
  };
  const askRemove = () => confirm(m.connect_computer_remove_title({ name: machine.name }), m.connect_computer_remove_body(),
    m.connect_computer_remove(), () => {
      void remove.run(async () => {
        try { await useConnect.getState().removeMachine(machine); }
        catch (error) { haptic.error(); throw error; }
        haptic.success();
      }, onClose);
    }, true);
  const refused = !!server?.disabled;
  const canEnter = machine.online && !blocked && !entering && !remove.busy;
  let next: { title: string; description?: string } | null = null;
  if (entry?.phase === 'failed') next = { title: m.mobile_machines_retry(), description: entry.error };
  else if (refused) next = { title: m.connect_reenter(), description: m.connect_refused_help() };
  else if (!server && machine.online) next = { title: m.connect_computer_add() };
  return <MachineSheet title={machine.name} onClose={onClose}>
    <ComputerDetail online={machine.online} inApp={!!server && !refused} next={next} busy={remove.busy} canEnter={canEnter}
      removeDisabled={blocked || entering || remove.busy} onOpen={() => { onClose(); onDone(); }} onEnter={enter} onRemove={askRemove} />
    <Notice text={remove.error} error />
  </MachineSheet>;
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

function AccountRows({ onEmail, bannerShown }: { onEmail: () => void; bannerShown: boolean }) {
  const name = useConnect((s) => s.account?.name);
  const email = useConnect((s) => s.email);
  const emailError = useConnect((s) => s.emailError);
  const emailSupported = useConnect((s) => s.emailSupported);
  const [changing, setChanging] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const action = useMachineAction();
  const endSessions = () => confirm(m.connect_end_sessions(), m.connect_end_sessions_body(), m.connect_end_sessions(),
    () => { void action.run(() => useConnect.getState().endSessions(), () => {}); }, true);
  return <>
    <MachineGroup>
      <MachineRow title={m.connect_account()} value={name} />
      {emailSupported ? <>
        <MachineRow title={m.connect_email()} value={email ? email.email ?? undefined : emailError ? undefined : m.comum_carregando()}
          description={email?.pending ? m.connect_email_pending({ email: email.pending }) : undefined} />
        {/* O aviso no topo já traz "Cadastrar e-mail": a linha não repete o botão. */}
        {bannerShown ? null : <TourAnchor id="connect-email">
          <MachineRow title={email?.email ? m.connect_email_change() : m.connect_email_add()} disabled={action.busy} onPress={onEmail} />
        </TourAnchor>}
      </> : null}
      <MachineRow title={m.connect_password_title()} disabled={action.busy} onPress={() => setChanging(true)} />
      <MachineRow title={m.connect_sign_out()} action disabled={action.busy} onPress={() => { void action.run(() => useConnect.getState().signOut(), () => {}); }} />
      <MachineRow title={m.connect_end_sessions()} danger action disabled={action.busy} onPress={endSessions} />
      <TourAnchor id="connect-delete-account">
        <MachineRow title={m.connect_delete_account()} danger action disabled={action.busy} onPress={() => setDeleting(true)} />
      </TourAnchor>
    </MachineGroup>
    <MachineHelp>{m.connect_sign_out_help()}</MachineHelp>
    <Notice text={emailError} error />
    <Notice text={action.error} error />
    {changing ? <PasswordSheet onClose={() => setChanging(false)} /> : null}
    {deleting ? <DeleteAccountSheet onClose={() => setDeleting(false)} /> : null}
  </>;
}

function DeleteAccountSheet({ onClose }: { onClose: () => void }) {
  const name = useConnect((s) => s.account?.name ?? '');
  const [password, setPassword] = useState('');
  const [open, setOpen] = useState(true);
  const dismissed = useRef<(() => void) | null>(null);
  // Já fechada (arrastada durante o pedido) não volta a avisar: a saída da conta não espera por ela.
  const closed = useRef(false);
  useEffect(() => () => { closed.current = true; }, []);
  const action = useMachineAction();
  const ready = !action.busy && !!password;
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
      try { result = await useConnect.getState().deleteAccount(password, closeFirst); }
      catch (error) { haptic.error(); throw error; }
      if (result === 'deleted') haptic.success();
    }, () => {});
  };
  return <MachineSheet title={m.connect_delete_account()} onClose={onDismiss} onCloseTap={() => setOpen(false)} open={open}>
    <View style={machineStyles.content}>
      <InfoNotice text={m.connect_delete_account_body({ name })} />
      <Field label={m.connect_delete_account_password()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
        textContentType="password" autoComplete="current-password" returnKeyType="go" onSubmitEditing={submit} />
      <Notice text={action.error} error />
      <View style={machineStyles.actions}>
        <Pill danger label={action.busy ? m.mobile_machines_busy() : m.connect_delete_account_confirm()} disabled={!ready} onPress={submit} />
      </View>
    </View>
  </MachineSheet>;
}

function EmailSheet({ onClose, onConfirmed }: { onClose: () => void; onConfirmed: () => void }) {
  const name = useConnect((s) => s.account?.name ?? '');
  const title = useConnect((s) => (s.email?.email ? m.connect_email_change() : m.connect_email_add()));
  // O e-mail digitado volta com a folha, por conta; a senha não.
  const k = useKeptPage('connect-email', name);
  const [email, setEmail] = useKept(k('email'), '');
  const [password, setPassword] = useState('');
  // Para onde o código foi: a etapa seguinte e o reenviar usam este, não o campo.
  const [sentTo, setSentTo] = useState('');
  const action = useMachineAction();
  const ready = !action.busy && looksLikeEmail(email) && !!password;
  const submit = () => {
    if (!ready) return;
    void action.run(async () => {
      try { await useConnect.getState().changeEmail(name, password, email); }
      catch (error) { haptic.error(); throw error; }
      haptic.success();
    }, () => setSentTo(email.trim()));
  };
  return <MachineSheet title={title} onClose={onClose}>
    <View style={machineStyles.content}>
      {sentTo ? <EmailCodeStep name={name} email={sentTo} password={password} onDone={() => { keptClear(k('')); onConfirmed(); }} onLater={onClose} /> : <>
        <Field label={m.connect_email()} value={email} onChangeText={setEmail} editable={!action.busy} keyboardType="email-address"
          textContentType="emailAddress" autoComplete="email" returnKeyType="next" />
        <Field label={m.connect_email_current_password()} value={password} onChangeText={setPassword} editable={!action.busy} secureTextEntry
          textContentType="password" autoComplete="current-password" returnKeyType="go" onSubmitEditing={submit} />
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
