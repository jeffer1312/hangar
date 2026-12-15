// Contrato do Assistente: espelha `crates/hangar-api/src/assistant.rs` (nomes e valores do serde).
import { apiFetchForServer } from './api';
import type { Server } from './servers';
import { ownUpdatableServers } from './updateAll';

export type AssistantMessageKind = 'assistant' | 'owner' | 'quiet' | 'system';
export type AssistantCardState = 'open' | 'started' | 'approved' | 'sent' | 'uncertain' | 'failed' | 'hidden';
export type AssistantCardBody =
  | { type: 'task'; title: string; context: string; cwd: string | null; provider: string | null; links: string[] }
  /** `preview` é montada pelo servidor; `config_fingerprint` diferente faz o Aprovar recusar. */
  | { type: 'action'; integration: string; tool: string; arguments: unknown; preview: string; config_fingerprint: string };
export type AssistantCard = { id: string; state: AssistantCardState; error: string | null } & AssistantCardBody;
/** `text` pode citar cartão pelo link markdown `[título](assistant-card:<card_id>)`; `summary` marca o resumo da manhã. */
export interface AssistantMessage {
  id: string; at: string; round: string | null; kind: AssistantMessageKind; text: string; card: AssistantCard | null; summary: boolean;
}
export type AssistantRoundTrigger = 'schedule' | 'catchup' | 'owner' | 'manual';
export type AssistantRoundStatus = 'running' | 'done' | 'failed' | 'limited';
export interface AssistantRound {
  id: string; trigger: AssistantRoundTrigger; since: string | null; started_at: string; finished_at: string | null;
  status: AssistantRoundStatus; account: string | null; calls: { tool: string; arguments: unknown }[];
}
export interface AssistantNote { id: string; text: string; at: string }
export interface AssistantSettings {
  enabled: boolean; configured: boolean;
  /** O Assistente em teste (Configurações › Beta): desligado, os clientes não mostram nada dele e o servidor não roda rodada.
   * Servidor antigo não manda o campo: conta como desligado. */
  beta?: boolean;
  /** Quando ligou (RFC 3339, UTC); com duas máquinas ligadas, fica a que ligou primeiro. */
  enabled_at: string | null;
  /** "HH:MM" no fuso da máquina; `weekdays` com domingo = 0. */
  times: string[]; weekdays: number[]; model: string; budget_usd: number; notes: AssistantNote[];
}
/** O servidor marca `configured` e `enabled_at` e ignora `notes`; campo ausente voltaria ao padrão, por isso vai tudo,
 * menos o `beta`: sem ele, o servidor mantém o gravado. */
export type AssistantSettingsInput = Omit<AssistantSettings, 'configured' | 'enabled_at' | 'notes'>;
export type AssistantIntegrationLogo = 'gmail' | 'googlecalendar' | 'slack';
export type AssistantIntegrationStatus = 'connected' | 'auth_required' | 'disabled' | 'error' | 'not_connected';
/** Gmail, Google Agenda e Slack vêm sempre (`not_connected` quando o servidor não tem); `readable`: o Assistente lê por ela. */
export interface AssistantIntegration {
  id: string; name: string; logo: AssistantIntegrationLogo | null; status: AssistantIntegrationStatus; readable: boolean;
}
export interface AssistantStatus {
  enabled: boolean; settings: AssistantSettings; machine: string; running: boolean;
  /** Próxima rodada agendada (RFC 3339, UTC), calculada no fuso da máquina dona; `null` desligado ou sem horário. */
  next_run_at: string | null;
  integrations: AssistantIntegration[];
}
/** Evento `assistant` do SSE da lista. */
export interface AssistantListEvent { messages_changed: boolean; open_cards: number }

const root = '/api/assistant';
const json = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });
const cardPath = (id: string, action: string) => `${root}/cards/${encodeURIComponent(id)}/${action}`;

export const getAssistant = (server: Server) => apiFetchForServer<AssistantStatus>(server, root);
export function getAssistantMessages(server: Server, opts: { before?: string; limit?: number } = {}) {
  const query = new URLSearchParams();
  if (opts.before) query.set('before', opts.before);
  if (opts.limit !== undefined) query.set('limit', String(opts.limit));
  const qs = query.toString();
  return apiFetchForServer<{ messages: AssistantMessage[] }>(server, `${root}/messages${qs ? `?${qs}` : ''}`);
}
/** Desligado: 409 `assistant_disabled`. */
export const postAssistantMessage = (server: Server, text: string) => apiFetchForServer<AssistantMessage>(server, `${root}/messages`, json('POST', { text }));
/** Cartão que não está aberto: 409 `assistant_card_not_open`, a tela trata como já feito. */
export const hideAssistantCard = (server: Server, id: string) => apiFetchForServer<AssistantCard>(server, cardPath(id, 'hide'), { method: 'POST' });
/** Além do `assistant_card_not_open`, 409 `assistant_card_stale` quando a configuração da integração mudou. */
export const approveAssistantCard = (server: Server, id: string) => apiFetchForServer<AssistantCard>(server, cardPath(id, 'approve'), { method: 'POST' });
/** Só depois que a sessão nasceu: cancelar o diálogo não marca o cartão. */
export const startAssistantCard = (server: Server, id: string) => apiFetchForServer<AssistantCard>(server, cardPath(id, 'start'), { method: 'POST' });
/** Rodada com mais de 30 dias foi apagada: 404. */
export const getAssistantRound = (server: Server, id: string) => apiFetchForServer<AssistantRound>(server, `${root}/rounds/${encodeURIComponent(id)}`);
export const putAssistantSettings = (server: Server, settings: AssistantSettingsInput) => apiFetchForServer<AssistantSettings>(server, `${root}/settings`, json('PUT', settings));
export const deleteAssistantNote = (server: Server, id: string) => apiFetchForServer<void>(server, `${root}/notes/${encodeURIComponent(id)}`, { method: 'DELETE' });
/** Desligado: 409 `assistant_disabled`. */
export const runAssistant = (server: Server) => apiFetchForServer<void>(server, `${root}/run`, { method: 'POST' });

export interface AssistantDiscovery {
  /** A primeira máquina, na ordem da lista, com o Assistente ligado. */
  owner: { server: Server; status: AssistantStatus } | null;
  /** Sem resposta útil (rede, prazo, erro do servidor): pode ser a dona, então "nenhuma ligada" não é certo. */
  unknown: Server[];
}

/** Acha a máquina do Assistente perguntando a cada máquina própria; 404 é servidor sem o recurso, conta como desligado. */
export async function discoverAssistant(servers: readonly Server[]): Promise<AssistantDiscovery> {
  const answers = await Promise.all(ownUpdatableServers(servers).map(async (server) => {
    try {
      return { server, status: await getAssistant(server) };
    } catch (e) {
      return { server, status: (e as { status?: unknown } | null)?.status === 404 ? null : undefined };
    }
  }));
  const found = answers.find((a) => a.status?.enabled);
  return {
    owner: found?.status ? { server: found.server, status: found.status } : null,
    unknown: answers.filter((a) => a.status === undefined).map((a) => a.server),
  };
}
