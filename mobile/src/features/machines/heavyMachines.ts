import { useEffect, useMemo, useState } from 'react';
import { AppState } from 'react-native';
import { create } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import { errorClass, isServerParked, knownMachineId, machineIdOf, machineLabel, ownUpdatableServers, probeServerResponse, readHeavyMachine, registrarDiag, retentarAgora,
  retryAfterMs, saveHeavyRole, type HeavyReading, type HeavyRole, type Server } from '@hangar/core';
import { isDemoServer } from '../../net/demo';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { haptic } from '../../ui/haptics';
import type { IconName } from '../../ui/Icon';
import { serverScope, serversScope } from '../config/keptState';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';

export const HEAVY_READ_MS = 3_000;
/** A que não pode ajudar agora muda pouco. */
export const HEAVY_OUT_READ_MS = 10_000;

export interface HeavyEntry {
  reading?: HeavyReading;
  /** A última leitura se perdeu: `reading` ainda é a anterior, até a próxima confirmar. */
  missed?: boolean;
  /** O nome que a máquina dá a si mesma; vazio quando ela respondeu sem dizer. */
  ident?: string;
  /** Escolha ainda sem resposta da máquina: vale na tela até ela chegar. */
  choosing?: HeavyRole;
  /** A escolha que não gravou. */
  failed?: HeavyRole;
}
type Entries = Readonly<Record<string, HeavyEntry>>;

// Fora da tela: a gravação em curso e a falha dela continuam ali para quem sai e volta.
const useHeavyStore = create<{ entries: Entries }>(() => ({ entries: {} }));
const entryOf = (key: string): HeavyEntry | undefined => useHeavyStore.getState().entries[key];
const patch = (key: string, next: Partial<HeavyEntry>) =>
  useHeavyStore.setState(({ entries }) => ({ entries: { ...entries, [key]: { ...entries[key], ...next } } }));

// A leitura vale só na vez em que saiu: uma escolha, ou a tela coberta no meio, abre outra.
const turns = new Map<string, number>();
const turnOf = (key: string) => turns.get(key) ?? 0;
const nextTurn = (key: string) => { turns.set(key, turnOf(key) + 1); };
const inFlight = new Map<string, Promise<void>>();
// Recomeça a espera da máquina na página aberta, depois de uma leitura pedida fora do ritmo.
let replan: (server: Server) => void = () => {};

export function _resetHeavyForTests(): void {
  turns.clear();
  inFlight.clear();
  replan = () => {};
  useHeavyStore.setState({ entries: {} });
}

const isLost = (reading: HeavyReading) => 'out' in reading && (reading.out === 'offline' || reading.out === 'failed');

async function read(server: Server, key: string): Promise<void> {
  const turn = turnOf(key);
  // Vazio é consulta que não respondeu: vale perguntar de novo.
  const known = knownMachineId(server) || entryOf(key)?.ident || undefined;
  // A espera após falhas pode passar do ritmo da página: a consulta explícita não espera, e a resposta a encerra.
  // A parada (`parkServer`) fica de fora: nada automático sai para ela.
  const parked = isServerParked(server.id);
  if (!parked && retryAfterMs(server.id) > 0) await probeServerResponse(server, '/api/peers/identificador').catch(() => undefined);
  const [reading, ident] = await Promise.all([readHeavyMachine(server), known ?? (parked ? null : machineIdOf(server))]);
  if (turn !== turnOf(key)) return;
  const entry = entryOf(key);
  const lost = isLost(reading);
  if (lost && entry?.reading && !isLost(entry.reading) && !entry.missed) { patch(key, { missed: true }); return; }
  const failed = entry?.failed;
  patch(key, {
    reading,
    missed: false,
    ident: ident ?? (lost ? undefined : ''),
    // O pedido chegou e só a resposta se perdeu: não há falha a mostrar.
    failed: 'machine' in reading && reading.machine.role === failed ? undefined : failed,
  });
}

/** Lê a máquina agora. Nunca há duas leituras dela ao mesmo tempo: a que já saiu termina antes. */
export async function refreshHeavy(server: Server): Promise<void> {
  const key = serverScope(server);
  await inFlight.get(key);
  let running = inFlight.get(key);
  if (!running) {
    running = read(server, key).finally(() => { inFlight.delete(key); });
    inFlight.set(key, running);
  }
  await running;
}

/** A pessoa pediu: não espera o prazo da última falha. */
export async function retryHeavy(server: Server): Promise<void> {
  retentarAgora(server.id);
  await refreshHeavy(server);
  replan(server);
}

/** A escolha vale na hora e volta à anterior se a máquina não a gravar. */
export async function chooseHeavyRole(server: Server, role: HeavyRole): Promise<void> {
  const key = serverScope(server);
  const entry = entryOf(key);
  if (!entry?.reading || !('machine' in entry.reading) || entry.choosing !== undefined) return;
  if (entry.reading.machine.role === role) { patch(key, { failed: undefined }); return; }
  nextTurn(key);
  patch(key, { choosing: role, failed: undefined });
  // A pessoa pediu: a espera de uma falha anterior recusaria a gravação sem ela sair daqui.
  retentarAgora(server.id);
  try {
    const reading = await saveHeavyRole(server, role);
    patch(key, { reading, missed: false, choosing: undefined });
  } catch (error) {
    registrarDiag({ evento: 'heavy_commands.save_failed', nivel: 'aviso', operacao: server.id,
      codigo: error instanceof Error ? error.name : 'erro', classe: errorClass(error) });
    patch(key, { choosing: undefined, failed: role });
    haptic.error();
  } finally {
    // A que saiu durante a gravação pode trazer a escolha velha.
    nextTurn(key);
  }
}

/** Depois de uma leitura perdida, a confirmação sai logo. */
function paceOf(key: string): number {
  const entry = entryOf(key);
  return entry?.reading && 'out' in entry.reading && !entry.missed ? HEAVY_OUT_READ_MS : HEAVY_READ_MS;
}

/** Relê cada máquina no próprio ritmo: a que demora não segura as outras. */
function follow(ids: readonly string[]): () => void {
  let stopped = false;
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  const plan = (server: Server) => {
    if (stopped) return;
    clearTimeout(timers.get(server.id));
    timers.set(server.id, setTimeout(() => { void loop(server.id); }, paceOf(serverScope(server))));
  };
  const loop = async (id: string) => {
    const server = useServers.getState().servers.find((one) => one.id === id);
    if (!server) return;
    await refreshHeavy(server);
    plan(server);
  };
  replan = plan;
  for (const id of ids) void loop(id);
  return () => { stopped = true; timers.forEach((timer) => clearTimeout(timer)); };
}

const identOf = (server: Server, entries: Entries) => knownMachineId(server) || entries[serverScope(server)]?.ident || '';

/** O endereço que a linha mostra: a gravação em curso ou a falha dela não some quando o outro volta a responder. */
function rankOf(entry: HeavyEntry | undefined): number {
  if (!entry?.reading) return 3;
  if ('machine' in entry.reading) return entry.choosing !== undefined || entry.failed !== undefined ? 0 : 1;
  return isLost(entry.reading) ? 4 : 2;
}

/** As máquinas, uma vez cada: a mesma pode estar cadastrada por dois endereços. `first` dá o nome e o lugar; `server` é o
 *  endereço mostrado, que responde quando o primeiro está fora do ar. */
function mergeAddresses(servers: readonly Server[], entries: Entries): { first: Server; server: Server }[] {
  const groups: { marks: Set<string>; list: Server[] }[] = [];
  for (const server of servers) {
    const marks = [server.baseUrl.replace(/\/+$/, ''), identOf(server, entries)].filter(Boolean);
    const group = groups.find((one) => marks.some((mark) => one.marks.has(mark)));
    if (group) { group.list.push(server); marks.forEach((mark) => group.marks.add(mark)); }
    else groups.push({ marks: new Set(marks), list: [server] });
  }
  const rank = (server: Server) => rankOf(entries[serverScope(server)]);
  return groups.map(({ list }) => ({ first: list[0], server: list.reduce((best, one) => (rank(one) < rank(best) ? one : best)) }));
}

/** `id`: o do primeiro endereço, que não muda quando a linha passa a mostrar o outro. */
export interface HeavyRow { id: string; server: Server; name: string; icon: IconName; entry: HeavyEntry }

/** As linhas da tela, relidas enquanto `watching` e com o app aberto, e o nome de quem pediu cada comando. */
export function useHeavyMachines(watching: boolean): { rows: HeavyRow[]; nameOf: (ident: string) => string } {
  const servers = useServers((s) => s.servers);
  const own = useMemo(() => ownServers(servers), [servers]);
  const entries = useHeavyStore((s) => s.entries);
  // Todos os endereços são lidos; a repetida só se junta na linha.
  const list = useMemo(() => ownUpdatableServers(own).filter((server) => !isDemoServer(server)), [own]);
  const merged = useMemo(() => mergeAddresses(list, entries), [list, entries]);
  const tags = useSessions(useShallow((s) => own.map((server) => s.tags?.[server.id] ?? null)));
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  const on = watching && active;
  const scope = serversScope(list);
  useEffect(() => (on ? follow(list.map((server) => server.id)) : undefined), [on, scope]);
  // Cortada pelo segundo plano, a leitura voltaria como "não respondeu".
  useEffect(() => (on ? () => inFlight.forEach((_, key) => nextTurn(key)) : undefined), [on]);
  const tagsOf = (server: Server) => tags[own.indexOf(server)] ?? null;
  return {
    rows: merged.map(({ first, server }) => {
      const tag = tagsOf(first) ?? tagsOf(server);
      const machine = tag?.machine;
      return { id: first.id, server, name: machineLabel(first, tag), icon: machine ? MACHINE_ICON_NAME[machine.icon] : 'Monitor', entry: entries[serverScope(server)] ?? {} };
    }),
    nameOf: (ident) => {
      const server = own.find((one) => identOf(one, entries) === ident);
      return server ? machineLabel(server, tagsOf(server)) : ident;
    },
  };
}
