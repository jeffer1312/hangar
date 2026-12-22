import {
  DREAM_USER_PROJECT, dreamErrorText, dreamProgressLines, intlLocale, type DreamConfig, type DreamProgress, type DreamProjectProgress, type DreamStatus,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { usd } from './memoryPageModel';

/** O que o topo da aba Sonho mostra agora. `problem`: o que falhou sem parar o resto. */
export type DreamHeroState =
  | { kind: 'none' }
  | { kind: 'idle'; on: number; hour: string | null; problem: string }
  | { kind: 'running'; text: string; stage: string; fraction: number; stopping: boolean; live: DreamProgress | null }
  | { kind: 'done'; run: string; projects: number; cost: string; problem: string; again: boolean }
  | { kind: 'stopped'; run: string; projects: number; problem: string }
  | { kind: 'error'; reason: string };

const nameOf = (x: DreamProjectProgress) => (x.id === DREAM_USER_PROJECT ? m.dream_progress_user() : x.name);
const isStop = (error: string | null | undefined) => error?.split(':')[0].trim() === 'dream_stopped';

function problemText(failed: readonly { name: string; error: string }[]): string {
  if (!failed.length) return '';
  const first = `${failed[0].name}: ${dreamErrorText(failed[0].error)}`;
  return failed.length > 1 ? `${first} ${m.mobile_memory_hero_failed_more({ n: failed.length - 1 })}` : first;
}

export function dreamHero({ status, config, progress, finished }: {
  status: DreamStatus; config: DreamConfig; progress: DreamProgress | null; finished: DreamProgress | null;
}): DreamHeroState {
  const cost = (value: number) => usd(value, intlLocale());
  if (progress) {
    const { n, total, project, detail, fraction } = dreamProgressLines(progress);
    const count = { n, total, cost: cost(progress.spent_usd) };
    return {
      kind: 'running', fraction, stopping: progress.stopping, live: progress, stage: detail,
      text: project !== null ? m.mobile_memory_hero_running_project({ ...count, project }) : m.mobile_memory_hero_running_count(count),
    };
  }
  // Servidor que diz só "rodando", sem o andamento.
  if (status.running) return { kind: 'running', text: '', stage: '', fraction: 0, stopping: false, live: null };

  const counted = finished?.projects.filter((x) => x.status !== 'skipped') ?? [];
  const done = counted.filter((x) => x.status === 'done').length;
  const failed = counted.flatMap((x) => (x.error && !isStop(x.error) ? [{ name: nameOf(x), error: x.error }] : []));
  const stopped = counted.some((x) => x.status === 'stopped' || isStop(x.error));
  const on = status.projects.filter((x) => x.enabled);
  // Com todos desligados a rodada acabaria na hora sem ler nada; só o arquivo global de preferências ainda rende uma.
  const again = on.length > 0 || (!status.private_memory && config.user_memory);
  const result = (): DreamHeroState => ({
    kind: 'done', run: finished!.run_id, projects: done, cost: cost(finished!.spent_usd), problem: problemText(failed), again,
  });
  if (finished && done && !stopped) return result();
  if (finished && stopped && (done || again)) return { kind: 'stopped', run: finished.run_id, projects: done, problem: problemText(failed) };
  if (!again) return { kind: 'none' };
  if (failed.length) return { kind: 'error', reason: failed.length > 1 ? problemText(failed) : dreamErrorText(failed[0].error) };
  if (finished) return result();
  return {
    kind: 'idle', on: on.length, hour: config.enabled ? config.hour : null,
    problem: problemText(on.flatMap((x) => (x.last_error && !isStop(x.last_error) ? [{ name: x.name, error: x.last_error }] : []))),
  };
}

/** Meia elipse por onde a lua anda, no desenho de 340 x 146. */
const ARC = { cx: 170, cy: 124, rx: 120, ry: 96 };
export const ARC_START = `M${ARC.cx - ARC.rx} ${ARC.cy}A${ARC.rx} ${ARC.ry} 0 0 1 `;

/** Ponto do arco na fração `f`: 0 na ponta esquerda, 1 na direita. */
export function arcPoint(f: number): { x: number; y: number } {
  const angle = Math.PI * (1 - Math.min(1, Math.max(0, f)));
  return { x: ARC.cx + ARC.rx * Math.cos(angle), y: ARC.cy - ARC.ry * Math.sin(angle) };
}

// Parada, a lua fica antes do meio do arco: a noite ainda não chegou.
const RESTING = 0.38;
export const heroFraction = (hero: DreamHeroState) => (hero.kind === 'running' ? hero.fraction : hero.kind === 'done' ? 1 : RESTING);
