import * as m from './paraglide/messages';

// Resumo de cota de UMA conta pra caber numa linha de seletor ("5h 42% · 7d 18%"). Shape mínimo
// do /api/cotas (backend/app/cotas.py, `CotaConta`): o front web tem o tipo completo em
// lib/contaEstado; o app nativo só precisa disto.
export interface JanelaCotaResumo {
  rotulo: string;
  pct: number;
  reset_ts?: number | null;
  por_modelo?: boolean;
}

export interface CotaContaResumo {
  id: string;
  estado: 'lida' | 'sem_credencial' | 'expirada' | 'indisponivel';
  janelas: JanelaCotaResumo[];
  /** Código do backend (`sessao-viva`, `renovacao-falhou`, …), nunca texto de tela. */
  motivo?: string | null;
  /** O plano da credencial Claude (`pro`, `max`). */
  plano?: string | null;
}

/** Números da última leitura boa com o `motivo` da falha nova: por que não atualizaram. */
export function motivoCotaAntiga(c: Pick<CotaContaResumo, 'estado' | 'motivo'> | null | undefined): string | null {
  const motivo = c?.estado === 'lida' ? c.motivo : null;
  const causa = motivo ? quotaFailureReason(motivo) : null;
  return causa ? m.cota_nao_atualizou({ causa }) : null;
}

export function quotaFailureReason(motivo: string): string | null {
  // Conta ocupada por login, renovação ou redefinição: não houve leitura que falhou.
  if (motivo === 'sessao-viva') return null;
  if (motivo === 'sem-resposta') return m.cota_causa_sem_resposta();
  if (motivo === 'http-429' || motivo === 'cliproxy-gerenciamento-http-429') return m.cota_causa_limite();
  if (motivo === 'http-401' || motivo === 'http-403') return m.cota_causa_recusou();
  const status = /^http-(\d{3})$/.exec(motivo)?.[1];
  // 2xx chega quando o corpo não serve (vazio, JSON que não é objeto): é formato, não erro da fonte.
  if (status && !status.startsWith('2')) return m.cota_causa_http({ status });
  if (status || ['formato-desconhecido', 'painel-sem-numeros', 'erro-leitor'].includes(motivo)) return m.cota_causa_formato();
  if (motivo === 'resposta-grande') return m.cota_causa_grande();
  if (motivo === 'credencial-invalida' || motivo === 'credencial-ilegivel') return m.cota_causa_credencial();
  return m.cota_causa_outra();
}

/** Leitura parou porque a credencial não renovou: resolve abrindo uma sessão na conta. */
export function cotaParada(c: CotaContaResumo | undefined): boolean {
  return c?.motivo === 'renovacao-falhou';
}

/** A cota da conta Claude cujo config dir é `path` — a chave do /api/cotas é `claude:<path>`. */
export function cotaDaConta<T extends { id: string }>(cotas: T[], path: string): T | undefined {
  return cotas.find((c) => c.id === `claude:${path}`);
}

/** Rótulo da primeira janela da conta inteira em 100% ("7d"); null se nenhuma estourou. A janela de
 *  um modelo só não trava a conta, por isso fica de fora. */
export function janelaEsgotada(c: CotaContaResumo | undefined): string | null {
  if (!c || c.estado !== 'lida') return null;
  return c.janelas.find((j) => !j.por_modelo && typeof j.pct === 'number' && j.pct >= 100)?.rotulo ?? null;
}

/** Uso a partir do qual a conta cede a vez: o `QUOTA_LIMIT` do servidor (`hangar_quota_priority`). */
export const COTA_LIMITE = 95;

type CotaUso = {
  id: string; estado: string; janelas: { rotulo?: string; pct: number; reset_ts?: number | null; por_modelo?: boolean }[];
  /** Desligada da troca automática: nunca é destino de troca. */
  limit_switch_off?: boolean;
  /** O plano da credencial Claude (`pro`, `max`). */
  plano?: string | null;
  /** Lugar na ordem das contas escolhida pelo dono (1 = primeira). */
  pin?: number | null;
};
type Priority = [belowLimit: boolean, pin: number, largePlan: boolean, value: number];
const WEEK_H = 168;

/** A ordem do servidor (`hangar_quota_priority`): abaixo de COTA_LIMITE vale a folga dos 7 dias por hora até
 *  o reset, porque a folga que vira logo se perde sem uso, e a Pro fica atrás de qualquer outra; a partir dele,
 *  depois de todas, só a folga. A ordem do dono vence só abaixo dele. null sem janela geral. */
function generalWindows(c: CotaUso, agora: number) {
  return c.janelas.filter((j) => !j.por_modelo && typeof j.pct === 'number' && isFinite(j.pct))
    .map((j) => ({ j, pct: typeof j.reset_ts === 'number' && j.reset_ts <= agora ? 0 : j.pct }));
}

/** O % usado da conta para a barra de uso: a janela geral mais cheia, com a que já virou valendo 0, como na escolha da
 *  conta. null sem janela geral. */
export function accountUsedPct(c: CotaUso | undefined, agora = Date.now() / 1000): number | null {
  const general = c ? generalWindows(c, agora) : [];
  return general.length ? Math.max(...general.map((g) => g.pct)) : null;
}

/** O % da semana da conta, com a que já virou valendo 0; null sem leitura dela. */
export function accountWeekPct(c: CotaUso | undefined, agora = Date.now() / 1000): number | null {
  return (c && generalWindows(c, agora).find((g) => g.j.rotulo === '7d')?.pct) ?? null;
}

function accountPriority(c: CotaUso, agora: number): Priority | null {
  const gerais = generalWindows(c, agora);
  if (!gerais.length) return null;
  const uso = Math.max(...gerais.map((g) => g.pct));
  if (uso >= COTA_LIMITE) return [false, Infinity, true, 100 - uso];
  const semana = gerais.find((g) => g.j.rotulo === '7d');
  const reset = semana?.j.reset_ts;
  const horas = typeof reset === 'number' && reset > agora ? Math.min(Math.max((reset - agora) / 3600, 1), WEEK_H) : WEEK_H;
  return [true, c.pin ?? Infinity, c.plano !== 'pro', (100 - (semana ? semana.pct : uso)) / horas];
}

function ranksBefore(a: Priority, b: Priority): boolean {
  if (a[0] !== b[0]) return a[0];
  if (a[1] !== b[1]) return a[1] < b[1];
  return a[2] !== b[2] ? a[2] : a[3] > b[3];
}

/** Maior janela, de qualquer tipo, como no servidor: a última leitura guardada de conta `expirada` conta;
 *  janela que já virou (reset no passado) recomeçou do zero. null sem leitura. */
function usoDaConta(c: CotaUso | undefined, agora: number): number | null {
  const pcts = (c?.janelas ?? []).filter((j) => typeof j.pct === 'number' && isFinite(j.pct))
    .map((j) => (typeof j.reset_ts === 'number' && j.reset_ts <= agora ? 0 : j.pct));
  return pcts.length ? Math.max(...pcts) : null;
}

/** A regra do servidor ao abrir (`quota_verdict`), para a tela mostrar a conta em que a sessão vai nascer:
 *  a Claude `atual` a COTA_LIMITE% ou mais sai para a lida de maior prioridade entre as de menos uso que
 *  ela; empate fica com a ativa. null = fica onde está (abaixo do limite, sem leitura ou nenhuma melhor). */
export function contaComFolga(
  atual: string | null | undefined,
  contas: { path: string; active?: boolean }[],
  cotas: CotaUso[],
  agora = Date.now() / 1000,
): string | null {
  const usoAtual = atual ? usoDaConta(cotaDaConta(cotas, atual), agora) : null;
  if (usoAtual === null || usoAtual < COTA_LIMITE) return null;
  let best: { priority: Priority; ativa: boolean; path: string } | null = null;
  for (const conta of contas) {
    // Destino só com leitura atual, como no servidor: a guardada de conta expirada vale só para a atual.
    const cota = conta.path === atual ? undefined : cotaDaConta(cotas, conta.path);
    if (!cota || cota.estado !== 'lida' || cota.limit_switch_off) continue;
    // Destino pelas janelas gerais, como no servidor; sem elas não há prioridade e a conta não é destino.
    const used = accountUsedPct(cota, agora);
    const priority = used !== null && used < usoAtual ? accountPriority(cota, agora) : null;
    if (!priority) continue;
    const ativa = !!conta.active;
    if (!best || ranksBefore(priority, best.priority) || (!ranksBefore(best.priority, priority) && ativa && !best.ativa)) {
      best = { priority, ativa, path: conta.path };
    }
  }
  return best?.path ?? null;
}

/** "5h 42% · 7d 18%"; string vazia sem leitura ou sem janela (quem chama decide o texto).
 *  Com `now` (epoch em segundos), a semana leva também os dias até a renovação: "7d 18%, renova em 5 dias". */
export function resumoCota(c: CotaContaResumo | undefined, now?: number): string {
  if (!c || c.estado !== 'lida') return '';
  return c.janelas
    .filter((j) => typeof j.pct === 'number' && isFinite(j.pct))
    .map((j) => {
      const usage = `${j.rotulo} ${Math.round(j.pct)}%`;
      const days = now !== undefined && j.rotulo === '7d' ? daysUntilReset(j.reset_ts, now) : '';
      return days ? `${usage}, ${m.ctx_renova_em({ tempo: days })}` : usage;
    })
    .join(' · ');
}

function daysUntilReset(ts: number | null | undefined, now: number): string {
  if (typeof ts !== 'number' || !isFinite(ts) || ts <= now) return '';
  const n = Math.floor((ts - now) / 86400);
  return n === 0 ? m.native_accounts_reset_less_day() : n === 1 ? m.native_accounts_reset_one_day() : m.native_accounts_summary_days({ n });
}

/** O `agy` divide a cota por grupo de modelos: o do Gemini vem nas janelas gerais e o "Claude/GPT" nas janelas por
 *  modelo. A sessão vê só o grupo do modelo dela, com os rótulos de sempre ("5h", "7d"). */
export function cotaDoModeloAgy<T extends { janelas: JanelaCotaResumo[] }>(cota: T, model: string | null | undefined): T {
  const terceiro = /claude|gpt/i.test(model ?? '');
  const janelas = cota.janelas.filter((j) => !!j.por_modelo === terceiro)
    .map((j) => ({ ...j, rotulo: j.rotulo.replace(/^.*\s(?=\S+$)/, ''), por_modelo: false }));
  return { ...cota, janelas };
}
