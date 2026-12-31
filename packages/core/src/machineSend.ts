// O que a principal tem e falta numa máquina, e o envio só para ela. O nativo repete a regra em `desktop-native/src/api/machine_send.rs`;
// os casos dos dois moram em `machineSend.fixtures.json`.
import { applyConfigSyncForServer, getConfigSyncBundleForServer, getConfigSyncManifestForServer } from './api';
import { CONFIG_SYNC_ITEMS, configSyncItemLabel, configSyncWarningText, diffManifests, type ConfigSyncItem } from './configSync';
import { joinList } from './format';
import {
  differenceCount, differenceGroup, mainMachineDetailText, mainMachineEntryName, mainMachineProgress, mainMachineRequest, mainMachineRequestError, mainMachineTapText, newDecisionBatch,
  type MainChoice, type MainMachineReads, type MainMachineView,
} from './mainMachine';
import * as m from './paraglide/messages';
import type { Server } from './servers';

/** Não andam sozinhos nem viram diferença: vão pelo pacote, só com o toque. */
export const SEND_EXTRAS = ['claude_accounts', 'hangar_appearance'] as const satisfies readonly ConfigSyncItem[];
export type SendExtra = (typeof SEND_EXTRAS)[number];
const isExtra = (item: string): item is SendExtra => (SEND_EXTRAS as readonly string[]).includes(item);

export type SendState = 'idle' | 'sending' | 'failed' | 'done';
export type SendKind = 'new' | 'changed' | 'gone';
export interface SendEntry {
  entry: string;
  name: string;
  about: string;
  kind: SendKind;
  state: SendState;
  /** Por que não entrou. */
  reason: string;
  detail: string;
}
export interface SendRow { item: ConfigSyncItem; name: string; text: string; state: SendState; entries: SendEntry[] }

export interface MachineSendView {
  /** `blocked`: não dá para enviar agora, e `reason` diz por quê. */
  state: 'main' | 'apart' | 'comparing' | 'blocked' | 'ready';
  reason: string;
  main: string;
  /** O id dela no app; vazio quando não está na lista. */
  mainServer: string;
  machine: string;
  rows: SendRow[];
  /** Os tipos sem nada a enviar nem a decidir. */
  equal: string[];
  /** O que só existe nela, ou foi apagado na principal: espera em "Falta decidir". */
  decide: number;
  /** Alguma diferença espera: em "Falta decidir" ela também pode ficar como está, ou valer a versão desta máquina. */
  asks: boolean;
  kept: number;
  /** As contas e a aparência não foram comparadas. */
  missed: boolean;
  /** Os sites em que falta o login do Git para algo que falhou. */
  sites: string[];
}

/** O que o app sabe e o servidor não conta. */
export interface SendMemory {
  /** O que foi mandado daqui; `waiting` até o servidor aceitar. */
  sent: Readonly<Record<string, { kind: SendKind; waiting: boolean; failed: string }>>;
  /** `null`: ainda comparando; vazio também quando não deu para comparar. */
  extras: readonly { entry: string; kind: SendKind }[] | null;
  /** Por que não deu para comparar as contas e a aparência: sem isso, não são iguais nem diferentes. */
  extrasError?: string;
}

const KIND: Readonly<Record<string, SendKind>> = { only_main: 'new', changed: 'changed', gone_here: 'gone' };
const LOGIN = 'config_sync_marketplace_login';
const itemOf = (entry: string) => entry.split('/', 1)[0] as ConfigSyncItem;
const FEMININE: readonly ConfigSyncItem[] = ['claude_instructions', 'claude_skills', 'claude_env', 'claude_settings', 'api_keys', 'hangar_prefs', 'claude_accounts', 'hangar_appearance'];

type Words = [() => string, (p: { count: number }) => string];
/** Cada par: masculino e feminino. */
const NEW: [Words, Words] = [[m.main_machine_send_new_m_one, m.main_machine_send_new_m_many], [m.main_machine_send_new_f_one, m.main_machine_send_new_f_many]];
const GONE: [Words, Words] = [[m.main_machine_send_gone_m_one, m.main_machine_send_gone_m_many], [m.main_machine_send_gone_f_one, m.main_machine_send_gone_f_many]];
const SENT: [Words, Words] = [[m.main_machine_send_sent_m_one, m.main_machine_send_sent_m_many], [m.main_machine_send_sent_f_one, m.main_machine_send_sent_f_many]];
const CHANGED: Words = [m.main_machine_send_changed_one, m.main_machine_send_changed_many];
const INSTALLED: Words = [m.main_machine_send_installed_one, m.main_machine_send_installed_many];
const said = ([one, many]: Words, count: number): string[] => (!count ? [] : [count === 1 ? one() : many({ count })]);

function rowText(item: ConfigSyncItem, state: SendState, entries: readonly SendEntry[], login: boolean): string {
  const of = (words: [Words, Words], count: number) => said(words[FEMININE.includes(item) ? 1 : 0], count);
  const count = (kind: SendKind) => entries.filter((one) => one.kind === kind && one.state !== 'done').length;
  if (state === 'sending') return item === 'claude_plugins' ? m.main_machine_send_installing() : m.main_machine_send_sending();
  if (state === 'failed') return login ? m.main_machine_send_no_login() : m.main_machine_send_not_in();
  const text = state === 'done'
    ? (item === 'claude_plugins' ? said(INSTALLED, entries.length) : of(SENT, entries.length))[0]
    : [...of(NEW, count('new')), ...said(CHANGED, count('changed')), ...of(GONE, count('gone'))].join(', ');
  return item === 'claude_accounts' ? m.main_machine_send_without_login({ text }) : text;
}

function entriesOf(view: MainMachineView, memory: SendMemory): (SendEntry & { code: string; site: string })[] {
  const row = (entry: string, kind: SendKind, name: string | undefined, about: string) => {
    const mine = memory.sent[entry];
    const sync = view.syncs.find((one) => one.entry === entry);
    const differs = view.differences.some((one) => one.entry === entry);
    const failed = !!mine?.failed || (!mine?.waiting && sync?.state === 'failed' && differs);
    const state: SendState = mine?.waiting || sync?.state === 'sending' ? 'sending' : failed ? 'failed' : mine && (!differs || sync?.state === 'done') ? 'done' : 'idle';
    const code = failed && !mine?.failed ? sync?.code ?? '' : '';
    return {
      entry, name: isExtra(itemOf(entry)) ? entry.slice(itemOf(entry).length + 1) : mainMachineEntryName(entry, name), about, kind, state, code,
      reason: !failed ? '' : mine?.failed || mainMachineTapText(code), detail: code && sync?.detail ? mainMachineDetailText(sync.code, sync.detail) : '',
      site: code === LOGIN ? sync?.detail ?? '' : '',
    };
  };
  const found = view.differences.flatMap(({ entry, kind, name, about }) => (KIND[kind] ? [row(entry, KIND[kind], name, about ?? '')] : []));
  const extras = (memory.extras ?? []).map(({ entry, kind }) => row(entry, kind, undefined, ''));
  const listed = new Set([...found, ...extras].map(({ entry }) => entry));
  // Já chegou: sai das diferenças e continua na tela, para a pessoa ver que foi.
  const gone = Object.entries(memory.sent).flatMap(([entry, { kind }]) => (listed.has(entry) ? [] : [row(entry, kind, undefined, '')]));
  return [...found, ...extras, ...gone];
}

/** A tela de uma máquina. `server`: o id dela no app. */
export function machineSendView(servers: readonly Server[], reads: MainMachineReads, remembered: MainChoice | null, server: string, memory: SendMemory): MachineSendView | null {
  const progress = mainMachineProgress(servers, reads, remembered, []);
  const mine = progress.machines.find((one) => one.server === server);
  const main = progress.machines.find((one) => one.role === 'main');
  if (!mine || !progress.choice) return null;
  const base: MachineSendView = { state: 'ready', reason: '', main: main?.name ?? progress.choice.main, mainServer: main?.server ?? '', machine: mine.name, rows: [], equal: [], decide: 0, asks: false, kept: 0, missed: !!memory.extrasError, sites: [] };
  if (mine.role !== 'receives') return { ...base, state: mine.role };
  const read = reads[server];
  if (!read) return { ...base, state: 'comparing' };
  const blocked = (reason: string): MachineSendView => ({ ...base, state: 'blocked', reason });
  if (read.state !== 'ok') return blocked(mine.reason);
  if (mine.state === 'unlinked') return blocked(mine.reason);
  const { view } = read;
  const lead = main && reads[main.server];
  if (!view.sends || (lead?.state === 'ok' && !lead.view.sends)) return blocked(m.main_machine_send_old({ machine: view.sends ? base.main : base.machine }));
  if (view.error === 'main_machine_main_offline' || view.error === 'main_machine_main_unreachable') return blocked(mine.reason);
  if (!view.compared || !memory.extras) return { ...base, state: 'comparing' };
  const entries = entriesOf(view, memory);
  const rows = CONFIG_SYNC_ITEMS.flatMap((item): SendRow[] => {
    const own = entries.filter((one) => itemOf(one.entry) === item);
    if (!own.length) return [];
    const has = (state: SendState) => own.some((one) => one.state === state);
    const state = has('sending') ? 'sending' : has('failed') ? 'failed' : has('idle') ? 'idle' : 'done';
    return [{ item, name: configSyncItemLabel(item), state, text: rowText(item, state, own, own.some((one) => one.site)), entries: own.map(({ code: _code, site: _site, ...one }) => one) }];
  });
  const waiting = view.differences.filter(({ kind }) => !KIND[kind]);
  const other = new Set([...rows.map(({ item }) => item), ...waiting.map(({ entry }) => itemOf(entry)), ...view.kept.map(itemOf), ...view.failures.map(({ entry }) => itemOf(entry)), ...(memory.extrasError ? SEND_EXTRAS : [])]);
  return {
    ...base, rows, decide: waiting.length, asks: view.differences.length > 0, kept: view.kept.length, equal: CONFIG_SYNC_ITEMS.filter((item) => !other.has(item)).map(configSyncItemLabel),
    sites: [...new Set(entries.flatMap(({ site }) => (site ? [site] : [])))].sort(),
  };
}

/** Quantos tipos faltam numa máquina, para a lista: só o que o servidor dela já diz. */
export function machineSendCount(reads: MainMachineReads, server: string): number {
  const read = reads[server];
  return read?.state === 'ok' && read.view.sends ? new Set(read.view.differences.filter(({ kind }) => KIND[kind]).map(({ entry }) => itemOf(entry))).size : 0;
}
/** Falta decidir algo que não é só mandar: o que só ela tem, o que a principal apagou ou as duas versões de uma coisa. */
export function machineDecides(reads: MainMachineReads, server: string): boolean {
  const read = reads[server];
  return read?.state === 'ok' && read.view.differences.some(({ kind }) => !read.view.sends || kind === 'changed' || !KIND[kind]);
}
/** A última leitura dela diz que nada difere da principal. */
export function machineEqual(reads: MainMachineReads, server: string): boolean {
  const read = reads[server];
  return read?.state === 'ok' && read.view.compared && !read.view.differences.length;
}
/** Algo ainda chega a esta máquina. */
export function machineReceiving(reads: MainMachineReads, server: string): boolean {
  const read = reads[server];
  return read?.state === 'ok' && read.view.syncs.some(({ state }) => state === 'sending');
}
export const machineSendCountText = (count: number): string => (count === 1 ? m.main_machine_send_count_one() : m.main_machine_send_count_many({ count }));

// ---- O que vai ----

/** O que a pessoa marcou ou desmarcou; o resto vale como vem. */
export type SendPicks = Readonly<Record<string, boolean>>;
/** O apagado lá e a aparência, que é gosto de cada tela, só vão se a pessoa marcar. */
export const sendPicked = ({ entry, kind }: Pick<SendEntry, 'entry' | 'kind'>, picks: SendPicks): boolean => picks[entry] ?? (kind !== 'gone' && itemOf(entry) !== 'hangar_appearance');

/** Dá para marcar e enviar agora. */
export const sendable = ({ state }: Pick<SendEntry, 'state'>): boolean => state === 'idle' || state === 'failed';
/** Conta ou aparência: vai pelo pacote, e não pelo pedido das diferenças. */
export const sendExtra = ({ entry }: Pick<SendEntry, 'entry'>): boolean => isExtra(itemOf(entry));

/** O que o botão envia: o que falta e o que falhou, se marcado. */
export const sendChosen = (view: MachineSendView, picks: SendPicks): SendEntry[] =>
  view.rows.flatMap(({ entries }) => entries.filter((one) => sendable(one) && sendPicked(one, picks)));

export type SendPhase = 'comparing' | 'pending' | 'sending' | 'login' | 'failed' | 'done';
/** `logins`: algum login do Git está indo. */
export function sendPhase(view: MachineSendView, logins: boolean): SendPhase {
  const has = (state: SendState) => view.rows.some((row) => row.state === state);
  return view.state === 'comparing' ? 'comparing' : logins ? 'login' : has('sending') ? 'sending' : has('failed') ? 'failed' : has('idle') ? 'pending' : 'done';
}

export function sendHeadline(view: MachineSendView, phase: SendPhase): { title: string; body: string } {
  const { main, machine, rows, sites, kept, decide, missed } = view;
  switch (phase) {
    case 'comparing': return { title: m.main_machine_send_comparing(), body: m.main_machine_send_comparing_body({ main, machine }) };
    case 'pending': {
      const count = rows.filter((row) => row.state === 'idle').length;
      return { title: count === 1 ? m.main_machine_send_pending_one() : m.main_machine_send_pending_many({ count }), body: decide ? '' : m.main_machine_send_pending_body({ main }) };
    }
    case 'sending': return { title: m.main_machine_send_sending(), body: m.main_machine_send_sending_body() };
    case 'login': return { title: m.main_machine_send_login_going(), body: sites.length ? m.main_machine_send_login_going_body() : '' };
    case 'failed': {
      const failed = rows.flatMap(({ entries }) => entries.filter((one) => one.state === 'failed'));
      const plugin = failed.length === 1 && itemOf(failed[0].entry) === 'claude_plugins';
      return { title: plugin ? m.main_machine_send_plugin_failed() : m.main_machine_decide_partial(),
        body: sites.length ? m.main_machine_send_login_missing({ machine, sites: joinList(sites) }) : m.main_machine_decide_partial_body() };
    }
    case 'done': {
      const accounts = rows.some(({ item, entries }) => item === 'claude_accounts' && entries.some((one) => one.kind === 'new'));
      return { title: decide || kept || missed ? m.main_machine_send_all_sent() : m.main_machine_send_equal({ main }),
        body: accounts ? m.main_machine_send_account_login() : kept ? said([m.main_machine_send_kept_one, m.main_machine_send_kept_many], kept)[0] : '' };
    }
  }
}

/** O que a confirmação diz que vai mudar. */
export function sendConfirmText(view: MachineSendView, chosen: readonly SendEntry[], sites: readonly string[]): string {
  const names = (entries: readonly SendEntry[]): string => {
    const count = (group: ReturnType<typeof differenceGroup>) => entries.filter(({ entry }) => !isExtra(itemOf(entry)) && differenceGroup(itemOf(entry)) === group).length;
    const accounts = entries.filter(({ entry }) => itemOf(entry) === 'claude_accounts').length;
    return joinList([
      ...(['skills', 'plugins', 'agents', 'keys', 'other'] as const).flatMap((group) => (count(group) ? [differenceCount(group, count(group))] : [])),
      ...(accounts ? [accounts === 1 ? m.main_machine_send_account_one() : m.main_machine_send_account_many({ count: accounts })] : []),
      ...(entries.some(({ entry }) => itemOf(entry) === 'hangar_appearance') ? [m.main_machine_send_appearance()] : []),
    ]);
  };
  const enter = chosen.filter(({ kind }) => kind !== 'changed');
  const change = chosen.filter(({ kind }) => kind === 'changed');
  return [
    ...(enter.length ? [m.main_machine_send_enter({ names: names(enter) })] : []),
    ...(change.length ? [m.main_machine_send_change({ names: names(change) })] : []),
    ...(sites.length ? [sendLoginText(view.machine, sites)] : []),
  ].join(' ');
}
export const sendLoginText = (machine: string, sites: readonly string[]): string => m.main_machine_send_login_body({ machine, sites: joinList([...sites]) });

// ---- Pedidos ----

/** As contas e a aparência em que as duas diferem. O que só a máquina tem não conta. */
export async function readSendExtras(main: Server, machine: Server): Promise<NonNullable<SendMemory['extras']>> {
  const [from, to] = await Promise.all([main, machine].map((server) => getConfigSyncManifestForServer(server, SEND_EXTRAS)));
  // Sem aparência guardada lá, não há app de computador para recebê-la.
  const items = SEND_EXTRAS.filter((item) => item !== 'hangar_appearance' || Object.keys(to.items[item]?.hashes ?? {}).length > 0);
  const diffs = diffManifests(from, to, items);
  return items.flatMap((item) => [
    ...(diffs[item]?.added ?? []).map((key) => ({ entry: `${item}/${key}`, kind: 'new' as const })),
    ...(diffs[item]?.changed ?? []).map((key) => ({ entry: `${item}/${key}`, kind: 'changed' as const })),
  ]);
}

const LOST: ReadonlySet<string> = new Set(['config_sync_account_failed', 'config_sync_account_not_hangar', 'config_sync_invalid_entry']);

/** Leva as contas e a aparência escolhidas. Devolve o motivo de cada uma que não foi. */
export async function sendExtras(main: Server, machine: Server, chosen: readonly SendEntry[]): Promise<Record<string, string>> {
  const items = SEND_EXTRAS.filter((item) => chosen.some(({ entry }) => itemOf(entry) === item));
  if (!items.length) return {};
  const keys = Object.fromEntries(items.map((item) => [item, chosen.filter(({ entry }) => itemOf(entry) === item).map(({ entry }) => entry.slice(item.length + 1))]));
  const all = (reason: string, of: readonly SendExtra[] = items) => Object.fromEntries(chosen.filter(({ entry }) => (of as readonly string[]).includes(itemOf(entry))).map(({ entry }) => [entry, reason]));
  try {
    const report = await applyConfigSyncForServer(machine, items, await getConfigSyncBundleForServer(main, items, undefined, keys));
    return Object.assign({}, ...items.map((item) => {
      const result = report.items[item];
      // A conta que não entrou só aparece no aviso: o item termina bem com as outras.
      if (result && result.status !== 'failed') {
        return Object.fromEntries(result.warnings.filter(({ code }) => LOST.has(code)).map((warning) => [`${item}/${warning.params?.account ?? warning.params?.entry}`, configSyncWarningText(warning)]));
      }
      return all(result?.warnings.map(configSyncWarningText).join('\n') || m.main_machine_tap_failed(), [item]);
    })) as Record<string, string>;
  } catch (error) { return all(mainMachineRequestError(error)); }
}

/** Manda o que é da principal só para esta máquina. Vazio: aceito, e o andamento sai no estado dela. */
export async function sendToMachine(machine: Server, reads: MainMachineReads, chosen: readonly SendEntry[]): Promise<string> {
  const read = reads[machine.id];
  if (read?.state !== 'ok') return m.main_machine_err_no_answer();
  const entries = chosen.filter(({ entry }) => !isExtra(itemOf(entry))).map(({ entry }) => {
    const shown = read.view.differences.find((one) => one.entry === entry);
    return { entry, keep: 'main', ...(shown?.version ? { version: shown.version } : { missing: true }), ...(shown?.mainVersion ? { main_version: shown.mainVersion } : {}) };
  });
  if (!entries.length) return '';
  try { await mainMachineRequest(machine, '/differences/send', { method: 'POST', body: JSON.stringify({ entries, ...(read.view.canUndo ? { batch: newDecisionBatch() } : {}) }) }); return ''; }
  catch (error) { return mainMachineRequestError(error); }
}

/** O que ficou como estava volta a esperar a pessoa. Vazio: aceito. */
export async function askKept(machine: Server, reads: MainMachineReads): Promise<string> {
  const read = reads[machine.id];
  if (read?.state !== 'ok') return m.main_machine_err_no_answer();
  try { await mainMachineRequest(machine, '/differences/ask', { method: 'POST', body: JSON.stringify({ entries: read.view.kept }) }); return ''; }
  catch (error) { return mainMachineRequestError(error); }
}

interface GitSite { site: string; ready: boolean }
async function gitSites(server: Server, sites?: readonly string[]): Promise<GitSite[]> {
  const reply = await mainMachineRequest(server, `/git-login${sites ? `?sites=${encodeURIComponent(sites.join(','))}` : ''}`) as { sites?: unknown } | null;
  return (Array.isArray(reply?.sites) ? reply.sites as Partial<GitSite>[] : []).flatMap(({ site, ready }) => (typeof site === 'string' ? [{ site, ready: ready === true }] : []));
}

/** Os sites em que a principal tem login do Git e a máquina não. */
export async function readGitLogins(main: Server, machine: Server): Promise<string[]> {
  const known = (await gitSites(main)).filter(({ ready }) => ready).map(({ site }) => site);
  return known.length ? (await gitSites(machine, known)).filter(({ ready }) => !ready).map(({ site }) => site) : [];
}

/** O Git das duas máquinas pode demorar a responder. */
const LOGIN_MS = 60_000;
/** A máquina busca o login na principal; ele não passa por este app. Vazio: guardado. */
export async function bringGitLogin(machine: Server, site: string): Promise<string> {
  try { await mainMachineRequest(machine, '/git-login', { method: 'POST', body: JSON.stringify({ site }) }, LOGIN_MS); return ''; }
  catch (error) { return mainMachineRequestError(error); }
}
