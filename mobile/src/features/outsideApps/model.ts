import {
  OUTSIDE_APPS, connectedOf, outsideApp, outsideAppName, usedNow,
  type ConnectedApp, type MainMachineStepState, type OutsideAction, type OutsideAppEntry, type OutsideAppKind, type OutsideAppsView, type OutsideDeed, type OutsideHistory, type OutsideSession,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { IconName } from '../../ui/Icon';
import { mediaDayTitle } from '../attachments/mediaDay';
import { duration } from '../status/format';

export const connectedName = (app: ConnectedApp): string => app.name || outsideAppName(outsideApp(app.kind));

export interface AppLine { key: string; entry: OutsideAppEntry; app: ConnectedApp | null; name: string }
/** Uma linha por app do catálogo. "Outro app" repete uma por conectado e continua oferecendo mais um. */
export function appLines(view: OutsideAppsView): AppLine[] {
  return OUTSIDE_APPS.flatMap((entry) => {
    const connected = connectedOf(view, entry.kind).map((app): AppLine => ({ key: app.id, entry, app, name: connectedName(app) }));
    return connected.length && entry.kind !== 'other' ? connected : [...connected, { key: entry.kind, entry, app: null, name: outsideAppName(entry) }];
  });
}

/** O app do cartão: o escolhido, enquanto existir; senão, o usado por último. */
export function shownApp(view: OutsideAppsView, picked: string | null): ConnectedApp | null {
  return view.apps.find((app) => app.id === picked)
    ?? view.apps.reduce<ConnectedApp | null>((best, app) => (best && (best.last_seen ?? 0) >= (app.last_seen ?? 0) ? best : app), null);
}

export function usedText(app: ConnectedApp, nowMs: number): string {
  if (app.last_seen === null) return m.outside_apps_never_used();
  return usedNow(app, nowMs / 1000) ? m.outside_apps_used_now() : m.outside_apps_used_ago({ time: duration(nowMs - app.last_seen * 1000) });
}

export const whereText = (kind: OutsideAppKind): string => (kind === 'muse' ? m.outside_apps_where_muse()
  : kind === 'grok' ? m.outside_apps_where_grok() : kind === 'other' ? m.outside_apps_where_other() : m.outside_apps_where_web());

export interface ConnectStep { id: 'send' | 'there' | 'here'; icon: IconName; title: string; text: string; state: MainMachineStepState }
/** Os três passos. `sent`: a pessoa já copiou ou abriu; `found`: o app já achou este Hangar, mesmo que ela tenha copiado antes. */
export function connectSteps(entry: OutsideAppEntry, name: string, sent: boolean, found: boolean, machine: string): ConnectStep[] {
  const { handoff, kind } = entry;
  const app = { app: name };
  const open = handoff === 'open';
  const first = sent || found;
  const how = open ? m.outside_apps_step_add_hint() : handoff === 'message' ? m.outside_apps_step_paste_hint()
    : kind === 'chatgpt' ? m.outside_apps_step_paste_chatgpt() : m.outside_apps_step_paste_other();
  const waiting = m.outside_apps_step_waiting(app);
  return [
    {
      id: 'send', icon: open ? 'ExternalLink' : 'Copy', state: first ? 'done' : 'sending',
      title: open ? m.outside_apps_step_open(app) : handoff === 'message' ? m.outside_apps_step_copy_message() : m.outside_apps_step_copy_address(),
      text: first ? open ? m.outside_apps_step_opened() : m.outside_apps_step_copied()
        : open ? m.outside_apps_step_open_hint() : handoff === 'message' ? m.outside_apps_step_copy_hint() : m.outside_apps_step_address_hint({ machine }),
    },
    {
      id: 'there', icon: open ? 'Plus' : 'MessageCircle', state: found ? 'done' : sent ? 'sending' : 'waiting',
      title: open ? m.outside_apps_step_add(app) : m.outside_apps_step_paste(app),
      // Quem cola nos ajustes do app ainda precisa saber onde enquanto espera.
      text: found ? m.outside_apps_step_found(app) : !sent ? how : handoff === 'message' ? waiting : `${how}\n${waiting}`,
    },
    { id: 'here', icon: 'Lock', state: found ? 'sending' : 'waiting', title: m.outside_apps_step_allow(), text: m.outside_apps_step_allow_hint() },
  ];
}

export interface Ability { id: string; icon: IconName; name: () => string; hint: () => string }
/** O que um app conectado pode fazer, na ordem em que os ícones partem. */
export const ABILITIES: readonly Ability[] = [
  { id: 'sessions', icon: 'Terminal', name: m.outside_apps_can_sessions, hint: m.outside_apps_can_sessions_hint },
  { id: 'memory', icon: 'Bookmark', name: m.outside_apps_can_memory, hint: m.outside_apps_can_memory_hint },
  { id: 'agenda', icon: 'CalendarClock', name: m.outside_apps_can_agenda, hint: m.outside_apps_can_agenda_hint },
  { id: 'integrations', icon: 'Plug', name: m.outside_apps_can_integrations, hint: m.outside_apps_can_integrations_hint },
];
/** Quando cada permissão parte, e quanto leva até chegar. */
export const abilityStart = (index: number): number => 500 + index * 250;
export const ABILITY_TRIP = 720;
/** As quatro chegam antes de a tela dizer que conectou. */
export const LINK_MS = abilityStart(ABILITIES.length - 1) + ABILITY_TRIP + 300;

/** O código em destaque no meio da frase, qualquer que seja o idioma. */
export function splitCode(code: string): [before: string, after: string] {
  const text = m.outside_apps_allow_body({ code });
  const at = text.lastIndexOf(code);
  return [text.slice(0, at), text.slice(at + code.length)];
}

export type SessionTone = 'working' | 'waiting' | 'done' | 'quiet';
export const sessionTone = (session: OutsideSession | undefined): SessionTone => (session?.state === 'working' ? 'working'
  : session?.state === 'asking' ? 'waiting' : session?.state === 'done' ? 'done' : 'quiet');

// ---- O que o app fez ----

const DEED_ICONS: Record<OutsideAction, IconName> = {
  listed: 'Monitor', opened: 'Terminal', sent: 'MessageCircle', answered: 'MessagesSquare', stopped: 'Square', closed: 'CircleX', read_session: 'Eye', searched: 'Search',
  memory_read: 'Bookmark', memory_saved: 'Bookmark', memory_removed: 'Trash2', scheduled: 'CalendarClock', integration: 'Plug', browser: 'Globe', files: 'FileText',
  whatsapp: 'Smartphone', other: 'Wrench', paused: 'Clock',
};
/** Ação de um servidor mais novo leva o ícone geral, como a frase dela. */
export const deedIcon = (action: string): IconName => (Object.prototype.hasOwnProperty.call(DEED_ICONS, action) ? DEED_ICONS[action as OutsideAction] : DEED_ICONS.other);

export interface DeedDay { key: string; title: string; deeds: OutsideDeed[] }
/** Na ordem em que vieram, um grupo por dia. */
export function deedDays(deeds: readonly OutsideDeed[]): DeedDay[] {
  const days: DeedDay[] = [];
  for (const deed of deeds) {
    const key = new Date(deed.at * 1000).toDateString();
    const last = days.at(-1);
    if (last?.key === key) last.deeds.push(deed); else days.push({ key, title: mediaDayTitle(deed.at), deeds: [deed] });
  }
  return days;
}

/** A leitura nova na frente do que já estava aberto. Sem mais nada depois dela, o resto já saiu do servidor. */
export function freshHistory(known: OutsideHistory | null, fresh: OutsideHistory): OutsideHistory {
  const end = fresh.items.at(-1);
  const older = fresh.more && known && end ? known.items.filter((deed) => deed.id < end.id) : [];
  return { items: [...fresh.items, ...older], more: older.length && known ? known.more : fresh.more };
}

/** Uma página mais antiga no fim do que já estava aberto. */
export function olderHistory(known: OutsideHistory, page: OutsideHistory): OutsideHistory {
  const end = known.items.at(-1);
  return { items: [...known.items, ...page.items.filter((deed) => !end || deed.id < end.id)], more: page.more };
}
