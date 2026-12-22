import { create } from 'zustand';
import {
  MOBILE_TIP_GAP_MS, MOBILE_TIPS, errorClass, mergeTourProgress, mobileAreaSteps, overviewRun, planMobileTour, registrarDiag, runAction, runChoice, runDropStep, sameTourProgress, seenTip, seenTour,
  startTourRun, tipsSwitch, tourTipSeen, tourProgressFor, type MobileTourArea, type Server, type TourChoice, type TourHomeMode, type TourProgress, type TourRun, type TourStep,
} from '@hangar/core';
import { prefs } from '../../stores/prefs';
import { ownServers, useServers } from '../../stores/servers';
import { DEMO_BASE_URL } from '../../net/demo';
import { haptic } from '../../ui/haptics';
import { listenTourActions, publishTips, useAnchors, type TipPage } from './anchors';
import type { TipRun } from './tipRun';

const KEY = 'tour.progress.v1';

function loadLocal(): TourProgress {
  try {
    const raw = prefs.getString(KEY);
    return raw ? mergeTourProgress(JSON.parse(raw) as TourProgress, {}) : {};
  } catch { return {}; }
}

function saveLocal(progress: TourProgress) {
  // Sem gravar, o servidor ainda guarda: a próxima abertura junta de lá.
  try { prefs.set(KEY, JSON.stringify(progress)); } catch { /* fica só na memória */ }
}

interface TourState {
  progress: TourProgress;
  /** Ao menos um servidor respondeu ao visto: antes disso o tour já visto noutro aparelho reapareceria (offline também). */
  synced: boolean;
  /** A volta do tour já foi planejada nesta abertura; as dicas podem existir antes dela. */
  planned: boolean;
  /** "Ver o tour de novo" pedido e ainda não planejado. */
  replay: boolean;
  run: TourRun | null;
  tips: TourStep[];
  /** Correndo o intervalo depois de uma dica, ou da sequência de uma página (`MOBILE_TIP_GAP_MS`): a próxima espera. */
  tipsHeld: boolean;
  /** A sequência de dicas da página em foco. */
  tipRun: TipRun | null;
}

export const useTour = create<TourState>(() => ({
  progress: loadLocal(), synced: false, planned: false, replay: false, run: null, tips: [], tipsHeld: false, tipRun: null,
}));

const servers = (): Server[] => ownServers(useServers.getState().servers).filter((s) => !s.disabled && s.baseUrl !== DEMO_BASE_URL);

const failed = (code: string, e: unknown) =>
  registrarDiag({ evento: 'tour.sync_failed', nivel: 'aviso', codigo: code, classe: errorClass(e), detalhe: e instanceof Error ? e.message : String(e) });

function push(patch: TourProgress) {
  for (const server of servers()) tourProgressFor(server, patch).catch((e: unknown) => failed('tour_progress_put_failed', e));
}

function record(patch: TourProgress) {
  const progress = mergeTourProgress(useTour.getState().progress, patch);
  useTour.setState({ progress });
  saveLocal(progress);
  push(patch);
}

let running: Promise<void> | null = null;
let queued: Promise<void> | null = null;

/**
 * Junta o visto de cada servidor do dono com o deste aparelho e devolve a cada um o que faltava nele.
 * Pedido com outra rodada em voo não se perde: uma rodada a mais roda depois dela (servidor novo, volta da rede).
 */
export function syncTour(): Promise<void> {
  if (!running) {
    running = syncRound()
      .catch((e: unknown) => failed('tour_progress_sync_failed', e))
      .finally(() => { running = null; });
    return running;
  }
  queued ??= running.then(() => { queued = null; return syncTour(); });
  return queued;
}

async function syncRound(): Promise<void> {
  const { ready, vaultReadable } = useServers.getState();
  const own = servers();
  const reads = await Promise.allSettled(own.map(async (server) => ({ server, remote: await tourProgressFor(server) })));
  let progress = useTour.getState().progress;
  // Cofre lido sem máquina própria (demonstração, só convite): não há visto noutro lugar para esperar.
  let answered = own.length === 0 && ready && vaultReadable;
  for (const read of reads) {
    if (read.status === 'rejected') failed('tour_progress_get_failed', read.reason);
    else {
      answered = true;
      if (read.value.remote) progress = mergeTourProgress(progress, read.value.remote);
    }
  }
  // Sem nenhuma resposta o visto continua desconhecido: o tour espera, e a próxima chamada tenta de novo.
  useTour.setState(answered ? { progress, synced: true } : { progress });
  saveLocal(progress);
  for (const read of reads) {
    if (read.status !== 'fulfilled' || !read.value.remote) continue;
    const { server, remote } = read.value;
    if (!sameTourProgress(mergeTourProgress(remote, progress), remote)) {
      tourProgressFor(server, progress).catch((e: unknown) => failed('tour_progress_put_failed', e));
    }
  }
}

/**
 * Planeja com as listas lidas e o modo da tela inicial. Sem o visto dos servidores nada é planejado,
 * nem dica; tudo espera ele chegar. O tour já visto (ou pulado) só deixa as dicas.
 */
export function planTour(sessions: number, home: TourHomeMode = 'sessions') {
  const { progress, planned, synced, replay, run: current } = useTour.getState();
  if (planned) return;
  const { steps, tips } = planMobileTour(sessions, home);
  // Sem o visto dos servidores, nem dica: quem já a viu ou desligou noutro aparelho a veria de novo.
  if (!synced && !replay) return;
  // Tour de área pedido antes do primeiro plano segue na tela.
  const run = current && current.which !== 'overview' && current.index !== null ? current : overviewRun(steps, progress, replay);
  useTour.setState({ planned: true, replay: false, run, tips });
}

function settle(next: { run: TourRun; outcome: TourProgress['tour'] }, before?: TourRun) {
  // O passo de área que também é dica (mídia, descrição, linhas) já foi mostrado: a dica não repete logo depois.
  const shown = before && before.which !== 'overview' && before.index !== null && next.run.index !== before.index ? before.steps[before.index] : null;
  if (shown && MOBILE_TIPS.some((t) => t.id === shown.id) && !tourTipSeen(useTour.getState().progress, shown.id)) record(seenTip(shown.id));
  useTour.setState({ run: next.run });
  if (next.outcome === 'done') haptic.success();
  // Só a visão geral grava o visto; o tour de área pode ser repetido quantas vezes a pessoa quiser.
  if (next.outcome && next.run.which === 'overview') record(seenTour(next.outcome));
}

/** A pessoa fez a ação de um passo (segurou a sessão, tocou na busca…): só o passo na tela anda. */
export function tourAction(stepId: string) {
  const { run } = useTour.getState();
  if (!run) return;
  const before = run.index;
  const next = runAction(run, stepId);
  if (next.run.index !== before) haptic.selection();
  settle(next, run);
}

/**
 * O passo da vez ficou tempo demais sem a peça, com a pessoa na tela dele: vira dica que espera a peça e
 * o tour segue. Fora da tela do passo (na lista, à espera da conversa) nada muda.
 */
export function dropStalledStep() {
  const { run, tips } = useTour.getState();
  if (!run) return;
  const { tip, ...next } = runDropStep(run, new Set(useAnchors.getState().onScreen));
  if (next.run === run) return;
  if (tip && !tips.some((t) => t.id === tip.id)) useTour.setState({ tips: [tip, ...tips] });
  settle(next);
}

export function tourChoice(choice: TourChoice) {
  const { run } = useTour.getState();
  if (run) settle(runChoice(run, choice), choice === 'back' ? undefined : run);
}

let gapTimer: ReturnType<typeof setTimeout> | null = null;

function holdTips() {
  if (gapTimer) clearTimeout(gapTimer);
  gapTimer = setTimeout(() => { gapTimer = null; useTour.setState({ tipsHeld: false }); }, MOBILE_TIP_GAP_MS);
  useTour.setState({ tipsHeld: true });
}

export function tipSeen(id: string) {
  holdTips();
  record(seenTip(id));
}

const recordTips = (tips: readonly TourStep[]) => record({ tips: tips.flatMap((tip) => seenTip(tip.id).tips ?? []) });

function endTips(hold = true) {
  useTour.setState({ tipRun: null });
  // Só a próxima entrada na página publica de novo: a pessoa que ficou nela não é levada de volta às peças.
  publishTips(null);
  if (hold) holdTips();
}

export function startTips(tips: TourStep[], page: TipPage | null) {
  if (tips.length && !useTour.getState().tipRun) useTour.setState({ tipRun: { tips, index: 0, shown: false, page } });
}

/** Peça que chegou depois (a leitura demorou) entra no fim da sequência em curso. */
export function addTips(tips: readonly TourStep[]) {
  const { tipRun } = useTour.getState();
  const late = tipRun ? tips.filter((tip) => !tipRun.tips.some((t) => t.id === tip.id)) : [];
  if (tipRun && late.length) useTour.setState({ tipRun: { ...tipRun, tips: [...tipRun.tips, ...late] } });
}

export function tipShown() {
  const { tipRun } = useTour.getState();
  if (tipRun && !tipRun.shown) useTour.setState({ tipRun: { ...tipRun, shown: true } });
}

/** "Próxima", e o "Entendi" da última. */
export function nextInTips() {
  const { tipRun } = useTour.getState();
  if (!tipRun) return;
  recordTips([tipRun.tips[tipRun.index]]);
  if (tipRun.index + 1 < tipRun.tips.length) useTour.setState({ tipRun: { ...tipRun, index: tipRun.index + 1, shown: false } });
  else endTips();
}

/** "Pular dicas": todas as da página ficam vistas. */
export function skipTips() {
  const { tipRun } = useTour.getState();
  if (!tipRun) return;
  recordTips(tipRun.tips);
  endTips();
}

/**
 * A peça da vez não apareceu: a sequência segue sem ela, que continua por ver. Fora da página, encerra. `gone`: a peça saiu
 * da tela antes do balão. Quem saiu sem ver nenhuma dica não espera o intervalo para ver a da próxima página.
 */
export function dropTip(onPage: boolean, gone = false) {
  const { tipRun } = useTour.getState();
  if (!tipRun) return;
  const tips = tipRun.tips.filter((_, i) => i !== tipRun.index);
  if (onPage && tipRun.index < tips.length) useTour.setState({ tipRun: { ...tipRun, tips, shown: false } });
  else endTips(tipRun.index > 0 || (onPage && !gone));
}

/** A pessoa saiu de onde o balão estava: a dica da vez conta como vista e as outras ficam para a próxima entrada. */
export function leaveTips() {
  const { tipRun } = useTour.getState();
  if (!tipRun) return;
  if (tipRun.shown) recordTips([tipRun.tips[tipRun.index]]);
  endTips();
}

export function setTipsOff(on: boolean) { record(tipsSwitch(on)); }

/** Um tour de área, pedido na folha Tours: mostra os passos que cabem agora e não grava nada. */
export function startAreaTour(which: MobileTourArea, sessions: number, home: TourHomeMode) {
  useTour.setState({ run: startTourRun(mobileAreaSteps(which, sessions, home), which) });
}

/** "Ver o tour de novo": a próxima tela com lista planeja outra volta; o visto não volta atrás. */
export function replayTour() { useTour.setState({ planned: false, replay: true, run: null }); }

listenTourActions(tourAction);
