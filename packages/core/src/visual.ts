// Prints de antes e depois da tela: a forma da resposta do servidor, as rotas e as contas
// que os clientes repetiriam (porcentagem, tamanho, agrupamento por turno).
import { apiFetchForServer, fileAuthHeader } from './api';
import { localeAtual, type Locale } from './i18n';
import { baseOf } from './rota';
import type { Server } from './servers';

/** Retângulo em pixels do print. */
export interface VisualRect { x: number; y: number; w: number; h: number }
/** `auto`: o Hangar tirou sozinho no turno; `tool`: o agente pediu pela ferramenta; `owner`: o dono marcou no navegador. */
export type VisualSource = 'auto' | 'tool' | 'owner';
export interface VisualPair {
  id: string;
  url: string;
  source: VisualSource;
  /** Hora do print de antes, em ms. */
  created_at: number;
  width: number;
  height: number;
  before_bytes: number;
  after_bytes: number;
  /** Fração (0..1) da tela fora das máscaras que mudou. */
  changed: number;
  regions: VisualRect[];
  masks: VisualRect[];
  /** Há a cópia em HTML de antes e de depois: a comparação em página abre. */
  html?: boolean;
}
/** `GET /api/sessions/{nome}/visual`: `enabled` é o efetivo; `session` nulo é o padrão, ligado. */
export interface VisualListing { enabled: boolean; session: boolean | null; pairs: VisualPair[] }
export type VisualImage = 'before' | 'after' | 'diff';

/** Teto de máscaras que o servidor aceita por par. */
export const VISUAL_MAX_MASKS = 32;

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const isNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

function parseRect(v: unknown): VisualRect | null {
  if (!isObject(v) || !isNumber(v.x) || !isNumber(v.y) || !isNumber(v.w) || !isNumber(v.h)) return null;
  return { x: v.x, y: v.y, w: v.w, h: v.h };
}

function parseRects(v: unknown): VisualRect[] | null {
  if (!Array.isArray(v)) return null;
  const out: VisualRect[] = [];
  for (const item of v) {
    const rect = parseRect(item);
    if (!rect) return null;
    out.push(rect);
  }
  return out;
}

/** Par como o servidor manda; forma errada = `null`. */
export function parseVisualPair(v: unknown): VisualPair | null {
  if (!isObject(v) || typeof v.id !== 'string' || typeof v.url !== 'string') return null;
  if (v.source !== 'auto' && v.source !== 'tool' && v.source !== 'owner') return null;
  // Tamanho zero daria proporção infinita na folha de comparação.
  if (!isNumber(v.created_at) || !isNumber(v.width) || !isNumber(v.height) || v.width <= 0 || v.height <= 0) return null;
  if (!isNumber(v.before_bytes) || !isNumber(v.after_bytes) || !isNumber(v.changed)) return null;
  const regions = parseRects(v.regions);
  const masks = parseRects(v.masks);
  if (!regions || !masks) return null;
  return { id: v.id, url: v.url, source: v.source, created_at: v.created_at, width: v.width, height: v.height,
    before_bytes: v.before_bytes, after_bytes: v.after_bytes, changed: v.changed, regions, masks, html: v.html === true };
}

// Par torto sai sozinho, como as linhas da lista: os outros continuam comparáveis.
export function parseVisualListing(raw: unknown): VisualListing | null {
  if (!isObject(raw) || typeof raw.enabled !== 'boolean') return null;
  if (raw.session !== null && raw.session !== undefined && typeof raw.session !== 'boolean') return null;
  if (!Array.isArray(raw.pairs)) return null;
  const pairs = raw.pairs.map(parseVisualPair).filter((p): p is VisualPair => p !== null);
  return { enabled: raw.enabled, session: typeof raw.session === 'boolean' ? raw.session : null, pairs };
}

const invalid = () => Object.assign(new Error('invalid_response'), { code: 'invalid_response' });
const route = (name: string) => `/api/sessions/${encodeURIComponent(name)}/visual`;
const pairRoute = (name: string, id: string) => `${route(name)}/${encodeURIComponent(id)}`;

export async function getVisual(server: Server, name: string): Promise<VisualListing> {
  const parsed = parseVisualListing(await apiFetchForServer<unknown>(server, route(name)));
  if (!parsed) throw invalid();
  return parsed;
}

/** Escolha da conversa; `null` volta ao padrão, ligado. */
export async function setVisualSession(server: Server, name: string, enabled: boolean | null): Promise<VisualListing> {
  const parsed = parseVisualListing(await apiFetchForServer<unknown>(server, route(name),
    { method: 'PUT', body: JSON.stringify({ enabled }) }));
  if (!parsed) throw invalid();
  return parsed;
}

/** Caminho da comparação em HTML do par (página inteira, o que mudou marcado), relativo ao servidor. */
export function visualComparePath(name: string, id: string, locale: Locale = localeAtual()): string {
  return `${pairRoute(name, id)}/compare?lang=${locale === 'en' ? 'en' : 'pt'}`;
}

/** A comparação em HTML com o token no cabeçalho, para o WebView (a página não busca mais nada do servidor). */
export function visualCompareSource(server: Server, name: string, id: string): { uri: string; headers: Record<string, string> } {
  return { uri: `${baseOf(server)}${visualComparePath(name, id)}`, headers: fileAuthHeader(server) };
}

/** Abre a comparação numa aba nova do navegador da sessão, no PC dono dela (o `nav` do servidor emite o bilhete). */
export async function openVisualInBrowser(server: Server, name: string, id: string): Promise<void> {
  await apiFetchForServer<unknown>(server, `/api/sessions/${encodeURIComponent(name)}/nav`,
    { method: 'POST', body: JSON.stringify({ url: visualComparePath(name, id) }) });
}

/** Troca todas as máscaras do par; o servidor refaz a diferença e devolve o par atualizado. */
export async function setVisualMasks(server: Server, name: string, id: string, masks: readonly VisualRect[]): Promise<VisualPair> {
  const parsed = parseVisualPair(await apiFetchForServer<unknown>(server, `${pairRoute(name, id)}/masks`,
    { method: 'PUT', body: JSON.stringify({ masks: masks.slice(0, VISUAL_MAX_MASKS) }) }));
  if (!parsed) throw invalid();
  return parsed;
}

// djb2: curto e estável; só precisa mudar quando as máscaras mudam.
function masksVersion(masks: readonly VisualRect[]): string {
  let h = 5381;
  const text = masks.map((r) => `${r.x},${r.y},${r.w},${r.h}`).join(';');
  for (let i = 0; i < text.length; i++) h = ((h * 33) ^ text.charCodeAt(i)) >>> 0;
  return h.toString(36);
}

/**
 * Imagem do par com o token no cabeçalho, como as imagens da conversa. A diferença é refeita com a
 * máscara na mesma URL: a versão das máscaras na query impede o cache do aparelho de mostrar a antiga.
 */
export function visualImageSource(server: Server, name: string, pair: Pick<VisualPair, 'id' | 'masks'>, image: VisualImage):
  { uri: string; headers: Record<string, string> } {
  const version = image === 'diff' ? `?m=${masksVersion(pair.masks)}` : '';
  return { uri: `${baseOf(server)}${pairRoute(name, pair.id)}/${image}.png${version}`, headers: fileAuthHeader(server) };
}

const decimal = (locale: Locale) => (locale === 'en' ? '.' : ',');

/** "14%", "0,4%", "0%": abaixo de 1% uma casa, para a mudança pequena não virar zero. */
export function visualPercent(changed: number, locale: Locale = localeAtual()): string {
  const pct = Math.min(1, Math.max(0, changed)) * 100;
  if (!(pct > 0)) return '0%';
  const tenth = Math.round(pct * 10) / 10;
  if (tenth < 1) return `${Math.max(0.1, tenth).toFixed(1).replace('.', decimal(locale))}%`;
  return `${Math.round(pct)}%`;
}

/** "182 kB", "1,4 MB": a mesma unidade em kB do desenho aprovado. */
export function visualBytes(bytes: number, locale: Locale = localeAtual()): string {
  const n = Math.max(0, Math.round(bytes));
  if (n < 1000) return `${n} B`;
  const kb = Math.round(n / 1000);
  if (kb < 1000) return `${kb} kB`;
  return `${(n / 1_000_000).toFixed(1).replace('.', decimal(locale))} MB`;
}

/** Variação do depois sobre o antes, em bytes: "+4%", "−3%", "0%"; sem o antes, `null`. */
export function visualBytesDelta(before: number, after: number): string | null {
  if (!(before > 0) || !Number.isFinite(after)) return null;
  const delta = Math.round(((after - before) / before) * 100);
  if (delta > 0) return `+${delta}%`;
  if (delta < 0) return `\u2212${-delta}%`;
  return '0%';
}

/** "1280×800 · 182 kB"; o lado de depois leva a variação: "1280×800 · 190 kB · +4%". */
export function visualSizeLabel(pair: Pick<VisualPair, 'width' | 'height' | 'before_bytes' | 'after_bytes'>, side: 'before' | 'after',
  locale: Locale = localeAtual()): string {
  const base = `${pair.width}\u00d7${pair.height} · ${visualBytes(side === 'before' ? pair.before_bytes : pair.after_bytes, locale)}`;
  if (side === 'before') return base;
  const delta = visualBytesDelta(pair.before_bytes, pair.after_bytes);
  return delta ? `${base} · ${delta}` : base;
}

const URL_PARTS = /^[a-z][a-z0-9+.-]*:\/\/([^/?#]*)([^#]*)/i;

/** Só o caminho ("/pedidos"), como o celular mostra; endereço sem esquema volta como veio. */
export function visualPath(url: string): string {
  const match = URL_PARTS.exec(url);
  if (!match) return url;
  return match[2] || '/';
}

/** Endereço sem o esquema ("localhost:5173/pedidos"). */
export function visualAddress(url: string): string {
  const match = URL_PARTS.exec(url);
  if (!match) return url;
  return `${match[1]}${match[2] === '/' ? '' : match[2]}`;
}

/** Pares de um turno; `turn` é o índice em `starts`, -1 = antes do primeiro turno conhecido. */
export interface VisualTurnGroup { turn: number; pairs: VisualPair[] }

/**
 * Agrupa os pares pelo turno em que o print de antes foi tirado: `starts` são os instantes (ms, em
 * ordem) das mensagens da pessoa que abriram cada turno. Turnos em ordem; pares do mais velho ao mais novo.
 */
export function groupVisualPairsByTurn(pairs: readonly VisualPair[], starts: readonly number[]): VisualTurnGroup[] {
  const byTurn = new Map<number, VisualPair[]>();
  for (const pair of pairs) {
    let turn = -1;
    let lo = 0;
    let hi = starts.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (starts[mid] <= pair.created_at) { turn = mid; lo = mid + 1; } else hi = mid - 1;
    }
    const list = byTurn.get(turn);
    if (list) list.push(pair); else byTurn.set(turn, [pair]);
  }
  return [...byTurn.entries()].sort(([a], [b]) => a - b)
    .map(([turn, list]) => ({ turn, pairs: list.sort((a, b) => a.created_at - b.created_at || a.id.localeCompare(b.id)) }));
}

// Cada leitura traz a lista inteira: sem reaproveitar o par igual, toda linha ganha objeto novo e o memo não segura nada.
export function reuseVisualPairs(prev: readonly VisualPair[] | undefined, next: VisualPair[]): VisualPair[] {
  if (!prev?.length) return next;
  const old = new Map(prev.map((pair) => [pair.id, pair]));
  return next.map((pair) => {
    const kept = old.get(pair.id);
    return kept && JSON.stringify(kept) === JSON.stringify(pair) ? kept : pair;
  });
}
