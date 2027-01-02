// Contrato do Assistente: espelha `crates/hangar-api/src/assistant.rs` (nomes e valores do serde).
import { apiFetchForServer, personMessageHeaders, postUpload, uploadUrlNativeAt } from './api';
import type { Server } from './servers';
import { ownUpdatableServers } from './updateAll';
import type { WatchedContact } from './zap';

export type AssistantMessageKind = 'assistant' | 'owner' | 'quiet' | 'system';
export type AssistantCardState = 'open' | 'started' | 'approved' | 'sent' | 'uncertain' | 'failed' | 'hidden';
export const ASSISTANT_BATCH_CARD_MAX = 200;
/** Por que o Assistente escolheu cada parte da frase de abertura (cada uma até 200 caracteres); vazio = sem motivo dito. */
export interface AssistantTaskReasons { machine?: string | null; cwd?: string | null; agent?: string | null; account?: string | null }
/** O cartão de tarefa. Campos novos ausentes em servidor antigo. `machine`: id da máquina onde abrir, `null` = a dona do
 * Assistente; `account`: a conta como a lista do agente a identifica (Claude: o config dir; Codex: o id da conta), `null` =
 * automática; `send_to`: sessão viva (`nome` ou `servidor::nome`) que recebe o pedido em vez de abrir outra. */
export type AssistantTaskCard = {
  type: 'task'; title: string; context: string; cwd: string | null; provider: string | null; links: string[];
  machine?: string | null; model?: string | null; effort?: string | null; account?: string | null; send_to?: string | null;
  reasons?: AssistantTaskReasons;
};
export type AssistantCardBody =
  | AssistantTaskCard
  /** `preview` é montada pelo servidor; `config_fingerprint` diferente faz o Aprovar recusar. */
  | { type: 'action'; integration: string; tool: string; arguments: unknown; preview: string; config_fingerprint: string };
/** O que o Iniciar abriu de fato, gravado pelo cliente no `start` (`account` é a conta real, também quando foi automática). */
export interface AssistantOpened {
  machine?: string | null; cwd?: string | null; provider?: string | null; model?: string | null; effort?: string | null; account?: string | null;
  /** A conta foi a automática: a frase mostra "· automática" ao lado dela. */
  account_auto?: boolean;
}
/** "Já resolvi", "Agora não" e "Não me sugira isso". */
export type AssistantDismissReason = 'done' | 'later' | 'never';
/** `session`: a sessão que o Iniciar do cartão de tarefa abriu; `opened`: o que ela abriu de fato; `dismissed`: por que o dono
 * descartou o cartão (estado `hidden`). Servidor antigo não manda os três. */
export type AssistantCard = {
  id: string; state: AssistantCardState; error: string | null; session?: string | null; opened?: AssistantOpened | null;
  dismissed?: AssistantDismissReason | null;
  /** O id do descarte atual (`hidden`), que o Desfazer cita; servidor antigo não manda. */
  dismissal?: string | null;
  /** Chave estável de assunto do cartão (`CARDS_INBOX_API`). */
  topic_key?: string | null;
  /** Prazo de vencimento UTC RFC 3339 para cartões de ação novos (`CARDS_INBOX_API`). */
  expires_at?: string | null;
  /** Instante em que o cartão venceu sem aprovação (`state` continua `hidden` por compatibilidade). */
  expired_at?: string | null;
  /** Id do cartão que substituiu este, ou `"direct"` quando concluído por outro caminho. */
  superseded_by?: string | null;
} & AssistantCardBody;

export const isAssistantCardExpired = (card: Pick<AssistantCard, 'expired_at'>): boolean => Boolean(card.expired_at);
export const isAssistantCardSuperseded = (card: Pick<AssistantCard, 'superseded_by'>): boolean => Boolean(card.superseded_by);

/** Gera um id estável de descarte no cliente antes do envio, para reconciliar Desfazer se a resposta se perder. */
export function newAssistantDismissalId(): string {
  const bytes = new Uint8Array(8);
  const cryptoObj = typeof globalThis !== 'undefined' ? globalThis.crypto : undefined;
  if (cryptoObj?.getRandomValues) {
    cryptoObj.getRandomValues(bytes);
    return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  }
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/** Um cartão aberto retornado por `GET /api/assistant/cards?state=open`. */
export interface OpenAssistantCard {
  message_id: string;
  at: string;
  card: AssistantCard;
}
/** Uma sessão mencionada com `@` numa mensagem do dono (`hangar_api::assistant::SessionMention`). */
export interface AssistantSessionMention {
  token: string;
  target: string;
  name: string;
  machine?: string | null;
  machine_label?: string | null;
}

/** `text` pode citar cartão pelo link markdown `[título](assistant-card:<card_id>)`; `summary` marca o resumo da manhã.
 * `attachments`: os nomes dos anexos do dono no cofre do Assistente (`assistantUploadUrlNative`); servidor antigo não manda. */
export interface AssistantMessage {
  id: string; at: string; round: string | null; kind: AssistantMessageKind; text: string; card: AssistantCard | null; summary: boolean;
  attachments?: string[];
  /** Sessões mencionadas com `@` pelo dono; servidor anterior a `ASSISTANT_MENTIONS_API` não manda. */
  mentions?: AssistantSessionMention[];
  /** Ids das pendências que a mensagem mostra (no resumo, agrupadas por `kind`); servidor antigo não manda. */
  pendings?: string[];
  /** O que a rodada deixou de fora, para a linha "Deixei de fora"; servidor antigo não manda. */
  filtered?: AssistantFiltered[];
  /** Na rodada "nada novo": pendências abertas quando ela terminou. */
  open_pendings?: number;
  /** A ação que o Assistente fez (ou tentou) direto; servidor antigo manda só o `text`. */
  done?: AssistantDoneAction;
  /** A rodada mudou a aparência: o id que o Desfazer manda (`undoAssistantLook`); servidor anterior não manda. */
  look_undo?: string;
}
/** O que a ação fez; o tipo que este cliente ainda não conhece chega como `other`. Espelha `hangar_api::assistant::DoneKind`. */
export type AssistantDoneKind = 'send' | 'new_session' | 'close_session' | 'rename_session' | 'describe_session' | 'task_create'
  | 'task_delete' | 'task_change' | 'task_run' | 'task_enable' | 'task_disable' | 'memory' | 'message' | 'integration' | 'help_create'
  | 'help_comment' | 'other';
/** Espelha `hangar_api::assistant::DoneAction`: o título sai do `kind` no idioma da tela; o resto é dado. */
export interface AssistantDoneAction {
  kind: AssistantDoneKind; target?: string; text?: string; session?: string; machine?: string; cwd?: string; provider?: string;
  effort?: string; when?: string; from?: string; app?: string; integration?: string; logo?: AssistantIntegrationLogo; tool?: string;
  failed?: string;
  /** Deu, com um porém (a sessão abriu sem a ligação pedida). */
  note?: string;
  /** Saiu sem resposta (pode ter acontecido): o motivo. Nem feita nem falha. */
  uncertain?: string;
  /** O endereço do que a ação criou fora do Hangar (a PM no Help). */
  url?: string;
}
export type AssistantPendingKind = 'waiting' | 'promised' | 'hangar';
export type AssistantPendingState = 'open' | 'working' | 'snoozed' | 'resolved' | 'dismissed';
/** O que uma sessão parada perguntou ao dono (`hangar_api::assistant::PendingAsk`). `session`: `nome` ou `servidor::nome`; uma
 * resposta em `answers` é só um sim, mais de uma é escolha do dono. */
export interface AssistantPendingAsk { session: string; question: string; answers: string[]; reply: string }
/** Espelha `hangar_api::assistant::Pending`. `why`, `title`, `quote` e `resolved_reason` são texto do modelo. */
export interface AssistantPending {
  id: string; key: string; kind: AssistantPendingKind; source: string; who: string | null; title: string; why: string;
  quote: string | null; link: string | null; at: string; state: AssistantPendingState; session: string | null;
  reply_card: string | null; task_card: string | null; snooze_until: string | null; resolved_reason: string | null;
  created_at: string; updated_at: string;
  /** Servidor anterior a `ASSISTANT_PENDING_INBOX_API` não manda os dois. `stale`: por que ela parece não precisar mais do dono. */
  ask?: AssistantPendingAsk; stale?: string;
  /** O que `who` ficou de entregar ao dono (`ASSISTANT_OWED_API`), com `kind` `waiting`. `due`: o dia combinado (AAAA-MM-DD), se houve. */
  owed?: { due?: string };
}
export type AssistantFilteredReason = 'bot' | 'fyi' | 'dismissed' | 'other';
export interface AssistantFiltered { title: string; reason: AssistantFilteredReason }
/** As opções de `pending_after_hours` (`hangar_api::assistant::PENDING_AFTER_HOURS`). */
export const PENDING_AFTER_HOURS = [1, 2, 4, 8, 24] as const;
export const IGNORED_MAX = 50;
/** O argumento que o Editar troca (`hangar_api::assistant::editable_field`). */
export function assistantEditableField(args: unknown): 'text' | 'body' | 'message' | null {
  if (!args || typeof args !== 'object') return null;
  const rec = args as Record<string, unknown>;
  return (['text', 'body', 'message'] as const).find((k) => typeof rec[k] === 'string') ?? null;
}
/** O texto do rascunho de um cartão de ação, ou `null` sem campo editável. */
export function assistantDraftText(card: AssistantCard): string | null {
  if (card.type !== 'action') return null;
  const field = assistantEditableField(card.arguments);
  return field ? String((card.arguments as Record<string, unknown>)[field]) : null;
}
/** O nome da origem de uma pendência (`hangar_api::assistant::source_name`). */
export const assistantSourceName = (source: string, integrations: readonly AssistantIntegration[]): string =>
  source === 'hangar' ? 'Hangar' : source === 'whatsapp' ? 'WhatsApp' : integrations.find((i) => i.id === source)?.name ?? source;
export const IGNORED_ITEM_MAX = 80;
export type AssistantRoundTrigger = 'schedule' | 'catchup' | 'owner' | 'manual';
export type AssistantRoundStatus = 'running' | 'done' | 'failed' | 'limited';
export interface AssistantCall { tool: string; arguments: unknown }
export type AssistantRoundStepApp = 'slack' | 'gmail' | 'calendar' | 'whatsapp' | 'hangar' | 'other';
/** Uma linha de "O que ele conferiu" (`hangar_api::assistant::RoundStep`): título e detalhe já vêm escritos pelo servidor. */
export interface AssistantRoundStep { app: AssistantRoundStepApp; title: string; detail: string | null }
/** `actions`: as tools do Hangar que agiram direto; `cost_usd`: o gasto que o `claude -p` informou; `steps`: o que ele
 * conferiu, em frases do dia a dia (vazio em rodada antiga). Servidor antigo não manda os três. */
export interface AssistantRound {
  id: string; trigger: AssistantRoundTrigger; since: string | null; started_at: string; finished_at: string | null;
  status: AssistantRoundStatus; account: string | null; calls: AssistantCall[]; actions?: AssistantCall[]; cost_usd?: number | null;
  steps?: AssistantRoundStep[];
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
  times: string[]; weekdays: number[]; model: string; notes: AssistantNote[];
  /** Esforço de raciocínio nas rodadas (`null` = padrão do motor; aplicado a Claude e Codex). Servidor anterior a `ASSISTANT_EFFORT_API` não manda. */
  effort?: AssistantEffort | null;
  /** Os motores em que a rodada roda, na ordem; vazia é a ordem automática. Servidor anterior a `ASSISTANT_ENGINES_API` não manda. */
  engines?: AssistantEngineSlot[];
  /** Uso da conta (5 h ou semana) a partir do qual a rodada não roda nela, de 50 a 100; servidor antigo não manda. */
  quota_ceiling_pct?: number;
  /** Teto em dólar do servidor anterior ao teto de uso: só volta no `PUT` da máquina que substitui tudo. */
  budget_usd?: number;
  /** O que o dono escreveu para ele seguir em toda rodada (até `MAX_INSTRUCTIONS`); servidor antigo não manda. */
  instructions?: string;
  /** Integrações conectadas que o Assistente não usa; servidor antigo não manda. */
  excluded_integrations?: string[];
  /** O que ele acompanha e depois de quantas horas sem resposta vira pendência; servidor antigo não manda. */
  watch_waiting?: boolean; watch_promised?: boolean; watch_hangar?: boolean; watch_owed?: boolean; pending_after_hours?: number;
  /** Canais, pessoas ou e-mails que ele não lê, como o dono escreveu (até `IGNORED_MAX`, cada um até `IGNORED_ITEM_MAX`). */
  ignored?: string[];
  /** Canais do Slack que ele lê por inteiro (até `WATCHED_MAX`); servidor antigo não manda. */
  watched_channels?: AssistantWatchedChannel[];
  /** Quem fala na ligação do número de agente no WhatsApp; servidor antigo não manda (vale `gemini`). */
  call_voice?: 'gemini' | 'codex';
  /** A conta Codex da ligação (o `id` do catálogo, `default` = padrão), obrigatória com `call_voice: 'codex'`. */
  call_voice_account?: string;
  /** Os avisos do Assistente também saem pelo número de agente, fora do horário de silêncio; servidor antigo não manda. */
  whatsapp_notify?: boolean;
  /** O Assistente liga para o dono em pendência urgente; servidor sem o recurso não manda, e a tela esconde a opção. */
  call_owner_urgent?: boolean;
  /** Só leitura aqui: quem grava é `putAssistantWatched` (Configurações › WhatsApp). */
  watched_contacts?: WatchedContact[];
}
/** Espelha `hangar_api::assistant::EngineSlot`. `account`: pasta de config no Claude, id no Codex, nome no Antigravity; `null` = padrão.
 * `model` vazio = o padrão do motor. */
export interface AssistantEngineSlot { provider: 'claude' | 'codex' | 'antigravity'; account: string | null; model: string }
/** Níveis de esforço aceitos em `AssistantSettings.effort` (`hangar_api::assistant::EFFORT_LEVELS`). */
export type AssistantEffort = 'low' | 'medium' | 'high' | 'max';
/** A API em que a configuração ganhou `effort` (`hangar_api::assistant::EFFORT_API`). */
export const ASSISTANT_EFFORT_API = 60;
/** A API em que o Assistente ganhou badge de novidades (`unseen_cards`), lista/ignorar em lote de cartões,
 * substituição por assunto e vencimento de cartões de ação (`hangar_api::assistant::CARDS_INBOX_API`). */
export const ASSISTANT_CARDS_INBOX_API = 59;
/** A API em que as pendências ganharam a lista das abertas, `ask`, `stale` e a resposta à sessão
 * (`hangar_api::assistant::PENDING_INBOX_API`). */
export const ASSISTANT_PENDING_INBOX_API = 68;
/** A API em que o Assistente ganhou a aparência, `/api/assistant/look` (`hangar_api::assistant::LOOK_API`). */
export const ASSISTANT_LOOK_API = 87;
/** A API em que o Assistente segue a personalidade escolhida na aparência. */
export const ASSISTANT_PERSONALITY_API = 88;
/** A API em que o Assistente ganhou `/api/assistant/agenda` (`hangar_api::assistant::AGENDA_API`). */
export const ASSISTANT_AGENDA_API = 89;
/** A API em que a pessoa cria o próprio personagem, com imagem dela ou desenho da IA (`hangar_api::assistant::CHARACTER_API`). */
export const ASSISTANT_CHARACTER_API = 90;
/** Teto da resposta à sessão (`hangar_api::assistant::PENDING_ANSWER_MAX`). */
export const ASSISTANT_ANSWER_MAX = 2000;
/** A API em que `POST /api/assistant/messages` ganhou `mentions` (`hangar_api::assistant::MENTIONS_API`). */
export const ASSISTANT_MENTIONS_API = 58;
/** Teto de menções por mensagem (`hangar_api::assistant::MAX_MENTIONS`). */
export const ASSISTANT_MAX_MENTIONS = 10;
/** A API em que a configuração ganhou `engines` (`hangar_api::assistant::ENGINES_API`). */
export const ASSISTANT_ENGINES_API = 57;
/** `hangar_api::assistant::ENGINES_MAX`. */
export const ASSISTANT_ENGINES_MAX = 8;
/** `integration`: o Slack de onde veio (o que `GET /slack/channels` devolve); sem ela, vale para o Slack em uso. */
export interface AssistantWatchedChannel { id: string; name: string; integration?: string }
/** Um canal de `GET /api/assistant/slack/channels`, para marcar ou desmarcar. */
export interface AssistantSlackChannel { id: string; name: string; is_private?: boolean; num_members?: number | null }
/** O servidor recusa mais canais acompanhados que isso (`hangar_api::assistant::WATCHED_MAX`). */
export const WATCHED_MAX = 10;
/** O servidor marca `configured` e `enabled_at` e ignora `notes` e `beta` (o Beta só muda por `putAssistantBeta`);
 * campo ausente fica como está gravado. */
export type AssistantSettingsInput = Partial<Omit<AssistantSettings, 'configured' | 'enabled_at' | 'notes' | 'watched_contacts'>>;
/** O servidor recusa `instructions` maior que isso (`hangar_api::assistant::MAX_INSTRUCTIONS`). */
export const MAX_INSTRUCTIONS = 2000;
export type AssistantIntegrationLogo = 'gmail' | 'googlecalendar' | 'slack';
export type AssistantIntegrationStatus = 'connected' | 'auth_required' | 'disabled' | 'error' | 'not_connected';
/** Gmail, Google Agenda e Slack vêm sempre (`not_connected` quando o servidor não tem); `readable`: o Assistente lê por ela. */
/** `used`: o dono não a tirou do Assistente; servidor antigo não manda (conta como usada). */
export interface AssistantIntegration {
  id: string; name: string; logo: AssistantIntegrationLogo | null; status: AssistantIntegrationStatus; readable: boolean; used?: boolean;
}
/** Um dia de `GET /api/assistant/overview`, no fuso da máquina. */
export interface AssistantDay {
  date: string; rounds: number; with_news: number; cards: number; cards_accepted: number; sessions_opened: number; cost_usd: number;
}
/** Uma rodada terminada, para a atividade recente. */
export interface AssistantActivity {
  round: string; at: string; trigger: AssistantRoundTrigger; status: AssistantRoundStatus; posted: boolean; summary: boolean;
  cards: number; actions: AssistantCall[]; integrations_read: string[]; sessions_read: number;
}
/** `GET /api/assistant/overview`: 7 dias do mais antigo a hoje e as últimas rodadas, mais novas primeiro. */
export interface AssistantOverview { days: AssistantDay[]; activity: AssistantActivity[] }
/** `GET /api/assistant` (`hangar_api::assistant::Status`). */
export interface AssistantStatus {
  settings: AssistantSettings; machine: string; running: boolean;
  /** Próxima rodada agendada (RFC 3339, UTC), calculada no fuso da máquina dona; `null` fora de `assistantActive` ou sem horário. */
  next_run_at: string | null;
  integrations: AssistantIntegration[];
}

const root = '/api/assistant';
const json = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });
const cardPath = (id: string, action: string) => `${root}/cards/${encodeURIComponent(id)}/${action}`;

export const getAssistant = (server: Server) => apiFetchForServer<AssistantStatus>(server, root);
/** Servidor antigo: 404. */
export const getAssistantOverview = (server: Server) => apiFetchForServer<AssistantOverview>(server, `${root}/overview`);
/** Em ordem crescente: `before` traz as anteriores a ela, `after` as posteriores; sem os dois, as mais novas. */
export function getAssistantMessages(server: Server, opts: { before?: string; after?: string; limit?: number } = {}) {
  const query = new URLSearchParams();
  if (opts.before) query.set('before', opts.before);
  if (opts.after) query.set('after', opts.after);
  if (opts.limit !== undefined) query.set('limit', String(opts.limit));
  const qs = query.toString();
  return apiFetchForServer<{ messages: AssistantMessage[]; pendings?: AssistantPending[] }>(server, `${root}/messages${qs ? `?${qs}` : ''}`);
}
/** As pendências pedidas pelo id (as que não existem ficam de fora); sem ids o servidor responde 400. Servidor antigo: 404.
 * Lê em lotes de `PENDINGS_PER_READ`: o servidor recusa pedido com ids demais. */
export async function getAssistantPendings(server: Server, ids?: readonly string[]): Promise<{ pendings: AssistantPending[] }> {
  const read = (part?: readonly string[]) => apiFetchForServer<{ pendings: AssistantPending[] }>(server,
    `${root}/pendings${part?.length ? `?ids=${part.map(encodeURIComponent).join(',')}` : ''}`);
  if (!ids || ids.length <= PENDINGS_PER_READ) return read(ids);
  const parts = Array.from({ length: Math.ceil(ids.length / PENDINGS_PER_READ) }, (_, i) => ids.slice(i * PENDINGS_PER_READ, (i + 1) * PENDINGS_PER_READ));
  return { pendings: (await Promise.all(parts.map(read))).flatMap((r) => r.pendings) };
}
export const PENDINGS_PER_READ = 200;
/** Todas as abertas, da mais nova para a mais velha (`ASSISTANT_PENDING_INBOX_API`). `held_cards`: os cartões abertos citados
 * por pendência que não está mais aberta; ausente = nenhum. */
export interface OpenAssistantPendings { pendings: AssistantPending[]; held_cards?: string[] }
export const getOpenAssistantPendings = (server: Server) =>
  apiFetchForServer<OpenAssistantPendings>(server, `${root}/pendings?state=open`);
const pendingPath = (id: string, action: string) => `${root}/pendings/${encodeURIComponent(id)}/${action}`;
/** Responde à sessão de `ask` como o dono e fecha a pendência. `reply`: o `ask.reply` da pergunta que o dono viu, para a resposta
 * não cair em outra. O prazo é maior que o padrão: a sessão pode estar noutra máquina. */
export const answerAssistantPending = (server: Server, id: string, text: string, reply: string) =>
  apiFetchForServer<AssistantPending>(server, pendingPath(id, 'answer'), { ...json('POST', { text, reply }), headers: personMessageHeaders(server) }, 30_000);
/** "Já resolvi". */
export const resolveAssistantPending = (server: Server, id: string) =>
  apiFetchForServer<AssistantPending>(server, pendingPath(id, 'resolve'), { method: 'POST' });
/** "Lembrar amanhã" (`tomorrow`: amanhã às 9h no fuso da máquina) ou "Não é prioridade" (`week`: daqui a 7 dias). Mensagem
 * nova da pessoa reabre antes. */
export const snoozeAssistantPending = (server: Server, id: string, until: 'tomorrow' | 'week') =>
  apiFetchForServer<AssistantPending>(server, pendingPath(id, 'snooze'), json('POST', { until }));
/** "Não me avise disso": não volta nem com mensagem nova, e a rodada passa a listar o assunto entre os dispensados. */
export const muteAssistantPending = (server: Server, id: string) =>
  apiFetchForServer<AssistantPending>(server, pendingPath(id, 'mute'), { method: 'POST' });
/** Troca o texto da resposta de um cartão de ação aberto (e o `title` da PM do Help); o servidor monta a `preview` de novo.
 * Sem título o corpo fica só com `text`: o servidor antigo recusa campo que não conhece. */
export const editAssistantCard = (server: Server, id: string, text: string, title?: string) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'edit'), json('POST', title === undefined ? { text } : { text, title }));
/** Desligado: 409 `assistant_disabled`; anexo que não veio de `uploadAssistantFile`: 400 `assistant_attachment_unknown`.
 * Campos vazios ficam de fora do corpo: o servidor antigo recusa campo que não conhece. */
export const postAssistantMessage = (
  server: Server,
  text: string,
  attachments: readonly string[] = [],
  mentions: readonly AssistantSessionMention[] = [],
) => {
  const body: Record<string, unknown> = { text };
  if (attachments.length) body.attachments = attachments;
  if (mentions.length) body.mentions = mentions;
  return apiFetchForServer<AssistantMessage>(server, `${root}/messages`, json('POST', body));
};
/** Sobe um anexo para a conversa do Assistente e devolve o nome publicado, que vai em `postAssistantMessage`.
 * `send`: o envio nativo que lê o arquivo do disco (o `fetch` do app), como no anexo de sessão. Acima do teto do servidor: 413. */
export const uploadAssistantFile = (server: Server, file: { name: string; type: string; size?: number }, body: RequestInit['body'], send?: typeof fetch) =>
  postUpload<{ file: string }>(server, `${root}/uploads`, file, body, send);
/** URL de um anexo do dono; o token vai no cabeçalho (`fileAuthHeader`), nunca na URL. `width` pede miniatura. */
export const assistantUploadUrlNative = (server: Server, file: string, width?: number): string => uploadUrlNativeAt(root, file, server, width);
/** Marca o Assistente como visto até o momento atual (limpa `unseen_cards` em todos os aparelhos). Servidor antigo: 404. */
export const markAssistantSeen = (server: Server, upToSeq?: number) =>
  apiFetchForServer<{ seen_seq: number; open_cards: number; unseen_cards: number }>(
    server,
    `${root}/seen`,
    upToSeq === undefined ? { method: 'POST' } : json('POST', { up_to_seq: upToSeq }),
  );
/** Lista todos os cartões abertos (do mais novo ao mais velho). Servidor antigo: 404. */
export const listOpenAssistantCards = (server: Server) =>
  apiFetchForServer<{ cards: OpenAssistantCard[]; open_cards: number; unseen_cards: number }>(server, `${root}/cards?state=open`);
export interface AssistantBatchDismissResponse {
  dismissal: string;
  cards: AssistantCard[];
  open_cards: number;
  unseen_cards: number;
}
export interface AssistantBatchRestoreResponse {
  cards: AssistantCard[];
  open_cards: number;
  unseen_cards: number;
}
/** Ignora vários cartões abertos (ação e/ou tarefa) sob o mesmo `dismissal`, dividindo no teto por pedido. */
export async function dismissAssistantCardsBatch(
  server: Server,
  ids: readonly string[],
  opts: {
    reason?: AssistantDismissReason;
    dismissal?: string;
    onChunk?: (res: AssistantBatchDismissResponse) => void;
  } = {},
): Promise<AssistantBatchDismissResponse> {
  const dismissal = opts.dismissal ?? newAssistantDismissalId();
  const cards: AssistantCard[] = [];
  let open_cards = 0;
  let unseen_cards = 0;
  for (let i = 0; i < ids.length; i += ASSISTANT_BATCH_CARD_MAX) {
    const chunk = ids.slice(i, i + ASSISTANT_BATCH_CARD_MAX);
    const body: Record<string, unknown> = { ids: chunk, dismissal };
    if (opts.reason) body.reason = opts.reason;
    const res = await apiFetchForServer<AssistantBatchDismissResponse>(
      server,
      `${root}/cards/dismiss-batch`,
      json('POST', body),
    );
    cards.push(...res.cards);
    open_cards = res.open_cards;
    unseen_cards = res.unseen_cards;
    opts.onChunk?.({ dismissal: res.dismissal || dismissal, cards: [...cards], open_cards, unseen_cards });
  }
  return { dismissal, cards, open_cards, unseen_cards };
}
/** Desfaz um descarte em lote (`dismissal`), dividindo no teto por pedido. */
export async function restoreAssistantCardsBatch(
  server: Server,
  ids: readonly string[],
  dismissal: string,
  opts: { onChunk?: (res: AssistantBatchRestoreResponse) => void } = {},
): Promise<AssistantBatchRestoreResponse> {
  const cards: AssistantCard[] = [];
  let open_cards = 0;
  let unseen_cards = 0;
  for (let i = 0; i < ids.length; i += ASSISTANT_BATCH_CARD_MAX) {
    const chunk = ids.slice(i, i + ASSISTANT_BATCH_CARD_MAX);
    const res = await apiFetchForServer<AssistantBatchRestoreResponse>(
      server,
      `${root}/cards/restore-batch`,
      json('POST', { ids: chunk, dismissal }),
    );
    cards.push(...res.cards);
    open_cards = res.open_cards;
    unseen_cards = res.unseen_cards;
    opts.onChunk?.({ cards: [...cards], open_cards, unseen_cards });
  }
  return { cards, open_cards, unseen_cards };
}
/** Cartão que não está aberto: 409 `assistant_card_not_open`, a tela trata como já feito. */
export const hideAssistantCard = (server: Server, id: string, dismissal?: string) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'hide'), dismissal ? json('POST', { dismissal }) : { method: 'POST' });
/** Além do `assistant_card_not_open`, 409 `assistant_card_stale` quando a configuração da integração mudou. `text`: a mensagem
 * que o dono leu na tela, gravada e enviada no mesmo pedido (servidor com `owed`). */
export const approveAssistantCard = (server: Server, id: string, text?: string, timeoutMs?: number) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'approve'), text === undefined ? { method: 'POST' } : json('POST', { text }), timeoutMs);
/** O Aprovar da resposta pelo WhatsApp pessoal só volta com o desfecho do envio, em até 90 s no servidor. */
const WHATSAPP_APPROVE_TIMEOUT_MS = 100_000;
/** O prazo do Aprovar: `source` é a ferramenta do cartão ou a origem da pendência. */
export const approveTimeout = (source: string): number | undefined =>
  source === 'whatsapp_reply' || source === 'whatsapp' ? WHATSAPP_APPROVE_TIMEOUT_MS : undefined;
/** Só depois que a sessão nasceu: cancelar o diálogo não marca o cartão. `session` grava no cartão a sessão aberta e `opened`
 * o que ela abriu de fato. Sem os dois o corpo fica vazio, como o servidor antigo espera. */
export function startAssistantCard(server: Server, id: string, session?: string, opened?: AssistantOpened) {
  const body = { ...(session ? { session } : {}), ...(opened ? { opened } : {}) };
  return apiFetchForServer<AssistantCard>(server, cardPath(id, 'start'), Object.keys(body).length ? json('POST', body) : { method: 'POST' });
}
/** Some com o cartão (`hidden`). `done` resolve a pendência ligada; `never` põe o título entre os que ele não sugere de novo.
 * `dismissal`: o id deste descarte (1 a 64 de `[A-Za-z0-9_-]`), que o Desfazer cita.
 * Cartão que não está aberto: 409 `assistant_card_not_open`. Servidor antigo: 404. */
export const dismissAssistantCard = (server: Server, id: string, reason: AssistantDismissReason, dismissal: string) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'dismiss'), json('POST', { reason, dismissal }));
/** O Desfazer do descarte `dismissal`: o cartão volta a aberto e a pendência que o `done` resolveu reabre. Fora de `hidden`
 * ou com outro descarte no lugar: 409 `assistant_card_not_dismissed`. */
export const restoreAssistantCard = (server: Server, id: string, dismissal: string) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'restore'), json('POST', { dismissal }));
/** "Mandar para": entrega o pedido (título, contexto e links) à `session` (`nome` ou `servidor::nome`, o destino que a tela
 * mostra) e devolve o cartão `sent` (com `session` = quem recebeu), de volta a `open` com o `error` quando a sessão recusa,
 * ou `uncertain` quando pode ter chegado. Durante a entrega o cartão fica `approved`. Cartão que não está aberto: 409
 * `assistant_card_not_open`. */
export const sendAssistantCard = (server: Server, id: string, session: string) =>
  apiFetchForServer<AssistantCard>(server, cardPath(id, 'send'), json('POST', { session }));
/** A versão da API do servidor (`hangar_api::CLIENT_API`); servidor anterior à rota: 1. Sem resposta: `null`. */
export async function getClientApiForServer(server: Server): Promise<number | null> {
  try {
    const read = await apiFetchForServer<{ api?: unknown }>(server, '/api/client-api');
    return typeof read.api === 'number' ? read.api : null;
  } catch (e) {
    return (e as { status?: unknown } | null)?.status === 404 ? 1 : null;
  }
}
/** O `start` com `opened` existe desde esta API; o servidor anterior recusa o corpo (400) com a sessão já criada. */
export const ASSISTANT_OPENED_API = 51;
/** Manda `opened` no `start` só ao servidor que se sabe novo: o de versão não lida pode ser anterior e recusar o corpo. */
export const assistantTakesOpened = (api: number | null) => api !== null && api >= ASSISTANT_OPENED_API;
/** Rodada com mais de 30 dias foi apagada: 404. */
export const getAssistantRound = (server: Server, id: string) => apiFetchForServer<AssistantRound>(server, `${root}/rounds/${encodeURIComponent(id)}`);
export const putAssistantSettings = (server: Server, settings: AssistantSettingsInput) => apiFetchForServer<AssistantSettings>(server, `${root}/settings`, json('PUT', settings));
/** O servidor anterior à API 48 grava o `PUT /settings` como a configuração inteira (campo ausente volta ao padrão: um
 * `{model}` desligaria o Assistente e zeraria os horários). Ele se reconhece pela leitura: não manda `instructions`, que
 * chegou junto com a gravação só dos campos enviados. */
const assistantSettingsReplace = (stored: Pick<AssistantSettings, 'instructions'>) => stored.instructions === undefined;
/** O corpo do `PUT /settings` para a máquina que tem `stored` gravado: só o que muda; na que substitui tudo, o que ela
 * tem com a mudança por cima. */
export function assistantSettingsBody(stored: AssistantSettings, patch: AssistantSettingsInput): AssistantSettingsInput {
  if (!assistantSettingsReplace(stored)) return patch;
  const { enabled, times, weekdays, model, budget_usd } = stored;
  return { enabled, times, weekdays, model, ...(budget_usd === undefined ? {} : { budget_usd }), ...patch };
}
/** Grava só o Beta e devolve o estado da máquina; o `PUT /settings` ignora o campo. Só o dono: 403 `assistant_owner_only`. */
/** Sem Slack ligado ao Assistente: 404 `assistant_slack_missing`; leitura que falha: 503 `assistant_slack_unreadable`. */
/** Até dez páginas do Slack numa chamada só: o prazo padrão de 8 s corta workspace grande. */
export const getAssistantSlackChannels = (server: Server) =>
  apiFetchForServer<{ integration: string; channels: AssistantSlackChannel[]; complete: boolean }>(server, `${root}/slack/channels`, undefined, 30_000);
export const putAssistantBeta = (server: Server, beta: boolean) => apiFetchForServer<AssistantStatus>(server, `${root}/beta`, json('PUT', { beta }));
export const deleteAssistantNote = (server: Server, id: string) => apiFetchForServer<void>(server, `${root}/notes/${encodeURIComponent(id)}`, { method: 'DELETE' });
/** Desligado: 409 `assistant_disabled`. */
export const runAssistant = (server: Server) => apiFetchForServer<void>(server, `${root}/run`, { method: 'POST' });

/** O servidor recusa mensagem com mais anexos que isso (`hangar_api::assistant::MAX_ATTACHMENTS`). */
export const MAX_ATTACHMENTS = 10;

/** A rodada lê pelo app: conectado e com ferramenta de leitura. */
export const readsApp = (app: AssistantIntegration) => app.status === 'connected' && app.readable;

const FEATURED_LOGOS: readonly AssistantIntegrationLogo[] = ['gmail', 'googlecalendar', 'slack'];
/** Gmail, Google Agenda e Slack, nesta ordem e um de cada: com duas contas do mesmo app aparece uma só, a que a rodada
 * lê, senão a conectada, senão a primeira. */
export function featuredApps(apps: readonly AssistantIntegration[]): AssistantIntegration[] {
  const rank = (app: AssistantIntegration) => (readsApp(app) ? 2 : app.status === 'connected' ? 1 : 0);
  return FEATURED_LOGOS.flatMap((logo) => {
    let best: AssistantIntegration | undefined;
    for (const app of apps) if (app.logo === logo && (!best || rank(app) > rank(best))) best = app;
    return best ? [best] : [];
  });
}

/** Ligado e no Beta (`Settings::active`): só assim ele roda, aparece e tem próxima rodada. */
export const assistantActive = (settings: Pick<AssistantSettings, 'enabled' | 'beta'>) => settings.enabled && settings.beta === true;

/** A chave da máquina dona (`hangar_api::assistant::owner_key`): `enabled_at` ausente primeiro, depois o mais antigo,
 * depois o nome da máquina. */
export const assistantOwnerKey = (settings: Pick<AssistantSettings, 'enabled_at'>, machine: string): readonly [string | null, string] =>
  [settings.enabled_at ?? null, machine];

const order = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
function compareOwnerKeys([atA, machineA]: readonly [string | null, string], [atB, machineB]: readonly [string | null, string]) {
  if (atA !== atB) return atA === null ? -1 : atB === null ? 1 : order(atA, atB);
  return order(machineA, machineB);
}

function lowestOwnerKey<T extends { status: AssistantStatus }>(candidates: readonly T[]): T | null {
  let lowest: T | null = null;
  for (const candidate of candidates) {
    const key = assistantOwnerKey(candidate.status.settings, candidate.status.machine);
    if (!lowest || compareOwnerKeys(key, assistantOwnerKey(lowest.status.settings, lowest.status.machine)) < 0) lowest = candidate;
  }
  return lowest;
}

/** Entre as máquinas com o Assistente ativo, a de menor chave; `null` sem nenhuma. */
export const pickOwner = <T extends { status: AssistantStatus }>(candidates: readonly T[]): T | null =>
  lowestOwnerKey(candidates.filter((c) => assistantActive(c.status.settings)));

export interface AssistantPlace { server: Server; status: AssistantStatus }
/** A resposta de uma máquina: `null` é servidor sem o recurso (404); sem `status`, ficou o `error`. */
export type AssistantAnswer = { server: Server; status: AssistantStatus | null } | { server: Server; status?: undefined; error: unknown };

export interface AssistantDiscovery {
  owner: AssistantPlace | null;
  /** Sem resposta útil (rede, prazo, erro do servidor): pode ser a dona, então "nenhuma ligada" não é certo. */
  unknown: Server[];
  /** Cada máquina própria, na ordem da lista. */
  answers: AssistantAnswer[];
}

/** Acha a máquina do Assistente perguntando a cada máquina própria; 404 é servidor sem o recurso, conta como desligado. */
export async function discoverAssistant(servers: readonly Server[]): Promise<AssistantDiscovery> {
  const answers = await Promise.all(ownUpdatableServers(servers).map(async (server): Promise<AssistantAnswer> => {
    try {
      return { server, status: await getAssistant(server) };
    } catch (error) {
      return (error as { status?: unknown } | null)?.status === 404 ? { server, status: null } : { server, error };
    }
  }));
  const owner = pickOwner(answers.flatMap((a) => (a.status ? [{ server: a.server, status: a.status }] : [])));
  return { owner, unknown: answers.flatMap((a) => ('error' in a ? [a.server] : [])), answers };
}

/** A máquina que decide o Beta e recebe o interruptor: a dona; sem dona, a que tem o Assistente ligado mesmo fora do
 * Beta (é ela que rodaria); sem nenhuma, a ativa (ou a primeira própria) entre as que responderam, pela resposta que a
 * descoberta já tem. `null` sem máquina ou quando ela não tem o recurso; sem nenhuma resposta, a falha de leitura sobe. */
export function assistantBetaMachine(found: AssistantDiscovery, activeId: string | null): AssistantPlace | null {
  if (found.owner) return found.owner;
  const enabled = lowestOwnerKey(found.answers.flatMap((a) => (a.status?.settings.enabled ? [{ server: a.server, status: a.status }] : [])));
  if (enabled) return enabled;
  const answered = found.answers.filter((a) => !('error' in a));
  const target = answered.find((a) => a.server.id === activeId) ?? answered[0];
  if (!target) {
    const failed = found.answers.find((a) => 'error' in a);
    if (failed && 'error' in failed) throw failed.error;
    return null;
  }
  return target.status ? { server: target.server, status: target.status } : null;
}

/** Texto da mensagem partido nos links de cartão (`[título](assistant-card:id)`): o resto continua markdown. */
export type AssistantMessagePiece =
  | { kind: 'markdown'; text: string }
  | { kind: 'card'; id: string; title: string; bullet: boolean }
  | { kind: 'why'; text: string };
const CARD_LINK = /\[([^\]\n]+)\]\(assistant-card:([^)\s]+)\)/g;
const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])\s+/;

export const hasCardLinks = (text: string) => text.includes('](assistant-card:');

export const cardLinkIds = (text: string): string[] => [...text.matchAll(CARD_LINK)].map((x) => x[2]);

export function splitCardLinks(text: string): AssistantMessagePiece[] {
  const out: AssistantMessagePiece[] = [];
  let buffer: string[] = [];
  let afterCard = false;
  const flush = () => {
    const chunk = buffer.join('\n').trim();
    if (chunk) out.push({ kind: 'markdown', text: chunk });
    buffer = [];
  };
  for (const line of text.split('\n')) {
    const links = [...line.matchAll(CARD_LINK)];
    if (!links.length) {
      // A linha logo abaixo do item é o motivo dele, até a linha vazia ou o próximo item.
      if (afterCard && line.trim() && !LIST_ITEM.test(line)) { out.push({ kind: 'why', text: line.trim() }); continue; }
      afterCard = false;
      buffer.push(line);
      continue;
    }
    flush();
    const bullet = LIST_ITEM.test(line);
    let rest = line.replace(LIST_ITEM, '');
    for (const link of rest.matchAll(CARD_LINK)) {
      const at = rest.indexOf(link[0]);
      const before = rest.slice(0, at).trim();
      if (before) out.push({ kind: 'markdown', text: before });
      out.push({ kind: 'card', id: link[2], title: link[1], bullet: bullet && !before });
      rest = rest.slice(at + link[0].length);
    }
    if (rest.trim()) out.push({ kind: 'why', text: rest.trim() });
    afterCard = true;
  }
  flush();
  return out;
}

/** A prévia em frase da ação do Hangar: o título sem um dois-pontos e o resto. `null` para a prévia crua (argumentos
 * `chave: valor` de ferramenta sem frase), que segue como código. Mesma regra do desktop: a frase começa com maiúscula. */
export function hangarPreviewParts(preview: string): [string, string] | null {
  if (!/^\p{Lu}/u.test(preview)) return null;
  const cut = preview.indexOf('\n\n');
  if (cut < 0) return preview.includes('\n') ? null : [preview, ''];
  const head = preview.slice(0, cut);
  if (head.includes('\n')) return null;
  return [head.endsWith(':') ? head.slice(0, -1) : head, preview.slice(cut + 2).trim()];
}
