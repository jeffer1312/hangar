import {
  buildQuickCreateBody, assistantSessionName, errorText, openedFromLaunch, startSessionRef, type AssistantCard, type AssistantLaunch, type AssistantOpened,
  type AssistantTaskSuggestion, type CreateSessionBody, type SessionInfo,
} from '@hangar/core';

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

/** Trocar a máquina solta a conta fixada: a conta de uma máquina não existe na outra (como no desktop). */
export const machineChange = (current: Pick<AssistantLaunch, 'machine'>, machine: string | null): Partial<AssistantLaunch> =>
  (machine === current.machine ? { machine } : { machine, account: null });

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

export type LaunchOutcome = { ok: true; card: AssistantCard } | { ok: false; error: string };

/** O Iniciar: cria a sessão no servidor dono com o que a frase mostra e marca o cartão com o que abriu de fato. Nome
 * automático em uso (outra tela criou no meio) tenta o próximo uma vez. Falha na criação não marca nada; falha só na
 * marcação diz que a sessão abriu. */
export async function launchSuggestion(card: AssistantTaskSuggestion, choice: AssistantLaunch, deps: {
  ownMachine: string | null;
  taken: ReadonlySet<string>;
  create: (body: CreateSessionBody) => Promise<SessionInfo>;
  start: (session: string, opened: AssistantOpened) => Promise<AssistantCard>;
  startFailed: (error: string) => string;
}): Promise<LaunchOutcome> {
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
  try {
    // Aberta noutra máquina, o cartão guarda "máquina::nome", que o "Abrir sessão" leva até lá.
    return { ok: true, card: await deps.start(startSessionRef(deps.ownMachine, choice.machine, session.name), openedFromLaunch(choice, session)) };
  } catch (e) {
    return { ok: false, error: deps.startFailed(errorText(e)) };
  }
}
