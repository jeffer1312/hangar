import { apiFetchForServer } from './api';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';

/**
 * O que a pessoa já viu do tour e das dicas: o formato do `/api/tour-progress`, o mesmo do nativo
 * (`desktop-native/src/tour/state.rs`). A junção nunca desfaz o que algum aparelho já viu.
 */
export type TourOutcome = 'skipped' | 'done';
export interface TourSwitch { on: boolean; at: string }
export interface TourProgress { tour?: TourOutcome | null; tips?: string[]; tips_off?: TourSwitch | null }

/** `tour` do contrato é o do tour do PC: o do celular vai em `tips`, que é união e nunca desfaz. */
export const MOBILE_TOUR_DONE = 'mobile-tour:done';
export const MOBILE_TOUR_SKIPPED = 'mobile-tour:skipped';
const MOBILE_TIP_PREFIX = 'mobile-tip:';

const instant = (s: TourSwitch | null | undefined) => {
  const t = s ? Date.parse(s.at) : NaN;
  return Number.isNaN(t) ? null : t;
};

/** A ordem é a da junção: `done` vence `skipped`, e nada perde para os dois. */
const rank = (o: TourOutcome | null | undefined) => (o === 'done' ? 2 : o === 'skipped' ? 1 : 0);

export function mergeTourProgress(a: TourProgress, b: TourProgress): TourProgress {
  const tour = rank(b.tour) > rank(a.tour) ? b.tour : a.tour;
  const tips = [...new Set([...(a.tips ?? []), ...(b.tips ?? [])])].sort();
  let tipsOff = a.tips_off ?? null;
  if (b.tips_off) {
    const ours = instant(tipsOff);
    const theirs = instant(b.tips_off);
    if (!tipsOff || (theirs !== null && (ours === null || theirs > ours))) tipsOff = b.tips_off;
  }
  return { tour: tour ?? null, tips, tips_off: tipsOff };
}

export function sameTourProgress(a: TourProgress, b: TourProgress): boolean {
  const x = mergeTourProgress(a, {});
  const y = mergeTourProgress(b, {});
  return x.tour === y.tour && x.tips!.join('\n') === y.tips!.join('\n')
    && (x.tips_off?.on ?? null) === (y.tips_off?.on ?? null) && (x.tips_off?.at ?? null) === (y.tips_off?.at ?? null);
}

export function mobileTourOutcome(p: TourProgress): TourOutcome | null {
  const tips = p.tips ?? [];
  if (tips.includes(MOBILE_TOUR_DONE)) return 'done';
  if (tips.includes(MOBILE_TOUR_SKIPPED)) return 'skipped';
  return null;
}

export const tourTipsOff = (p: TourProgress) => p.tips_off?.on === true;
export const mobileTipKey = (id: string) => MOBILE_TIP_PREFIX + id;
export const tourTipSeen = (p: TourProgress, id: string) => (p.tips ?? []).includes(mobileTipKey(id));

/** O que acrescentar ao visto: o PUT manda só isto, e o servidor junta. */
export const seenTip = (id: string): TourProgress => ({ tips: [mobileTipKey(id)] });
export const seenTour = (outcome: TourOutcome): TourProgress =>
  ({ tips: [outcome === 'done' ? MOBILE_TOUR_DONE : MOBILE_TOUR_SKIPPED, mobileTourVersionMark(MOBILE_OVERVIEW_VERSION)] });
export const tipsSwitch = (on: boolean, now: Date = new Date()): TourProgress => ({ tips_off: { on, at: now.toISOString() } });

/** A versão da visão geral: quem viu uma anterior recebe só os passos com `since` maior. */
export const MOBILE_OVERVIEW_VERSION = 2;
const VERSION_PREFIX = 'mobile-tour-version:';
export const mobileTourVersionMark = (version: number) => VERSION_PREFIX + version;

/** A maior versão da visão geral já vista; o tour visto antes das versões conta como a primeira. */
export function mobileTourVersion(p: TourProgress): number {
  const marks = (p.tips ?? []).filter((t) => t.startsWith(VERSION_PREFIX)).map((t) => Number(t.slice(VERSION_PREFIX.length))).filter(Number.isInteger);
  if (marks.length) return Math.max(...marks);
  return mobileTourOutcome(p) === null ? 0 : 1;
}

/** Depois de um "Entendi", a próxima dica espera este tempo: várias seguidas viravam uma fila de balões. */
export const MOBILE_TIP_GAP_MS = 120_000;

export type TourNeed = 'sessions' | 'none';
/** A tela onde a peça mora: a inicial (lista) ou a conversa. */
export type TourScreen = 'home' | 'chat' | 'settings';
/**
 * `route`: a dica oferece abrir a tela da peça, além de dispensar. `since`: a versão da visão geral em que o passo
 * entrou (sem ele, a primeira). `action`: a ação que faz o passo andar, quando não é a de mesmo id.
 */
export interface TourStep { id: string; anchor: string; need: TourNeed; screen: TourScreen; route?: string; since?: number; action?: string }

/** A visão geral, que abre sozinha: uma parada por peça da tela inicial; `anchor` é a peça que o balão aponta. */
const NEW_STEP: TourStep = { id: 'new', anchor: 'home-new', need: 'none', screen: 'home' };
const SEARCH_STEP: TourStep = { id: 'search', anchor: 'list-search', need: 'none', screen: 'home' };

export const MOBILE_TOUR: readonly TourStep[] = [
  NEW_STEP,
  { id: 'sessions', anchor: 'session-row', need: 'sessions', screen: 'home', action: 'menu' },
  SEARCH_STEP,
  { id: 'tours', anchor: 'home-more', need: 'none', screen: 'home', since: 2 },
];

/** Os tours. Só a visão geral abre sozinha e grava o visto; os de área abrem pela folha Tours e não gravam nada. */
export type MobileTourId = 'overview' | 'list' | 'conversation';
export type MobileTourArea = Exclude<MobileTourId, 'overview'>;

const AREA_STEPS: Record<MobileTourArea, readonly TourStep[]> = {
  list: [
    NEW_STEP,
    { id: 'menu', anchor: 'session-row', need: 'sessions', screen: 'home' },
    SEARCH_STEP,
    { id: 'row-layout', anchor: 'row-layout', need: 'none', screen: 'home' },
  ],
  conversation: [
    { id: 'attach', anchor: 'composer-attach', need: 'none', screen: 'chat' },
    { id: 'dictation', anchor: 'composer-mic', need: 'none', screen: 'chat' },
    { id: 'model', anchor: 'composer-model', need: 'none', screen: 'chat' },
    { id: 'media', anchor: 'chat-more', need: 'none', screen: 'chat' },
    { id: 'session-description', anchor: 'session-description', need: 'none', screen: 'chat' },
  ],
};

/** Dicas próprias, fora do tour: cada uma aparece uma vez, quando a peça dela surge na tela. */
export const MOBILE_TIPS: readonly TourStep[] = [
  { id: 'presentation', anchor: 'presentation-open', need: 'none', screen: 'chat' },
  { id: 'settings-tutorials', anchor: 'settings-tutorials', need: 'none', screen: 'settings' },
  { id: 'settings-groups', anchor: 'settings-groups', need: 'none', screen: 'settings' },
  { id: 'project-folders', anchor: 'settings-project-folders', need: 'none', screen: 'settings' },
  { id: 'heavy-commands', anchor: 'settings-heavy-commands', need: 'none', screen: 'settings' },
  { id: 'api-keys', anchor: 'settings-api-keys', need: 'none', screen: 'settings' },
  { id: 'resource-catalog', anchor: 'settings-resource-catalog', need: 'none', screen: 'settings' },
  { id: 'media', anchor: 'chat-more', need: 'none', screen: 'chat' },
  // Esconder os resumos mora no ⋯, e as marcas das próprias mensagens só aparecem ao rolar.
  { id: 'tool-summary', anchor: 'chat-more', need: 'none', screen: 'chat' },
  { id: 'connect-email', anchor: 'connect-email', need: 'none', screen: 'settings' },
  { id: 'connect-phones', anchor: 'connect-phones', need: 'none', screen: 'settings' },
  { id: 'connect-delete-account', anchor: 'connect-delete-account', need: 'none', screen: 'settings' },
  { id: 'row-layout', anchor: 'row-layout', need: 'none', screen: 'home', route: '/row-layout' },
  // Toque longo no cabeçalho do grupo abre a etiqueta: gesto que ninguém descobre sozinho.
  { id: 'group-tag', anchor: 'group-header', need: 'none', screen: 'home' },
  // Os chips de filtro só nascem com a opção ligada: quem liga ainda não sabe que tocar filtra.
  { id: 'filter-chips', anchor: 'filter-chips', need: 'none', screen: 'home' },
  // A linha sob o nome parece só texto: ninguém adivinha que tocar nela edita a descrição.
  { id: 'session-description', anchor: 'session-description', need: 'none', screen: 'chat' },
  { id: 'codex-hooks', anchor: 'codex-hooks', need: 'none', screen: 'settings' },
  { id: 'week-limit', anchor: 'costs-week-limit', need: 'none', screen: 'settings' },
  // O botão da conta parece só mais um detalhe do cartão: a dica diz que ele recorta a página inteira.
  { id: 'costs-week-renewal', anchor: 'costs-week-renewal', need: 'none', screen: 'settings' },
  // "Limite das contas" mora atrás do seletor do Comparar: sem a dica, parece só outro jeito de ver o mesmo gráfico.
  { id: 'costs-limit-compare', anchor: 'costs-limit-compare', need: 'none', screen: 'settings' },
  // A troca automática entre agentes fica na seção Servidor das configurações.
  { id: 'limit_switch', anchor: 'settings-limit-switch', need: 'none', screen: 'settings' },
  // Toque longo na conta abre a ordem dela: gesto que ninguém descobre sozinho.
  { id: 'account-order', anchor: 'account-order', need: 'none', screen: 'settings' },
  // Medir parece um teste do microfone: a dica diz que compara o tempo dos modelos.
  { id: 'transcription-models', anchor: 'transcription-models', need: 'none', screen: 'settings' },
  { id: 'assistant-engines', anchor: 'settings-assistant-engines', need: 'none', screen: 'settings' },
  { id: 'memory-habits', anchor: 'settings-memory-habits', need: 'none', screen: 'settings' },
  { id: 'memory-team', anchor: 'settings-memory-team', need: 'none', screen: 'settings' },
  { id: 'memory-first-prompt', anchor: 'settings-memory-first-prompt', need: 'none', screen: 'settings' },
  { id: 'memory-each-message', anchor: 'settings-memory-each-message', need: 'none', screen: 'settings' },
  { id: 'memory-sync', anchor: 'settings-memory-sync', need: 'none', screen: 'settings' },
  { id: 'memory-semantic', anchor: 'settings-memory-semantic', need: 'none', screen: 'settings' },
  { id: 'private-memory', anchor: 'settings-private-memory', need: 'none', screen: 'settings' },
  // O limite só aparece quando a conversa compacta: é a hora em que a pessoa quer saber que dá para mudar.
  { id: 'compact-limit', anchor: 'compact-limit', need: 'none', screen: 'chat' },
  // Os botões de letra parecem enfeite da resposta: a dica diz que tocar responde.
  { id: 'lettered-answers', anchor: 'lettered-answers', need: 'none', screen: 'chat' },
  // A conta do Google adicional só se escolhe ao abrir a sessão: a dica aponta a escolha na criação.
  { id: 'agy-account', anchor: 'create-agy-account', need: 'none', screen: 'home' },
  // Os anéis parecem enfeite da marca: a dica diz o que medem e que tocar abre o resumo.
  { id: 'health-icon', anchor: 'health-icon', need: 'none', screen: 'home' },
  // A Empresa fica em Configurações › Empresa para convidar colegas sem copiar links.
  { id: 'company', anchor: 'settings-company', need: 'none', screen: 'settings' },
  // O cartão de antes e depois parece só um resumo: a dica diz que tocar abre a comparação.
  { id: 'visual-card', anchor: 'visual-card', need: 'none', screen: 'chat' },  // O ícone de pessoas no topo só aparece com convite: a dica diz que o número vermelho espera resposta.
  { id: 'company-invites', anchor: 'company-invites', need: 'none', screen: 'home' },
  // O selo do par parece só um rótulo: ninguém adivinha que tocar troca o acesso.
  { id: 'pair-access', anchor: 'pair-access', need: 'none', screen: 'chat' },
  // Webhooks pelo Hangar Connect: URL pública fixa para portas locais sem ngrok.
  { id: 'webhooks', anchor: 'settings-webhooks', need: 'none', screen: 'settings' },
  // A página é mais uma linha em Integrações e extensões: ninguém procura ali que o Muse ou o ChatGPT podem usar o Hangar.
  { id: 'outside_apps', anchor: 'settings-outside-apps', need: 'none', screen: 'settings' },
  // A lista de Máquinas passou a dizer qual é a principal: a dica conta o que ela leva sozinha e o que espera o toque.
  { id: 'main-machine', anchor: 'settings-main-machine', need: 'none', screen: 'settings' },
  // O relógio na linha parece só a hora: a dica diz que é a tarefa agendada e onde abri-la.
  { id: 'scheduled-badge', anchor: 'scheduled-badge', need: 'none', screen: 'home' },
  // O filtro de máquina só aparece com mais de uma máquina ligada.
  { id: 'scheduled-machines', anchor: 'scheduled-machines', need: 'none', screen: 'settings' },
  // O gatilho por webhook mora dentro do editor: a dica aponta o botão que o abre.
  { id: 'scheduled-webhook', anchor: 'scheduled-new', need: 'none', screen: 'settings' },
  // Mudar de máquina mora no ⋯ da conversa: só aparece para quem tem outra máquina no app.
  { id: 'session-machine-move', anchor: 'chat-machine-move', need: 'none', screen: 'chat' },
  // Os anéis da lateral também servem para trocar a máquina exibida.
  { id: 'status-machines', anchor: 'status-machines', need: 'none', screen: 'settings' },
  { id: 'status-tabs', anchor: 'status-tabs', need: 'none', screen: 'settings' },
  // Os MCPs que os agentes já usam ficam numa seção que ninguém procura dentro de Integrações.
  { id: 'integrations-found', anchor: 'settings-integrations-found', need: 'none', screen: 'settings' },
  // O Slack de um clique é mais um cartão no catálogo: sem a dica, quem já usa Integrações não o nota.
  { id: 'slack-app', anchor: 'settings-integrations-slack', need: 'none', screen: 'settings' },
  // Gmail, Drive e Agenda de um clique ficam ao lado dos "(projeto próprio)": a dica aponta o Gmail, o primeiro deles.
  { id: 'google-app', anchor: 'settings-integrations-google', need: 'none', screen: 'settings' },
  // As integrações das outras máquinas moram numa seção nova no meio da página: quem já usa Integrações não a nota.
  { id: 'integrations-remote', anchor: 'settings-integrations-remote', need: 'none', screen: 'settings' },
  // O botão da foto mora dentro da Empresa: quem já tem a empresa não volta à dica dela.
  { id: 'company-photo', anchor: 'settings-company-photo', need: 'none', screen: 'settings' },
  // Nova pasta mora no menu da pasta do título, que abre numa camada acima do balão: a dica aponta a pasta.
  { id: 'new-folder', anchor: 'create-folder', need: 'none', screen: 'home' },
  // O botão do Assistente é só a marca, sem nome: a dica diz o que ele faz e o que o número conta.
  { id: 'assistant', anchor: 'home-assistant', need: 'none', screen: 'home' },
  // A paleta é só um ícone no alto do Assistente: a dica diz o que ela muda e que segurar arrasta a peça. `settings`, sem passo de tour.
  { id: 'assistant-look', anchor: 'assistant-look', need: 'none', screen: 'settings' },
  // O número de agente mora no seletor "Número" de WhatsApp: quem já usa o pessoal não o nota.
  { id: 'whatsapp-numbers', anchor: 'settings-whatsapp-numbers', need: 'none', screen: 'settings' },
  // A Bancada de agentes é mais uma linha em Configurações › Agentes: quem já passou por lá não a nota.
  { id: 'bench', anchor: 'settings-bench', need: 'none', screen: 'settings' },
  // O duelo começa no computador: a dica diz que o voto pode ser daqui.
  { id: 'bench-duel', anchor: 'bench-duel', need: 'none', screen: 'settings' },
  // A caixa parece a de uma conversa: a dica diz que o pedido vai para vários agentes.
  { id: 'bench-request', anchor: 'bench-request', need: 'none', screen: 'settings' },
  // O modo noite mora no ⋯ da inicial (no tablet, na lua da barra): ninguém procura ali o que faz as sessões seguirem sozinhas.
  { id: 'night', anchor: 'home-night', need: 'none', screen: 'home' },
  // A escolha mora em Detalhes, dentro da folha da voz, que cobre o balão: a dica aponta o botão que a abre.
  { id: 'voice-providers', anchor: 'home-voice', need: 'none', screen: 'home' },
  // Só existe durante a chamada, na lista e na conversa. `settings`, sem passo de tour: senão a orbe diria ao tour que a pessoa está na
  // tela de um passo quando não está.
  { id: 'voice-orb', anchor: 'voice-orb', need: 'none', screen: 'settings' },
  // A linha do subagente parece só o andamento: a dica diz que tocar abre a conversa dele.
  { id: 'subagent-group', anchor: 'subagent-group', need: 'none', screen: 'chat' },
];

/** Dica nascida de um passo que não cabia na hora: id próprio para não se confundir com as dicas. */
export const stepTipId = (step: TourStep) => `tour-${step.id}`;

/** Peças que só existem na tela inicial em modo lista: no modo nova conversa (e no tablet) elas não aparecem. */
const LIST_ANCHORS = new Set(['home-new', 'session-row', 'list-search']);
/** `tablet`: a tela inicial do tablet, sem a lista e sem a barra de cima do celular (o ⋯). */
export type TourHomeMode = 'sessions' | 'newConversation' | 'tablet';
const PHONE_BAR_ANCHORS = new Set(['home-more']);

const fits = (step: TourStep, sessions: number, home: TourHomeMode) =>
  (home === 'sessions' || !LIST_ANCHORS.has(step.anchor)) && (home !== 'tablet' || !PHONE_BAR_ANCHORS.has(step.anchor))
  && (step.need !== 'sessions' || sessions > 0);

/**
 * Planeja a visão geral com o número de sessões lido e o modo da tela inicial. Passo sem a condição, ou
 * cuja peça não existe no modo atual, sai e vira dica, oferecida quando a peça aparecer.
 */
export function planMobileTour(sessions: number, home: TourHomeMode = 'sessions'): { steps: TourStep[]; tips: TourStep[] } {
  const steps = mobileOverviewSteps(sessions, home);
  const tips = MOBILE_TOUR.filter((step) => !steps.includes(step)).map((step) => ({ ...step, id: stepTipId(step) }));
  return { steps, tips: [...tips, ...MOBILE_TIPS] };
}

export const mobileOverviewSteps = (sessions: number, home: TourHomeMode = 'sessions'): TourStep[] =>
  MOBILE_TOUR.filter((step) => fits(step, sessions, home));

/** Os passos de um tour de área que cabem agora; o que não cabe só fica de fora. */
export const mobileAreaSteps = (which: MobileTourArea, sessions: number, home: TourHomeMode = 'sessions'): TourStep[] =>
  AREA_STEPS[which].filter((step) => fits(step, sessions, home));

/**
 * Uma volta do tour: o passo na tela e se algum foi feito pela ação (o fim grava `done`) ou só pulado.
 * `fresh`: a visão geral de quem já a viu, só com os passos novos.
 */
export interface TourRun { which: MobileTourId; fresh: boolean; steps: TourStep[]; index: number | null; doneAny: boolean }

export type TourChoice = 'next' | 'back' | 'skipTour';

export const startTourRun = (steps: TourStep[], which: MobileTourId = 'overview', fresh = false): TourRun =>
  ({ which, fresh, steps, index: steps.length ? 0 : null, doneAny: false });

/**
 * A volta da visão geral: nunca vista (ou "Ver o tour de novo") mostra tudo; vista numa versão anterior, só os
 * passos que entraram depois dela; vista na versão atual, nenhuma.
 */
export function overviewRun(steps: TourStep[], progress: TourProgress, replay: boolean): TourRun | null {
  if (replay || mobileTourOutcome(progress) === null) return startTourRun(steps);
  const version = mobileTourVersion(progress);
  const fresh = steps.filter((step) => (step.since ?? 1) > version);
  return fresh.length ? startTourRun(fresh, 'overview', true) : null;
}

/** Fim da volta: `outcome` é o que gravar; `null` = ainda andando ou adiado. */
export interface RunStep { run: TourRun; outcome: TourOutcome | null }

function advance(run: TourRun, doneAny: boolean): RunStep {
  const next = run.index === null ? null : run.index + 1;
  if (next === null || next >= run.steps.length) return { run: { ...run, index: null, doneAny }, outcome: doneAny ? 'done' : 'skipped' };
  return { run: { ...run, index: next, doneAny }, outcome: null };
}

/** A pessoa fez a ação do passo: só o passo na tela anda. */
export function runAction(run: TourRun, stepId: string): RunStep {
  const step = run.index === null ? null : run.steps[run.index];
  if (!step || (step.action ?? step.id) !== stepId) return { run, outcome: null };
  return advance(run, true);
}

export function runChoice(run: TourRun, choice: TourChoice): RunStep {
  if (run.index === null) return { run, outcome: null };
  if (choice === 'next') return advance(run, run.doneAny);
  if (choice === 'back') return { run: run.index > 0 ? { ...run, index: run.index - 1 } : run, outcome: null };
  return { run: { ...run, index: null }, outcome: run.doneAny ? 'done' : 'skipped' };
}

export const runStep = (run: TourRun): TourStep | null => (run.index === null ? null : run.steps[run.index] ?? null);

/**
 * A pessoa está na tela do passo (outra peça dela está à vista) e a peça dele não: ela não vai aparecer
 * (sessões ocultas, grupo recolhido, linha fora da rolagem). Fora da tela do passo, ele só espera.
 */
export function stepStalled(step: TourStep, onScreen: ReadonlySet<string>): boolean {
  if (onScreen.has(step.anchor)) return false;
  return screenVisible(step, onScreen);
}

/** Alguma outra peça da tela do passo está à vista: a pessoa está na tela dele. */
const screenVisible = (step: TourStep, onScreen: ReadonlySet<string>) =>
  ALL_STEPS.some((other) => other.screen === step.screen && other.anchor !== step.anchor && onScreen.has(other.anchor));

const ALL_STEPS = [...MOBILE_TOUR, ...Object.values(AREA_STEPS).flat(), ...MOBILE_TIPS];

/**
 * Passo travado na própria tela (`stepStalled`): sai da volta e a volta segue no próximo passo. O da visão geral
 * vira dica que espera a peça; o de área só sai. Fora da tela dele nada muda: o passo da conversa espera a conversa abrir.
 */
export function runDropStep(run: TourRun, onScreen: ReadonlySet<string>): RunStep & { tip: TourStep | null } {
  const step = runStep(run);
  if (!step || run.index === null || !stepStalled(step, onScreen)) return { run, outcome: null, tip: null };
  const steps = run.steps.filter((_, i) => i !== run.index);
  const index = run.index < steps.length ? run.index : null;
  const outcome: TourOutcome | null = index === null ? (run.doneAny ? 'done' : 'skipped') : null;
  return { run: { ...run, steps, index }, outcome, tip: run.which === 'overview' ? { ...step, id: stepTipId(step) } : null };
}

/** A dica a oferecer agora: a primeira cuja peça está na tela e que ainda não foi vista. */
export function nextTip(tips: readonly TourStep[], onScreen: ReadonlySet<string>, progress: TourProgress): TourStep | null {
  if (tourTipsOff(progress)) return null;
  return tips.find((tip) => onScreen.has(tip.anchor) && !tourTipSeen(progress, tip.id)) ?? null;
}

/** O que o balão mostra agora. */
export type TourTarget = { kind: 'step'; step: TourStep; n: number; total: number; fresh: boolean } | { kind: 'tip'; step: TourStep };

/**
 * Passo pendente com a peça na tela vence; fora da tela ele espera, e as dicas também, até
 * `stalled` (a peça sumiu por tempo demais): aí as dicas voltam a aparecer enquanto ele espera. `tipsHeld`: o
 * intervalo depois do último "Entendi" (`MOBILE_TIP_GAP_MS`) ainda corre.
 */
export function tourTarget(run: TourRun | null, tips: readonly TourStep[], onScreen: ReadonlySet<string>, progress: TourProgress, stalled: boolean, tipsHeld = false): TourTarget | null {
  const step = run ? runStep(run) : null;
  if (step && run?.index != null) {
    if (onScreen.has(step.anchor)) return { kind: 'step', step, n: run.index + 1, total: run.steps.length, fresh: run.fresh };
    // Na tela do passo ele segura as dicas até virar dica; noutra tela, as dicas dela aparecem enquanto ele espera.
    if (!stalled && screenVisible(step, onScreen)) return null;
  }
  if (tipsHeld) return null;
  const tip = nextTip(tips, onScreen, progress);
  return tip ? { kind: 'tip', step: tip } : null;
}

/** Lista de cada máquina do dono: só conta sessões quando todas responderam, fora as que estão em queda. */
export function tourListsReady(buckets: readonly { loaded: boolean; error: string | null; server: { invite?: unknown } }[]): boolean {
  const own = buckets.filter((b) => !b.server.invite);
  // Só convites: não há máquina própria para esperar; a primeira lista lida basta.
  if (own.length === 0) return buckets.some((b) => b.loaded);
  return own.some((b) => b.loaded) && own.every((b) => b.loaded || b.error !== null);
}

/** `GET`/`PUT /api/tour-progress`. Servidor sem a rota (404/405): `null`. */
export async function tourProgressFor(s: Server, patch?: TourProgress, fetcher?: typeof fetch): Promise<TourProgress | null> {
  const init: RequestInit | undefined = patch ? { method: 'PUT', body: JSON.stringify(patch) } : undefined;
  try {
    return await apiFetchForServer<TourProgress>(s, '/api/tour-progress', init, 15000, true, fetcher);
  } catch (e) {
    if (isMissingRoute(e)) return null;
    throw e;
  }
}
