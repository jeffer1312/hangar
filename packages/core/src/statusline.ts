// Parse the raw terminal statusline into typed fields, so the UI can place each piece where
// it belongs instead of dumping a wide <pre> that breaks on mobile.
//
// This is the HYBRID's statusline half: it reads the clear, labelled markers from the user's
// custom statusline (model, effort, cost, rate-limit windows, session time). The robust
// numeric metrics (context tokens, tokens-this-turn) come from the transcript `usage` and are
// reconciled on top of this (Slice 1B). Everything here is best-effort and defensive — a field
// that is not present just stays undefined; the ring/metrics then render an indeterminate state.

import { basename, resetsIn } from './format';
import { directChat } from './sessionOptions';
import type { SessionInfo } from './types';

export interface StatusFields {
  model?: string;        // "Opus4.8·1M"
  effort?: string;       // "high" | "med" | "low"
  ctxUsed?: number;      // tokens in context
  ctxTotal?: number;     // janela do modelo
  ctxPct?: number;       // 0..100, clamped
  ctxCompactAt?: number; // tokens em que o Claude compacta sozinho
  ctxCompactAuto?: boolean; // sem limite escolhido: o ponto é do Claude
  turnIn?: number;       // tokens do TURNO: entrada (1º par do 💬)
  turnOut?: number;      // tokens do TURNO: saída
  costUsd?: number;
  fiveHourPct?: number;
  fiveHourReset?: string;
  weeklyPct?: number;
  weeklyReset?: string;
  monthlyPct?: number;   // 🗓30d (só sessões clinepass; Kimi não tem janela mensal)
  monthlyReset?: string;
  sessionTime?: string;  // ⏱ "2h37m"
  repo?: string;         // 📁 nome da pasta do projeto (git)
  branch?: string;       // branch atual (sem o '*' de dirty)
  dirty?: boolean;       // havia '*' (working tree suja)
  raw: string;
}

/** Rótulo curto de um id do Claude quando o catálogo não traz nome: `claude-opus-5-5` → `Opus 5.5`,
 * `opus[1m]` → `Opus 1M`. Id de outro formato volta como veio. */
export function rotuloModelo(id: string): string {
  const gemini = geminiLabel(id);
  if (gemini) return gemini;
  const m = /^(?:claude-)?(opus|sonnet|haiku|fable)(?:-(\d+)(?:-(\d+))?)?(\[1m\])?$/i.exec(id.trim());
  if (!m) return id;
  const nome = m[1][0].toUpperCase() + m[1].slice(1).toLowerCase();
  const versao = m[2] ? ` ${m[2]}${m[3] ? `.${m[3]}` : ''}` : '';
  return `${nome}${versao}${m[4] ? ' 1M' : ''}`;
}

const GEMINI_EFFORTS = new Set(['low', 'medium', 'high', 'xhigh']);

/** `gemini-4-neon-high` → `Gemini 4 Neon (High)`, como o `agy models` escreve; o esforço vem no id. */
function geminiLabel(id: string): string | null {
  const parts = id.trim().toLowerCase().split('-');
  if (parts[0] !== 'gemini' || parts.length < 2 || parts.some((p) => !/^[a-z0-9.]+$/.test(p))) return null;
  const effort = parts.length > 2 && GEMINI_EFFORTS.has(parts[parts.length - 1]) ? parts.pop()! : null;
  const name = parts.map((p) => p.charAt(0).toUpperCase() + p.slice(1)).join(' ');
  return effort ? `${name} (${effort.charAt(0).toUpperCase()}${effort.slice(1)})` : name;
}

// "44k" -> 44000, "1M" -> 1_000_000, "1.5k" -> 1500
function toNumber(n: string, unit?: string): number {
  const base = parseFloat(n.replace(/,/g, ''));
  if (!isFinite(base)) return NaN;
  const u = (unit || '').toLowerCase();
  if (u === 'k') return base * 1e3;
  if (u === 'm') return base * 1e6;
  return base;
}

function clampPct(n: number): number {
  if (!isFinite(n)) return NaN;
  return Math.min(100, Math.max(0, n));
}

/** Contexto da sessão em % (0–100): o `context` da lista vence, como no nativo; senão a statusline; sem leitura, `null`. */
export function sessionContextPct(s: Pick<SessionInfo, 'status_line' | 'context'>): number | null {
  const ctx = s.context;
  // `window` entre aspas: a trava de fronteira lê a palavra solta como o global do DOM.
  if (ctx && ctx['window'] > 0) return clampPct((ctx.used / ctx['window']) * 100);
  const fromLine = parseStatusLine(s.status_line)?.ctxPct;
  return typeof fromLine === 'number' && isFinite(fromLine) ? fromLine : null;
}

/** Ponto em que o Claude compacta sozinho, em % da janela; `null` sem limite configurado. */
export function sessionCompactPct(s: Pick<SessionInfo, 'context'>): number | null {
  return compactPct(s.context?.compact_at, s.context?.['window']);
}

export function compactPct(at: number | null | undefined, total: number | null | undefined): number | null {
  return at != null && total ? clampPct((at / total) * 100) : null;
}

export type ContextTone = 'calm' | 'near' | 'full';

/** Com ponto de compactação o aviso é chegar perto dele; sem, valem as faixas da janela inteira. */
export function contextTone(pct: number, compact?: number | null): ContextTone {
  if (compact != null) return pct >= compact * 0.9 ? 'near' : 'calm';
  return pct >= 90 ? 'full' : pct >= 70 ? 'near' : 'calm';
}

export function parseStatusLine(raw: string | null | undefined, session?: SessionInfo | null): StatusFields | null {
  // Codex, OpenCode e Claude sem terminal não publicam Git na statusline, e com o agente numa worktree ela fala
  // da pasta de abertura: nos dois casos vale a lista.
  const dir = session?.git_cwd || session?.cwd;
  const git = (session?.provider === 'codex' || directChat(session?.provider, session?.headless) || !!session?.git_cwd) && dir && session.branch
    ? { repo: basename(dir), branch: session.branch,
        dirty: session.git_dirty == null ? undefined : session.git_dirty > 0 }
    : null;
  const listed = session?.model?.trim() || null;
  const listedEffort = session?.effort?.trim() || null;
  const listedCost = typeof session?.cost_usd === 'number' && isFinite(session.cost_usd) ? session.cost_usd : null;
  // `window` entre aspas: a trava de fronteira lê a palavra solta como o global do DOM.
  const listedCtx = session?.context && session.context['window'] > 0 ? session.context : null;
  const listedWindows = session?.usage_windows ?? [];
  if (!raw && !git && !listed && !listedCtx && !listedEffort && listedCost === null && !listedWindows.length) return null;
  raw ??= '';
  const out: StatusFields = { raw };

  // 🤖 Opus4.8·1M (high✦)   — model + effort (effort lives in the parenthetical)
  const model = raw.match(/🤖\s*([^(│]+?)\s*(?:\(([^)]*)\))?\s*(?:👤|│|$)/u);
  if (model) {
    if (model[1]) out.model = model[1].trim();
    if (model[2]) {
      // strip decorative glyphs (✦ ✧ etc.), keep the word
      const e = model[2].replace(/[^\p{L}\p{N}+-]/gu, '').trim();
      if (e) out.effort = e;
    }
  }
  // Barra que não é a do Hangar, ou sessão que ainda não a desenhou: o nome sai do modelo que a lista informa.
  if (!out.model && listed) out.model = rotuloModelo(listed);
  if (listedEffort) out.effort = listedEffort;

  // 💬 20k/1k 40k/200k — o 1º par é tokens-do-turno (in/out); o 2º, quando existe, é o uso de
  // contexto (usado/janela). Numa sessão zerada (pós /clear) a statusline traz só o par in/out —
  // sem métrica de contexto. Exigir ≥2 pares evita ler in/out como contexto (in>out → 100% falso).
  const ctxSeg = raw.match(/💬([^│]*)/u);
  if (ctxSeg) {
    const pairs = [...ctxSeg[1].matchAll(/([\d.,]+)\s*([kKmM])?\s*\/\s*([\d.,]+)\s*([kKmM])?/g)];
    // Marcador EXPLICITO "ctx 97k/1M": e como a statusline do Pi escreve o contexto, e la o par do
    // turno vem grudado em letras ("251kin/10kout"), entao ele nao vira par e a regra dos >=2 abaixo
    // descartava o unico par que existia — sessao Pi ficava sem anel de contexto. Com o rotulo na
    // frente nao ha ambiguidade nenhuma, entao ele vence. A linha do Claude nao traz "ctx", cai no
    // caminho de sempre.
    const rotulado = ctxSeg[1].match(/\bctx\s*([\d.,]+)\s*([kKmM])?\s*\/\s*([\d.,]+)\s*([kKmM])?/u);
    const last = rotulado ?? (pairs.length >= 2 ? pairs[pairs.length - 1] : null);
    // Par do TURNO (in/out): com rotulo, e um par SOLTO fora do trecho rotulado — o proprio par
    // "ctx x/y" tambem casa o regex de par, entao sem exclui-lo o turno herdava usado/janela do
    // contexto (turnOut=1M inventado numa linha de Kimi Code, que nem informa tokens de turno).
    // Sem rotulo, o do turno so existe se houver >=2 pares (o 1o e in/out, o ultimo e contexto).
    const turn = rotulado
      ? (pairs.find(p => p.index! < rotulado.index!
          || p.index! >= rotulado.index! + rotulado[0].length) ?? null)
      : (pairs.length >= 2 ? pairs[0] : null);
    if (turn && turn !== last) {
      const tin = toNumber(turn[1], turn[2]);
      const tout = toNumber(turn[3], turn[4]);
      if (isFinite(tin)) out.turnIn = tin;
      if (isFinite(tout)) out.turnOut = tout;
    }
    if (last) {
      const used = toNumber(last[1], last[2]);
      const total = toNumber(last[3], last[4]);
      if (isFinite(used)) out.ctxUsed = used;
      if (isFinite(total) && total > 0) {
        out.ctxTotal = total;
        out.ctxPct = clampPct((used / total) * 100);
      }
    }
  }

  // Sem contexto na linha (Antigravity não tem a statusline do Hangar), vale o da lista.
  if (out.ctxPct === undefined && listedCtx) {
    out.ctxUsed = listedCtx.used;
    out.ctxTotal = listedCtx['window'];
    out.ctxPct = clampPct((listedCtx.used / listedCtx['window']) * 100);
  }

  if (listedCtx?.compact_at != null) out.ctxCompactAt = listedCtx.compact_at;
  if (listedCtx?.compact_auto) out.ctxCompactAuto = true;

  const cost = raw.match(/💵\s*\$?\s*([\d.,]+)/u);
  if (cost) {
    const c = parseFloat(cost[1].replace(/,/g, ''));
    if (isFinite(c)) out.costUsd = c;
  }
  if (listedCost !== null) out.costUsd = listedCost;

  // ⚡5h:46% ↺34m — a seta vem em DUAS formas: ↺ (statusline do Claude) e ↻ (a do Pi/Kimi, medido
  // 2026-07-30: "⚡5h:51% ↻54m 📅7d:10% ↻6d19h"). Aceitar so uma deixava toda sessao Pi sem o
  // horario de volta, com a porcentagem certa do lado — parecia limite sem reset, nao bug.
  const fiveH = raw.match(/⚡[^│]*?(\d+)\s*%\s*(?:[↺↻]\s*([^│⚡📅🕐]+))?/u);
  if (fiveH) {
    out.fiveHourPct = clampPct(parseInt(fiveH[1], 10));
    if (fiveH[2]) out.fiveHourReset = fiveH[2].trim();
  }

  // 📅7d:57% ↺sab 18h·2d1h
  // A classe do reset exclui os emojis das OUTRAS janelas, nao so o `│`: no Pi as janelas vem
  // separadas por espaco ("📅7d:10% ↻6d19h 🗓30d:2% │ 💵"), entao sem o 🗓 aqui o reset semanal
  // engolia o segmento mensal inteiro ("6d19h 🗓30d:2%") e ia inteiro pra tela.
  const weekly = raw.match(/📅[^│]*?(\d+)\s*%\s*(?:[↺↻]\s*([^│🕐🗓⚡]+))?/u);
  if (weekly) {
    out.weeklyPct = clampPct(parseInt(weekly[1], 10));
    if (weekly[2]) out.weeklyReset = weekly[2].trim();
  }

  // 🗓30d:2%  — janela mensal (clinepass). O reset é opcional como nas outras janelas.
  const monthly = raw.match(/🗓[^│]*?(\d+)\s*%\s*(?:[↺↻]\s*([^│🕐⚡📅]+))?/u);
  if (monthly) {
    out.monthlyPct = clampPct(parseInt(monthly[1], 10));
    if (monthly[2]) out.monthlyReset = monthly[2].trim();
  }

  for (const w of listedWindows) {
    const pct = clampPct(w.pct);
    const reset = resetsIn(w.reset_ts) || undefined;
    if (w.label === '5h') { out.fiveHourPct = pct; out.fiveHourReset = reset; }
    else if (w.label === '7d') { out.weeklyPct = pct; out.weeklyReset = reset; }
    else if (w.label === '30d') { out.monthlyPct = pct; out.monthlyReset = reset; }
  }

  const sess = raw.match(/⏱\s*([0-9hms:]+)/u);
  if (sess) out.sessionTime = sess[1].trim();

  // 📁 frontend [main*]  — pasta do projeto + branch git (o '*' final = working tree suja)
  const repo = raw.match(/📁\s*([^[\]│]+?)\s*\[([^\]]+)\]/u);
  if (repo) {
    if (repo[1]) out.repo = repo[1].trim();
    const br = repo[2].trim();
    out.dirty = br.endsWith('*');
    out.branch = br.replace(/\*+$/, '').trim();
  }

  return Object.assign(out, git);
}
