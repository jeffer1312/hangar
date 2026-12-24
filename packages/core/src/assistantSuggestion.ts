// O cartão de sugestão do Assistente: a frase "Abrir no … em … com … na conta …" e a abertura direta, iguais no desktop e no
// celular. A tela só monta os menus; o que vai para o servidor sai daqui.
import { type CreateSessionBody, uniqueSessionName } from './api';
import type { AssistantCard, AssistantOpened, AssistantTaskCard } from './assistant';
import type { ModelOption } from './api';
import { CREATE_SESSION_PROVIDERS, EFFORT_LEVELS, effortLevels } from './sessionOptions';
import type { Provider, SessionInfo } from './types';

/** Um cartão de tarefa já com o id e o estado. */
export type AssistantTaskSuggestion = Extract<AssistantCard, { type: 'task' }>;

/** O último segmento da pasta, que a frase mostra; o caminho inteiro fica no menu. Aceita `/` e `\\` (Windows). */
export function folderLabel(path: string | null | undefined): string {
  const parts = (path ?? '').split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? (path?.startsWith('/') ? '/' : '');
}

/** Quantos cartões seguem abertos e o texto que cabe: "nenhuma", "1 sugestão" ou "N sugestões". */
export const countOpenSuggestions = (cards: readonly (AssistantCard | null | undefined)[]) =>
  cards.filter((c) => c?.state === 'open').length;
export const openCountKind = (n: number): 'none' | 'one' | 'many' => (n <= 0 ? 'none' : n === 1 ? 'one' : 'many');

/** As escolhas da frase, com os campos do que abriu. `machine` `null` = a máquina dona do Assistente; `account` `null` = automática. */
export type AssistantLaunch = { [K in Exclude<keyof AssistantOpened, 'account_auto'>]-?: string | null };
/** As partes da frase que o dono troca, cada uma um botão. `agent` junta agente, modelo e esforço. */
export type AssistantLaunchToken = 'machine' | 'cwd' | 'agent' | 'account';

const clean = (value: string | null | undefined) => (value?.trim() ? value.trim() : null);

/** Os valores iniciais da frase: o que o Assistente sugeriu. */
export const launchFromCard = (card: AssistantTaskCard): AssistantLaunch => ({
  machine: clean(card.machine), cwd: clean(card.cwd), provider: clean(card.provider), model: clean(card.model), effort: clean(card.effort),
  account: clean(card.account),
});

/** As partes trocadas em relação à sugestão, na ordem da frase: elas ganham o ponto e o "voltar à sugestão". */
export function editedFields(initial: AssistantLaunch, current: AssistantLaunch): AssistantLaunchToken[] {
  const same = (k: keyof AssistantLaunch) => clean(initial[k]) === clean(current[k]);
  const out: AssistantLaunchToken[] = [];
  if (!same('machine')) out.push('machine');
  if (!same('cwd')) out.push('cwd');
  if (!same('provider') || !same('model') || !same('effort')) out.push('agent');
  if (!same('account')) out.push('account');
  return out;
}

/** O pedido que a sessão recebe: título, contexto e os links, um por linha (o mesmo do diálogo de Nova sessão). */
export function assistantTaskPrompt(card: Pick<AssistantTaskCard, 'title' | 'context' | 'links'>): string {
  const prompt = `${card.title}\n\n${card.context}`;
  return card.links.length ? `${prompt}\n\n${card.links.join('\n')}` : prompt;
}

const asProvider = (value: string | null): Provider | undefined =>
  CREATE_SESSION_PROVIDERS.find((p) => p === value);

/** Nome da sessão nova: o da pasta (o servidor sugere outro depois, como no diálogo), sem repetir os que existem. */
export const assistantSessionName = (choice: Pick<AssistantLaunch, 'cwd'>, taken: ReadonlySet<string>) =>
  uniqueSessionName(folderLabel(choice.cwd) || 'sessao', new Set(taken));

/** O corpo do `POST /api/sessions` do Iniciar, no servidor dono do Assistente. `ownMachine`: o id dessa máquina; escolher ela
 * (ou `null`) não manda `machine`. Conta automática não manda conta: o servidor escolhe a de mais folga. A padrão do
 * Antigravity escolhida noutra máquina vai como `default`: omitida, lá abriria a primeira da ordem do dono. Esforço só vai ao
 * agente que tem nível (o Kimi não tem). */
export function buildQuickCreateBody(card: AssistantTaskCard, choice: AssistantLaunch, opts: { name: string; ownMachine?: string | null }): CreateSessionBody {
  const provider = asProvider(clean(choice.provider));
  const machine = clean(choice.machine);
  const model = clean(choice.model);
  const effort = clean(choice.effort);
  const account = clean(choice.account);
  const agent = provider ?? 'claude';
  const elsewhere = !!machine && machine !== opts.ownMachine;
  return {
    name: opts.name,
    initial_prompt: assistantTaskPrompt(card),
    ...(clean(choice.cwd) ? { cwd: clean(choice.cwd) } : {}),
    ...(provider ? { provider } : {}),
    ...(model ? { model } : {}),
    ...(effort && (agent === 'codex' || agent === 'antigravity' || agent === 'opencode' || EFFORT_LEVELS[agent]) ? { effort } : {}),
    ...(account && agent === 'claude' ? { config_dir: account } : {}),
    ...(account && agent === 'codex' ? { codex_account: account } : {}),
    ...(account && agent === 'antigravity' && (elsewhere || account !== 'default') ? { config_dir: account } : {}),
    ...(elsewhere ? { machine } : {}),
  };
}

/** A sessão que o `start` grava: `máquina::nome` quando abriu noutra máquina (o mesmo formato do `send_to`), senão `nome`.
 * `machine` `null` ou a própria máquina = esta. */
export function startSessionRef(ownMachine: string | null | undefined, machine: string | null | undefined, name: string): string {
  const where = clean(machine);
  return where && where !== clean(ownMachine) ? `${where}::${name}` : name;
}

/** Os níveis de esforço do menu da frase. O Antigravity aceita os do Claude, embora a Nova sessão não ofereça nenhum. */
export const launchEffortLevels = (provider: string, models: readonly ModelOption[], model: string): readonly string[] =>
  provider === 'antigravity' ? EFFORT_LEVELS.claude : effortLevels(provider, models, model);

/** A resposta da criação de sessão no que o `start` usa: os valores com que ela abriu de fato. `config_dir`: a conta Claude. */
export type CreatedSessionInfo = Pick<SessionInfo, 'cwd' | 'provider' | 'model' | 'effort' | 'codex_account' | 'conta'> & { config_dir?: string | null };

/** A conta em que a sessão nasceu, como as listas a identificam: Claude pelo config dir (`config_dir` da criação ou `conta` =
 * `claude:<dir>` da lista), Codex pelo id da conta. `null` quando a resposta não diz. */
export function sessionAccount(session: Pick<CreatedSessionInfo, 'provider' | 'codex_account' | 'conta' | 'config_dir'>): string | null {
  if (session.provider === 'codex') return clean(session.codex_account);
  if (session.provider === 'antigravity') return clean(session.config_dir);
  const listed = session.conta?.startsWith('claude:') ? clean(session.conta.slice('claude:'.length)) : null;
  return (session.provider ?? 'claude') === 'claude' ? clean(session.config_dir) ?? listed : listed;
}

/** O que vai no `start` depois da criação: o que a sessão criada diz que abriu (a conta real quando foi automática, a pasta, o
 * modelo e o esforço do padrão salvo), com o que a frase pediu onde a resposta não diz. */
export function openedFromLaunch(choice: AssistantLaunch, session?: CreatedSessionInfo | null): AssistantOpened {
  return {
    machine: clean(choice.machine),
    cwd: clean(session?.cwd) ?? clean(choice.cwd),
    provider: clean(session?.provider) ?? clean(choice.provider),
    model: clean(session?.model) ?? clean(choice.model),
    effort: clean(session?.effort) ?? clean(choice.effort),
    account: (session ? sessionAccount(session) : null) ?? clean(choice.account),
    account_auto: clean(choice.account) === null,
  };
}
