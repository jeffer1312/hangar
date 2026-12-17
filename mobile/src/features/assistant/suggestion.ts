import {
  buildQuickCreateBody, assistantSessionName, errorText, openedFromLaunch, startSessionRef, type AssistantCard, type AssistantLaunch, type AssistantOpened,
  type AssistantTaskSuggestion, type CreateSessionBody, type SessionInfo,
} from '@hangar/core';
import { samePath } from '../create/folderGroups';

/** O cartão relido depois de um descarte sem resposta: `mine` o descarte gravou (servidor anterior ao id do descarte não
 * grava o id: o escondido é este), `open` não gravou, `other` outro estado, `unknown` sem o cartão na releitura. */
export function dismissalReread(card: AssistantCard | null | undefined, dismissal: string): 'mine' | 'open' | 'other' | 'unknown' {
  if (!card) return 'unknown';
  if (card.state === 'hidden' && (card.dismissal ?? dismissal) === dismissal) return 'mine';
  return card.state === 'open' ? 'open' : 'other';
}

/** A máquina do app que corresponde ao identificador do cartão; `null` no cartão é a dona do Assistente. Desconhecida: `null`. */
export function serverForMachine(machine: string | null | undefined, ownerServerId: string, identities: ReadonlyMap<string, string>): string | null {
  if (!machine) return ownerServerId;
  for (const [serverId, ident] of identities) if (ident === machine) return serverId;
  return null;
}

/** O identificador de uma máquina do app, para gravar na escolha; a dona vira `null` (o cartão sem máquina). */
export function machineForServer(serverId: string, ownerServerId: string, identities: ReadonlyMap<string, string>): string | null {
  return serverId === ownerServerId ? null : identities.get(serverId) ?? null;
}

/** Trocar a máquina solta a conta fixada (a conta de uma máquina não existe na outra, como no desktop) e a pasta, a menos que
 * ela esteja entre as recentes da máquina nova. */
export function machineChange(current: Pick<AssistantLaunch, 'machine' | 'cwd'>, machine: string | null, recentOnNew: readonly string[]): Partial<AssistantLaunch> {
  if (machine === current.machine) return { machine };
  const keepsFolder = !current.cwd || recentOnNew.some((p) => samePath(p, current.cwd!));
  return keepsFolder ? { machine, account: null } : { machine, account: null, cwd: null };
}

/** O esforço que continua valendo com o modelo novo: fora dos níveis dele, volta ao padrão. */
export const effortFor = (effort: string | null, levels: readonly string[]): string | null =>
  (effort && levels.includes(effort) ? effort : null);

/** "nome" ou "servidor::nome" (o formato do send_to e do start), separados. */
export function splitSessionRef(ref: string): { machine: string | null; name: string } {
  const at = ref.indexOf('::');
  return at < 0 ? { machine: null, name: ref } : { machine: ref.slice(0, at), name: ref.slice(at + 2) };
}

/** Onde abrir a sessão de um cartão ou pendência: "servidor::nome" na máquina daquele identificador; "nome" em `fallbackServerId`.
 * Máquina desconhecida: `null`. */
export function sessionTarget(ref: string, fallbackServerId: string, ownerServerId: string, identities: ReadonlyMap<string, string>) {
  const { machine, name } = splitSessionRef(ref);
  const serverId = machine === null ? fallbackServerId : serverForMachine(machine, ownerServerId, identities);
  return serverId ? { serverId, name } : null;
}

/** As pastas do menu: a sugerida (e a escolhida, se for outra) e as recentes da máquina, sem repetir. */
export function folderChoices(suggested: string | null, chosen: string | null, recent: readonly string[]) {
  const top = [...new Set([suggested, chosen].filter((p): p is string => !!p))];
  return { suggested: top, recent: recent.filter((p) => !top.includes(p)) };
}

/** A sessão que um Iniciar criou: `ref` é o que o start leva ("nome" ou "máquina::nome"), `name` o que o erro mostra. */
export type CreatedSession = { ref: string; name: string; opened: AssistantOpened };
export type LaunchOutcome = { ok: true; card: AssistantCard } | { ok: false; error: string; created?: CreatedSession };

/** O Iniciar: cria a sessão no servidor dono com o que a frase mostra e marca o cartão com o que abriu de fato. Nome
 * automático em uso (outra tela criou no meio) tenta o próximo uma vez. Falha na criação não marca nada; falha só na
 * marcação diz que a sessão abriu e devolve ela em `created`, que o próximo Iniciar passa de volta para só marcar. */
export async function launchSuggestion(card: AssistantTaskSuggestion, choice: AssistantLaunch, deps: {
  ownMachine: string | null;
  taken: ReadonlySet<string>;
  create: (body: CreateSessionBody) => Promise<SessionInfo>;
  start: (session: string, opened: AssistantOpened) => Promise<AssistantCard>;
  startFailed: (error: string, session: string) => string;
  created?: CreatedSession | null;
}): Promise<LaunchOutcome> {
  if (deps.created) return mark(deps.created, deps);
  const taken = new Set(deps.taken);
  let session: SessionInfo | null = null;
  for (let attempt = 0; !session; attempt++) {
    const name = assistantSessionName(choice, taken);
    try {
      session = await deps.create(buildQuickCreateBody(card, choice, { name, ownMachine: deps.ownMachine }));
    } catch (e) {
      if (attempt === 0 && (e as { code?: unknown } | null)?.code === 'erro_nome_em_uso') { taken.add(name); continue; }
      return { ok: false, error: errorText(e) };
    }
  }
  // Aberta noutra máquina, o cartão guarda "máquina::nome", que o "Abrir sessão" leva até lá.
  return mark({ ref: startSessionRef(deps.ownMachine, choice.machine, session.name), name: session.name, opened: openedFromLaunch(choice, session) }, deps);
}

async function mark(created: CreatedSession, deps: Pick<Parameters<typeof launchSuggestion>[2], 'start' | 'startFailed'>): Promise<LaunchOutcome> {
  try {
    return { ok: true, card: await deps.start(created.ref, created.opened) };
  } catch (e) {
    return { ok: false, error: deps.startFailed(errorText(e), created.name), created };
  }
}
