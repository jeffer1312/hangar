// Página publicada pelo agente (tool html_render do MCP hangar), desenhada no lugar da chamada.
// `ownTheme`: a página leva as próprias cores e o app não lhe passa o tema.
// `url`: site de verdade (modo URL); não há HTML para buscar, o app abre o endereço.
import { isLocalMachineUrl } from './machineImport';
import { reachedAgent } from './reachedAgent';
import { hangarToolName, parseToolJson } from './toolSheet';
import type { ChatEvent } from './types';

export type HtmlPageRef = { id: string; title: string; height: number | null; heights: Record<string, number>; ownTheme: boolean; url?: string };
export type PageFetchState = 'loading' | 'ready' | 'error' | 'expired';

const MIN = 80;
const MAX = 4000;
// Até onde o navegador mostra a página inteira; a WebView do Expo fica no `MAX`.
export const PAGE_MAX_WEB = 20_000;
const FALLBACK = 240;
// Mesma regra do `is_page_call` do nativo.
export function isHtmlRenderTool(name: string | null | undefined): boolean {
  return hangarToolName(name) === 'html_render';
}

// O resultado vem do agente: só objeto simples e só alturas finitas positivas chegam ao cálculo.
function cleanHeights(raw: unknown): Record<string, number> {
  if (!raw || typeof raw !== 'object' || Object.getPrototypeOf(raw) !== Object.prototype) return {};
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(raw)) if (typeof v === 'number' && Number.isFinite(v) && v > 0) out[k] = v;
  return out;
}

export function htmlPageFromResult(toolName: string | null | undefined, result: string | null | undefined): HtmlPageRef | null {
  if (!isHtmlRenderTool(toolName) || !result) return null;
  // Lista de blocos de MCP e o CallToolResult que o Codex grava chegam desembrulhados.
  const data = parseToolJson(result) as { hangar_page?: Record<string, unknown> } | undefined;
  const page = data?.hangar_page;
  if (!page || typeof page.id !== 'string' || typeof page.title !== 'string') return null;
  const ref: HtmlPageRef = { id: page.id, title: page.title, height: typeof page.height === 'number' ? page.height : null,
    heights: cleanHeights(page.heights), ownTheme: page.own_theme === true };
  // Só http(s): o app abre esse endereço direto.
  if (typeof page.url === 'string' && /^https?:\/\//i.test(page.url)) ref.url = page.url;
  return ref;
}

// Página anunciada pelo SSE `page` antes de a chamada chegar ao transcript: um script (Code Mode/REPL) só grava as
// chamadas ao terminar, e a página publicada antes de uma pergunta no mesmo script só aparecia depois da resposta.
export type LivePage = { page: HtmlPageRef; ts: number | null };

export function parseLivePage(data: string): LivePage | null {
  try {
    const d = JSON.parse(data);
    const page = htmlPageFromResult(typeof d?.tool === 'string' ? d.tool : null, data);
    return page ? { page, ts: typeof d.ts === 'number' && Number.isFinite(d.ts) ? d.ts : null } : null;
  } catch {
    return null;
  }
}

const NO_LIVE: readonly LivePage[] = [];

// O que ainda não tem cartão real: some quando um tool_result da conversa carregada traz a página de mesmo id.
// Publicada antes do início do trecho carregado, o cartão real dela fica no histórico que não veio: não entra.
// Só num turno (`working`/`awaiting_input`): com a sessão parada o transcript manda, porque script interrompido
// nunca grava o resultado e o cartão ficaria para sempre no fim. `state` null = ainda não lido, não decide.
// Devolve a mesma lista quando nada sai, para a linha que a desenha não redesenhar.
export function unseenLivePages(live: readonly LivePage[], events: readonly ChatEvent[], state: string | null): readonly LivePage[] {
  if (!live.length) return NO_LIVE;
  if (state !== null && state !== 'working' && state !== 'awaiting_input') return NO_LIVE;
  const names = new Map<string, string | null | undefined>();
  const seen = new Set<string>();
  let since: number | null = null;
  let turn: number | null = null;
  for (const ev of events) {
    if (since === null && ev.ts != null) since = ev.ts;
    // Começo do turno: a última mensagem da pessoa que chegou ao agente. A página de antes dela é de um turno que
    // acabou com o script interrompido e voltaria pelo reenvio da reconexão.
    if (reachedAgent(ev) && ev.ts != null && !ev.id.startsWith('pending')) turn = ev.ts;
    if (ev.kind === 'tool_use' && ev.tool_use_id) names.set(ev.tool_use_id, ev.tool_name);
  }
  // Segunda passada: um lote pode trazer o resultado antes da chamada.
  for (const ev of events) {
    if (ev.kind !== 'tool_result' || !ev.tool_use_id || ev.is_error) continue;
    const id = htmlPageFromResult(ev.tool_name ?? names.get(ev.tool_use_id), ev.result)?.id;
    if (id) seen.add(id);
  }
  if (turn !== null) since = turn;
  const out = live.filter((p) => !seen.has(p.page.id) && !(since !== null && p.ts !== null && p.ts < since));
  return out.length === live.length ? live : out.length ? out : NO_LIVE;
}

// Replay do hub e reconexão mandam a mesma página de novo: entra uma vez, na ordem de publicação.
export function addLivePage(live: readonly LivePage[], next: LivePage): readonly LivePage[] {
  return live.some((p) => p.page.id === next.page.id) ? live : [...live, next];
}

const clamp = (n: number, max: number) => Math.min(max, Math.max(MIN, Math.round(n)));

export function reservedHeight(ref: HtmlPageRef, width: number, max = MAX): number {
  const ws = Object.keys(ref.heights).map(Number).filter((w) => ref.heights[String(w)] > 0);
  if (!ws.length) return FALLBACK;
  const near = ws.reduce((a, b) => (Math.abs(b - width) < Math.abs(a - width) ? b : a));
  return clamp(ref.heights[String(near)], max);
}

export function frameHeight(ref: HtmlPageRef, width: number, reported: number | null, max = MAX): number {
  const natural = reported ?? reservedHeight(ref, width, max);
  return clamp(ref.height != null ? Math.min(ref.height, natural) : natural, max);
}

// Página com `100vh` e mais alguma coisa mede sempre um pouco além da moldura: crescer com ela não acaba nunca. Recusa a
// mesma sobra repetida, só quando foi a moldura que mexeu na altura (`viewport`): conteúdo novo sempre passa.
export function frameGrowthGuard(): (reported: number, frame: number, viewport: boolean) => boolean {
  let extra = 0, times = 0;
  return (reported, frame, viewport) => {
    const next = reported - frame;
    times = viewport && next > 0 && next <= 64 && next === extra ? times + 1 : 0;
    extra = next;
    return times < 2;
  };
}

// `code` é o `detail.code` do corpo JSON da resposta: só o servidor de páginas diz `erro_pagina_expirou`;
// um 404 genérico (convidado, rota ausente no Python) é erro, não página vencida.
export function pageFetchState(status: number | 'network', code?: string | null): PageFetchState {
  if (status === 404 && code === 'erro_pagina_expirou') return 'expired';
  if (typeof status === 'number' && status >= 200 && status < 300) return 'ready';
  return 'error';
}

export function pageUrls(base: string, session: string, id: string) {
  const root = `${base}/api/sessions/${encodeURIComponent(session)}/pages/${encodeURIComponent(id)}`;
  return {
    raw: `${root}?raw=1`,
    source: `${root}?raw=1&source=1`,
    isolated: root,
    shot: (theme: 'dark' | 'light', width: number) => `${root}/shot?theme=${theme}&width=${Math.round(width)}`,
  };
}

// As cores-base que o cliente tira do próprio tema; as derivadas (`--card`, `--primary`, `--ring`…) a página calcula
// delas, e a que o cliente não tem (`--info`, `--chart-5/6`) fica com o padrão do esquema guardado na página.
const VARS = ['--background', '--foreground', '--muted-foreground', '--surface', '--border', '--accent', '--accent-foreground',
  '--danger', '--warning', '--success', '--code-background', '--chart-1', '--chart-2', '--chart-3', '--chart-4',
  '--font-sans', '--font-mono'];

// Lê do app (por nome da variável da página) o valor real do tema; vazio fica com o padrão injetado.
export function themeVariables(get: (name: string) => string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const v of VARS) { const x = get(v).trim(); if (x) out[v] = x; }
  return out;
}

const THEME_BLOCK = /(<style id="hangar-theme" data-base="([^"]*)"([^>]*)>)[\s\S]*?(<\/style>)/;
const unquote = (v: string) => v.replaceAll('&quot;', '"');

// Troca só o conteúdo do bloco de tema que o servidor injeta; os atributos ficam para as trocas seguintes. Parte das
// cores do esquema guardadas pelo servidor (`data-dark`/`data-light`, ausentes em página antiga) e aplica as do app
// por cima, como a troca ao vivo da página. Uma regra para a PWA e o app.
export function themedPageDocument(html: string, scheme: 'dark' | 'light', vars: Record<string, string>): string {
  const own = Object.entries(vars).map(([k, v]) => `${k}:${v}`).join(';');
  return html.replace(THEME_BLOCK, (_all, open: string, base: string, attrs: string, close: string) => {
    const defaults = new RegExp(` data-${scheme}="([^"]*)"`).exec(attrs)?.[1] ?? '';
    return `${open}:root{color-scheme:${scheme};${unquote(defaults)}${own}}${unquote(base)}${close}`;
  });
}

// Fonte da página: o servidor já tira o tema e a ponte. Erro HTTP sobe para a tela mostrar.
export async function fetchPageSource(url: string, headers: Record<string, string>): Promise<string> {
  const r = await fetch(url, { headers });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.text();
}

// Nome do arquivo salvo: o título sem o que os sistemas de arquivo recusam, até 120 caracteres. Mesma regra no nativo.
export function pageFileName(title: string): string {
  const name = [...title.replace(/[\\/:*?"<>|\u0000-\u001f\u007f]/g, ' ').split(/\s+/).filter(Boolean).join(' ')].slice(0, 120).join('').trim();
  return `${name || 'pagina'}.html`;
}

// Tela cheia da página (como o HtmlRenderDialog do T3): zoom de 50% a 200% em degraus de 25%.
export const PAGE_ZOOM_MIN = 0.5;
export const PAGE_ZOOM_MAX = 2;
export const PAGE_ZOOM_STEP = 0.25;
// Roda (px) que vale um degrau: touchpad manda muitos eventos pequenos.
export const PAGE_ZOOM_WHEEL_STEP = 50;
export type PageZoomAction = 'in' | 'out' | 'reset';

export function stepPageZoom(zoom: number, action: PageZoomAction): number {
  if (action === 'reset') return 1;
  const next = zoom + (action === 'in' ? PAGE_ZOOM_STEP : -PAGE_ZOOM_STEP);
  // Arredonda ao degrau: somar 0,25 seguidas vezes não acumula erro de ponto flutuante.
  return Math.min(PAGE_ZOOM_MAX, Math.max(PAGE_ZOOM_MIN, Math.round(next / PAGE_ZOOM_STEP) * PAGE_ZOOM_STEP));
}

export function pageZoomLabel(zoom: number): string {
  return `${Math.round(zoom * 100)}%`;
}

export function pageZoomKey(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey?: boolean }): PageZoomAction | null {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return null;
  if (e.key === '=' || e.key === '+') return 'in';
  if (e.key === '-' || e.key === '_') return 'out';
  if (e.key === '0') return 'reset';
  return null;
}

// Convenção do DOM: delta negativo é roda para cima, que amplia, como no navegador.
export function wheelZoom(pending: number, deltaY: number): { action: PageZoomAction | null; pending: number } {
  const total = pending + deltaY;
  if (Math.abs(total) < PAGE_ZOOM_WHEEL_STEP) return { action: null, pending: total };
  return { action: total < 0 ? 'in' : 'out', pending: 0 };
}

// Endereço que só existe na máquina da sessão: o celular abriria o próprio 127.0.0.1.
export function localSiteUrl(url: string): boolean {
  try { return /^https?:/i.test(url) && isLocalMachineUrl(url); } catch { return false; }
}

// O túnel abre `http://localhost:<porta>`, que disca 127.0.0.1 ou ::1: outro host (127.0.0.3, app.localhost) e login
// na URL levariam a outro destino.
const TUNNEL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]', '0.0.0.0', '[::]']);

// Porta e caminho do site local, para o túnel de portas do celular abrir o mesmo endereço na máquina da sessão.
export function localSiteTarget(url: string): { port: number; path: string } | null {
  if (!localSiteUrl(url)) return null;
  try {
    const u = new URL(url);
    if (u.protocol !== 'http:' || !TUNNEL_HOSTS.has(u.hostname) || u.username || u.password) return null;
    // A barra invertida da busca ficaria crua e a rota do túnel recusaria o caminho inteiro.
    const rest = `${u.search}${u.hash}`.replaceAll('\\', '%5C');
    return { port: u.port ? Number(u.port) : 80, path: `${u.pathname || '/'}${rest}` };
  } catch { return null; }
}

// Site (modo URL) só vive no nativo; fora dele o cartão abre o endereço e não há o que ampliar.
export function pageExpandable(ref: HtmlPageRef, state: PageFetchState): boolean {
  return !ref.url && state === 'ready';
}

export type HostMessage = { kind: 'height'; height: number; viewport: boolean } | { kind: 'link'; url: string } | { kind: 'copy'; text: string };

// A ponte que o servidor injeta segura o envio de formulário na página (`form.submit()` vira nada); a de servidor
// anterior não, e o envio trocaria a página da moldura por outra. O trecho é o mesmo que o teste do servidor confere
// (`form_submit_stays_in_the_page_except_method_dialog`, em `pages/theme.rs`).
const FORM_GUARD = 'HTMLFormElement.prototype.submit=function(){';

// Sandbox da moldura da página na PWA: formulário só liberado com a ponte que o segura.
export function pageSandbox(html: string): string {
  return html.includes(FORM_GUARD) ? 'allow-scripts allow-forms allow-modals' : 'allow-scripts allow-modals';
}

// Mensagem da página do agente, não confiável: só altura finita positiva, link http(s) e texto a copiar. Chega como texto
// do WebView do app ou como objeto do postMessage do PWA.
export function parseHostMessage(data: unknown): HostMessage | null {
  let d: unknown = data;
  if (typeof d === 'string') {
    try { d = JSON.parse(d); } catch { return null; }
  }
  if (!d || typeof d !== 'object') return null;
  const { method, params } = d as { method?: unknown; params?: { height?: unknown; viewport?: unknown; url?: unknown; text?: unknown } };
  const h = params?.height;
  if (method === 'ui/notifications/size-changed' && typeof h === 'number' && Number.isFinite(h) && h > 0) {
    return { kind: 'height', height: h, viewport: params?.viewport === true };
  }
  const url = params?.url;
  if (method === 'ui/open-link' && typeof url === 'string' && /^https?:\/\//i.test(url)) return { kind: 'link', url };
  // A página não conseguiu gravar na área de transferência (sandbox, contexto inseguro): o app grava por ela.
  const text = params?.text;
  if (method === 'ui/copy' && typeof text === 'string') return { kind: 'copy', text };
  return null;
}
