import { useEffect, useMemo, useState } from 'react';
import { AppState } from 'react-native';
import { create } from 'zustand';
import { useShallow } from 'zustand/react/shallow';
import { errorClass, knownMachineId, machineIdOf, machineLabel, ownUpdatableServers, readHeavyMachine, registrarDiag, retentarAgora, saveHeavyRole,
  type HeavyReading, type HeavyRole, type Server } from '@hangar/core';
import { isDemoServer } from '../../net/demo';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { haptic } from '../../ui/haptics';
import type { IconName } from '../../ui/Icon';
import { serverScope, serversScope } from '../config/keptState';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';

export const HEAVY_READ_MS = 3_000;

export interface HeavyEntry {
  reading?: HeavyReading;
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

export function _resetHeavyForTests(): void {
  turns.clear();
  inFlight.clear();
  useHeavyStore.setState({ entries: {} });
}

async function read(server: Server, key: string): Promise<void> {
  const turn = turnOf(key);
  const known = knownMachineId(server) ?? entryOf(key)?.ident;
  const [reading, ident] = await Promise.all([readHeavyMachine(server), known ?? machineIdOf(server)]);
  if (turn !== turnOf(key)) return;
  const failed = entryOf(key)?.failed;
  patch(key, {
    reading,
    ident: ident ?? ('out' in reading && reading.out === 'offline' ? undefined : ''),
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
export function retryHeavy(server: Server): Promise<void> {
  retentarAgora(server.id);
  return refreshHeavy(server);
}

/** A escolha vale na hora e volta à anterior se a máquina não a gravar. */
export async function chooseHeavyRole(server: Server, role: HeavyRole): Promise<void> {
  const key = serverScope(server);
  const entry = entryOf(key);
  if (!entry?.reading || !('machine' in entry.reading) || entry.choosing !== undefined) return;
  if (entry.reading.machine.role === role) { patch(key, { failed: undefined }); return; }
  nextTurn(key);
  patch(key, { choosing: role, failed: undefined });
  try {
    const reading = await saveHeavyRole(server, role);
    patch(key, { reading, choosing: undefined });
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

/** Relê cada máquina no próprio ritmo: a que demora não segura as outras. */
function follow(ids: readonly string[]): () => void {
  let stopped = false;
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  const loop = async (id: string) => {
    const server = useServers.getState().servers.find((one) => one.id === id);
    if (!server) return;
    await refreshHeavy(server);
    if (!stopped) timers.set(id, setTimeout(() => { void loop(id); }, HEAVY_READ_MS));
  };
  for (const id of ids) void loop(id);
  return () => { stopped = true; timers.forEach((timer) => clearTimeout(timer)); };
}

const identOf = (server: Server, entries: Entries) => knownMachineId(server) || entries[serverScope(server)]?.ident || '';

/** As máquinas do dono, uma vez cada: a mesma pode estar cadastrada por dois endereços. */
export function heavyServers(servers: readonly Server[], entries: Entries): Server[] {
  const seen = new Set<string>();
  return ownUpdatableServers(servers).filter((server) => {
    if (isDemoServer(server)) return false;
    const marks = [server.baseUrl.replace(/\/+$/, ''), identOf(server, entries)].filter(Boolean);
    const repeated = marks.some((mark) => seen.has(mark));
    marks.forEach((mark) => seen.add(mark));
    return !repeated;
  });
}

export interface HeavyRow { server: Server; name: string; icon: IconName; entry: HeavyEntry }

/** As linhas da tela, relidas enquanto `watching` e com o app aberto, e o nome de quem pediu cada comando. */
export function useHeavyMachines(watching: boolean): { rows: HeavyRow[]; nameOf: (ident: string) => string } {
  const servers = useServers((s) => s.servers);
  const own = useMemo(() => ownServers(servers), [servers]);
  const entries = useHeavyStore((s) => s.entries);
  const list = useMemo(() => heavyServers(own, entries), [own, entries]);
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
    rows: list.map((server) => {
      const machine = tagsOf(server)?.machine;
      return { server, name: machineLabel(server, tagsOf(server)), icon: machine ? MACHINE_ICON_NAME[machine.icon] : 'Monitor', entry: entries[serverScope(server)] ?? {} };
    }),
    nameOf: (ident) => {
      const server = own.find((one) => identOf(one, entries) === ident);
      return server ? machineLabel(server, tagsOf(server)) : ident;
    },
  };
}
