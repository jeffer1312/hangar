// Contas do modo noite no celular, sem tela nem rede: o que cada máquina diz, o que a pessoa marcou e o que vai no pedido.
import { intlLocale, type AggSession, type NightJoined, type NightSession, type NightStart, type NightView } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { isHiddenRow } from '../sessions/sessionSections';

/** `reading` = ainda sem resposta; `old` = servidor sem a rota. Fora do ar ou com erro, a última leitura fica guardada. */
export type NightMachineStatus = 'reading' | 'ok' | 'offline' | 'old' | 'failed';
export interface NightMachine {
  serverId: string; status: NightMachineStatus; view: NightView | null; error: string | null;
  /** Relógio da máquina menos o do aparelho, em segundos. */
  skew: number;
}
export type NightEdits = Record<string, { included?: boolean; canMerge?: boolean }>;
export interface NightRow { name: string; included: boolean; canMerge: boolean }
export interface NightTonight { id: string | null; startedAt: number | null; endsAt: number | null; skew: number; sessions: number }

/** Variação de latência entre leituras não faz a contagem pular. */
const SKEW_NOISE = 2;
export function nextSkew(before: number | null, view: Pick<NightView, 'now'>, nowMs: number): number {
  const skew = view.now - nowMs / 1000;
  return before !== null && Math.abs(before - skew) < SKEW_NOISE ? before : skew;
}

/** Máquina que sumiu com o modo ligado conta como ligada só até a hora de fim dela. */
export function nightOn(machine: NightMachine, nowMs: number): boolean {
  if (!machine.view?.on) return false;
  if (machine.status === 'ok') return true;
  return machine.view.ends_at !== null && machine.view.ends_at > nowMs / 1000 + machine.skew;
}

/** A noite em curso, somadas as máquinas ligadas; `null` com o modo desligado em todas. */
export function nightTonight(machines: readonly NightMachine[], nowMs: number): NightTonight | null {
  const on = machines.filter((machine) => nightOn(machine, nowMs));
  if (!on.length) return null;
  // Quem tem hora de fim fala pela noite: a de estado ilegível só diz que está ligada. A leitura guardada da que caiu
  // não sabe do que mudou depois.
  const timed = on.filter((machine) => machine.view?.ends_at != null);
  const lead = timed.find((machine) => machine.status === 'ok') ?? timed[0] ?? on[0];
  return { id: lead.view!.id, startedAt: lead.view!.started_at, endsAt: lead.view!.ends_at, skew: lead.skew,
    sessions: on.reduce((sum, machine) => sum + machine.view!.sessions.filter((session) => session.included).length, 0) };
}

/** Responde, mas não está na noite em curso: ajuste nenhum vale para ela. */
export const nightLeftOut = (machine: NightMachine, machines: readonly NightMachine[], nowMs: number) =>
  machine.status === 'ok' && !nightOn(machine, nowMs) && nightTonight(machines, nowMs) !== null;

export const nightClosing = (machines: readonly NightMachine[]) => machines.some((machine) => machine.view?.closing === true && machine.status === 'ok');

/** Algum relatório não saiu: o servidor segue tentando, e desligar encerra sem ele. */
export const nightClosingFailed = (machines: readonly NightMachine[]) => machines.some(closingFailed);
const closingFailed = (machine: NightMachine) => machine.status === 'ok' && !!machine.view?.closing && machine.view.closing_failed;

/** A quem o Desligar vai: a que respondeu com erro pode estar ligada sem que se saiba, e a falha dela precisa aparecer. */
export const nightStops = (machines: readonly NightMachine[], nowMs: number) =>
  machines.filter((machine) => nightOn(machine, nowMs) || machine.status === 'failed' || closingFailed(machine));

/** O relatório que abre sozinho na volta: só com o modo desligado em todas e nenhum ainda sendo montado. `opened` são os
 *  que já abriram aqui: a máquina que estava fora do ar volta com a noite por ver, e ela não abre de novo. */
export function reportToOpen(machines: readonly NightMachine[], opened: readonly string[], nowMs: number): string | null {
  if (nightTonight(machines, nowMs) || nightClosing(machines)) return null;
  const unseen = machines.flatMap((machine) => (machine.status === 'ok' && machine.view?.unseen ? [machine.view.unseen] : []));
  return unseen.find((id) => !opened.includes(id)) ?? null;
}

export const nightRowKey = (serverId: string, name: string) => `${serverId}\n${name}`;

const rowOf = (serverId: string, session: NightSession, edits: NightEdits, all: boolean): NightRow => {
  const edit = edits[nightRowKey(serverId, session.name)];
  const included = edit?.included ?? session.included;
  // Fora do modo não há merge a liberar.
  return { name: session.name, included, canMerge: included && (all || (edit?.canMerge ?? session.can_merge)) };
};
/** A escolha de cada sessão; com `all`, toda a que está no modo pode mesclar. */
export const nightRows = (machine: NightMachine, edits: NightEdits, all = false): NightRow[] =>
  machine.status === 'ok' ? (machine.view?.sessions ?? []).map((session) => rowOf(machine.serverId, session, edits, all)) : [];

/** Todas liberadas nesta máquina: pela chave marcada aqui (`wanted`) ou, sem ela, pelo que a máquina diz. A que não conhece
 *  a chave fica de fora: mandar todas pelo nome apagaria a escolha de cada uma, e desligar não a traria de volta. */
export const nightReleases = (machine: NightMachine, wanted: boolean | null) => machine.view?.merge_all != null && (wanted ?? machine.view.merge_all);

/** A chave da tela. A leitura guardada de quem caiu só fala quando ninguém da noite responde. */
export function nightMergeAll(machines: readonly NightMachine[], wanted: boolean | null, nowMs: number): boolean {
  if (wanted !== null) return wanted;
  const on = machines.filter((machine) => nightOn(machine, nowMs));
  const answering = on.filter((machine) => machine.status === 'ok');
  return (answering.length ? answering : on).some((machine) => nightReleases(machine, null));
}

/** A última atividade de cada sessão de `rows`; `null` = a lista (`listed`) não a mostra ou a tem em Ocultas. */
export type NightPlaces = ReadonlyMap<string, number | null>;
export function nightPlaces(rows: readonly AggSession[], listed: readonly AggSession[]): NightPlaces {
  const places = new Map<string, number | null>(rows.map((row) => [nightRowKey(row.serverId, row.name), null]));
  for (const row of listed) if (!isHiddenRow(row)) places.set(nightRowKey(row.serverId, row.name), row.last_activity ?? 0);
  return places;
}

/** As mais recentes primeiro, sem as ocultas; a oculta que já tem ajuste fica no fim, para o merge liberado não sumir de vista. */
export function nightListed(serverId: string, rows: readonly NightRow[], places: NightPlaces): NightRow[] {
  const placeOf = (row: NightRow) => places.get(nightRowKey(serverId, row.name));
  return rows.filter((row) => placeOf(row) !== null || row.canMerge || !row.included)
    .sort((a, b) => (placeOf(b) ?? -1) - (placeOf(a) ?? -1));
}

/** A oculta que a pessoa mexeu fica à vista até a tela fechar: sumir ao desfazer poria outra linha sob o dedo. */
export const nightKept = (places: NightPlaces, key: string): NightPlaces => (places.get(key) === null ? new Map(places).set(key, -1) : places);

/** O pedido de cada máquina que responde, as já ligadas na frente; quem liga primeiro leva o aviso do fim. */
export function nightStarts(machines: readonly NightMachine[], edits: NightEdits, id: string, endsAt: number, wanted: boolean | null): { serverId: string; start: NightStart }[] {
  return machines.filter((machine) => machine.status === 'ok')
    .sort((a, b) => Number(b.view?.on ?? false) - Number(a.view?.on ?? false))
    .map((machine) => {
      const rows = nightRows(machine, edits);
      return { serverId: machine.serverId, start: { id, ends_at: endsAt, notify: false, merge_all: machine.view?.merge_all == null ? null : wanted, known: rows.map((row) => row.name),
        excluded: rows.filter((row) => !row.included).map((row) => row.name), can_merge: rows.filter((row) => row.canMerge).map((row) => row.name) } };
    });
}

export function nightSessionsLabel(rows: readonly NightRow[]): string {
  const out = rows.filter((row) => !row.included).length;
  if (out === rows.length) return m.night_sessions_none();
  return out ? m.night_sessions_but({ count: out }) : m.night_sessions_all();
}
export function nightMergeLabel(rows: readonly NightRow[], all: boolean): string {
  const count = rows.filter((row) => row.canMerge).length;
  if (all && count && count === rows.filter((row) => row.included).length) return m.night_sessions_all();
  return count ? String(count) : m.night_sessions_none();
}

/** Prazo da pergunta aberta de uma sessão, já no relógio do aparelho. */
export function nightDeadline(machines: readonly NightMachine[], serverId: string, name: string): { at: number; recommended: boolean } | null {
  const machine = machines.find((item) => item.serverId === serverId && item.status === 'ok' && item.view?.on);
  const session = machine?.view?.sessions.find((item) => item.name === name);
  return machine && session?.included && session.deadline !== null ? { at: session.deadline - machine.skew, recommended: session.recommended } : null;
}

export const nightClock = (seconds: number) =>
  new Date(seconds * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });

const dayStart = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
export function nightDayLabel(at: Date, now: Date): string {
  // Dia de horário de verão tem 23 ou 25 h: arredonda.
  const days = Math.round((dayStart(at) - dayStart(now)) / 86_400_000);
  if (days === 0) return m.night_today();
  if (days === 1) return m.night_tomorrow();
  if (days === -1) return m.night_yesterday();
  return at.toLocaleDateString(intlLocale(), { day: 'numeric', month: 'long' });
}

/** De que dia para que dia foi a noite; a que começou e acabou no mesmo dia diz só o dia. */
export function nightDates(night: Pick<NightJoined, 'started_at' | 'ended_at'>): string {
  const [from, to] = [new Date(night.started_at * 1000), new Date(night.ended_at * 1000)];
  const locale = intlLocale();
  const full = (date: Date) => date.toLocaleDateString(locale, { day: 'numeric', month: 'long' });
  if (dayStart(from) === dayStart(to)) return full(from);
  if (from.getMonth() !== to.getMonth()) return m.night_report_dates({ from: full(from), to: full(to) });
  // O mês aparece uma vez, no lado em que o idioma o lê.
  return locale === 'pt-BR' ? m.night_report_dates({ from: String(from.getDate()), to: full(to) })
    : m.night_report_dates({ from: full(from), to: String(to.getDate()) });
}

export interface RingArc { index: number; from: number; sweep: number }
/** Vão entre os arcos em voltas, já com a ponta redonda dos dois lados. */
const RING_GAP = 0.065;
const RING_MIN = 0.004;
/** Os arcos do anel, em voltas a partir de cima; contagem zero não desenha. */
export function ringArcs(counts: readonly number[]): RingArc[] {
  const drawn = counts.map((count, index) => ({ count, index })).filter((part) => part.count > 0);
  if (drawn.length === 1) return [{ index: drawn[0].index, from: 0, sweep: 1 }];
  const total = drawn.reduce((sum, part) => sum + part.count, 0);
  const room = 1 - RING_GAP * drawn.length;
  let at = 0;
  return drawn.map(({ count, index }) => {
    const sweep = Math.max(RING_MIN, (room * count) / total);
    const arc = { index, from: at + RING_GAP / 2, sweep };
    at += sweep + RING_GAP;
    return arc;
  });
}

/** O que dá para escolher no lugar: as opções da pergunta, sem a que está valendo. */
export const nightOtherOptions = (options: readonly string[], answer: string | null, changedTo: string | null) =>
  options.filter((option) => option !== (changedTo ?? answer));
