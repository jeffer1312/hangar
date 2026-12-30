import { create } from 'zustand';
import {
  askKept, bringGitLogin, machineEqual, machineReceiving, mainMachineProgress, readGitLogins, readSendExtras, sendExtra, sendExtras, sendToMachine, type MainMachineReads, type SendEntry, type SendMemory, type SendPicks, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { readOne, useMainMachine } from './store';

/** O envio para uma máquina: fica aqui para continuar depois de sair da tela. */
export interface SendSlot extends SendMemory {
  picks: SendPicks;
  extrasError: string;
  /** A principal com que as contas, a aparência e os logins foram comparados. */
  comparedWith: string;
  /** O interruptor do login do Git. */
  login: boolean;
  /** Os sites em que só a principal tem login. */
  offered: readonly string[];
  /** Os sites cujo login já foi. */
  brought: readonly string[];
  bringing: boolean;
  loginError: string;
  busy: boolean;
  /** Por que o que ficou como estava não voltou a ser perguntado. */
  keptError: string;
}
const EMPTY: SendSlot = { sent: {}, extras: null, picks: {}, extrasError: '', comparedWith: '', login: false, offered: [], brought: [], bringing: false, loginError: '', busy: false, keptError: '' };

export const useSendSlots = create<Readonly<Record<string, SendSlot>>>(() => ({}));
const slotOf = (id: string): SendSlot => useSendSlots.getState()[id] ?? EMPTY;
export const useSendSlot = (id: string): SendSlot => useSendSlots((s) => s[id] ?? EMPTY);
const patch = (id: string, next: (slot: SendSlot) => Partial<SendSlot>) => useSendSlots.setState((s) => ({ [id]: { ...(s[id] ?? EMPTY), ...next(s[id] ?? EMPTY) } }));

/** A principal e a máquina, enquanto as duas estão na lista do app. */
function pair(id: string): [Server, Server] | null {
  const { servers } = useServers.getState();
  const { reads, remembered } = useMainMachine.getState();
  const lead = mainMachineProgress(servers, reads, remembered, []).machines.find((one) => one.role === 'main')?.server;
  const main = servers.find((one) => one.id === lead);
  const machine = servers.find((one) => one.id === id);
  return main && machine && main !== machine ? [main, machine] : null;
}

/** Algo desta tela ainda anda para a máquina. */
export function useSendMoving(id: string): boolean {
  const server = useMainMachine((s) => machineReceiving(s.reads, id));
  return useSendSlot(id).busy || server;
}

/** Compara as contas, a aparência e os logins. `opening`: a tela acabou de abrir, e o que já terminou sai. */
export async function loadSend(id: string, opening: boolean): Promise<void> {
  if (opening && !slotOf(id).busy && !machineReceiving(useMainMachine.getState().reads, id)) patch(id, () => ({ sent: {}, picks: {}, login: false, brought: [], loginError: '', keptError: '' }));
  // Com um envio andando, quem compara é o fim dele.
  if (slotOf(id).busy) return;
  const both = pair(id);
  // Sem a principal na lista do app, não há de quem comparar isso; o resto a máquina busca sozinha.
  const comparedWith = both?.[0].id ?? '';
  // O que se comparou com a principal de antes não vale para a de agora.
  if (slotOf(id).comparedWith !== comparedWith) patch(id, () => ({ comparedWith, extras: null, offered: [] }));
  if (!both) { patch(id, () => ({ extras: [], extrasError: m.main_machine_send_extras_no_main() })); return; }
  const current = () => pair(id)?.[0].id === comparedWith;
  // Sem saber dos logins, a linha só aparece quando uma falha pedir por ele.
  void readGitLogins(...both).then((offered) => { if (current()) patch(id, () => ({ offered })); }, () => {});
  const read = await readSendExtras(...both).then((extras) => ({ extras, extrasError: '' }), (error: unknown) => ({
    extras: [], extrasError: m.main_machine_send_extras_failed({ reason: error instanceof Error ? error.message : String(error) }),
  }));
  if (!slotOf(id).busy && current()) patch(id, () => read);
}

export const pickEntries = (id: string, entries: readonly string[], on: boolean) =>
  patch(id, ({ picks }) => ({ picks: { ...picks, ...Object.fromEntries(entries.map((entry) => [entry, on])) } }));
export const switchLogin = (id: string, login: boolean) => patch(id, () => ({ login, loginError: '' }));

/** O que a pessoa deixou como estava volta a esperar por ela. */
export async function reviewKept(machine: Server): Promise<void> {
  const keptError = await askKept(machine, useMainMachine.getState().reads);
  if (!keptError) await readOne(machine, true);
  patch(machine.id, () => ({ keptError }));
}

/** O que a pessoa confirmou. `reads`: o que a tela mostrava, para a máquina recusar o que mudou desde então. */
export interface SendOrder { chosen: readonly SendEntry[]; sites: readonly string[]; reads: MainMachineReads }

/** Leva o que foi confirmado. Com `sites`, o login do Git vai antes; sem ele guardado lá, o resto não sai. */
export async function sendNow(id: string, { chosen, sites, reads }: SendOrder): Promise<void> {
  const machine = useServers.getState().servers.find((one) => one.id === id);
  if (!machine || slotOf(id).busy) return;
  // A de quando a pessoa confirmou: o login demora, e a principal pode mudar no meio.
  const main = pair(id)?.[0];
  patch(id, () => ({ busy: true, loginError: '' }));
  try {
    if (sites.length) {
      patch(id, () => ({ bringing: true }));
      const replies = await Promise.all(sites.map(async (site) => ({ site, error: await bringGitLogin(machine, site) })));
      const failed = replies.filter(({ error }) => error);
      const gone = replies.filter(({ error }) => !error).map(({ site }) => site);
      patch(id, ({ brought, offered }) => ({ bringing: false, login: false, brought: [...new Set([...brought, ...gone])], offered: offered.filter((site) => !gone.includes(site)),
        loginError: failed.map(({ site, error }) => `${site}: ${error}`).join('\n') }));
      if (failed.length) return;
    }
    if (!chosen.length) return;
    const mark = (entries: readonly SendEntry[], waiting: boolean, failed: (entry: string) => string) => patch(id, ({ sent }) => ({
      sent: { ...sent, ...Object.fromEntries(entries.map(({ entry, kind }) => [entry, { kind, waiting, failed: failed(entry) }])) } }));
    mark(chosen, true, () => '');
    const extras = chosen.filter(sendExtra);
    if (extras.length) {
      const refused = main ? await sendExtras(main, machine, extras) : Object.fromEntries(extras.map(({ entry }) => [entry, m.main_machine_send_extras_no_main()]));
      mark(extras, false, (entry) => refused[entry] ?? '');
      patch(id, (slot) => ({ extras: slot.extras?.filter(({ entry }) => refused[entry] || !extras.some((one) => one.entry === entry)) ?? null }));
    }
    const rest = chosen.filter((one) => !sendExtra(one));
    if (!rest.length) return;
    const error = await sendToMachine(machine, reads, rest);
    // Lido antes de soltar: sem o envio à vista, a linha voltaria a "falta enviar" por um instante.
    await readOne(machine, true);
    mark(rest, false, () => error);
  } finally {
    patch(id, () => ({ busy: false, bringing: false }));
    const { extras, comparedWith } = slotOf(id);
    if (!extras || comparedWith !== (pair(id)?.[0].id ?? '')) void loadSend(id, false);
  }
}

/** As que acabaram de ficar iguais por aqui, para a lista dizer. */
export const useJustSent = (): ReadonlySet<string> => {
  const slots = useSendSlots();
  const reads = useMainMachine((s) => s.reads);
  return new Set(Object.entries(slots).filter(([id, { sent, busy }]) =>
    !busy && Object.keys(sent).length > 0 && !Object.values(sent).some(({ failed }) => failed) && machineEqual(reads, id)).map(([id]) => id));
};
/** Ao sair da lista: o que terminou não volta a ser dito. */
export const forgetSent = () => useSendSlots.setState((slots) => Object.fromEntries(Object.entries(slots).map(([id, slot]) => [id, slot.busy ? slot : { ...slot, sent: {}, brought: [] }])), true);
