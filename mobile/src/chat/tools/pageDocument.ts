import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import * as Clipboard from 'expo-clipboard';
import type { WebView } from 'react-native-webview';
import { useUnistyles } from 'react-native-unistyles';
import {
  baseOf, fetchPageSource, fileAuthHeader, pageFetchState, pageUrls, themedPageDocument, themeVariables, type CompareMode, type HtmlPageRef, type PageFetchState,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useCompareMode } from '../../stores/compareMode';
import { registerMemoryTrimmer } from '../../net/memoryTrim';
import { openPageLink, showError, takeGesture } from './pageGesture';
import { tokenVars } from './pageTheme';
import { insertInHead, withDeviceViewport } from './pageViewport';

export type ThemeParams = { theme: 'dark' | 'light'; styles: { variables: Record<string, string> } };

const applyScript = (p: ThemeParams) => `window.__hangarApply&&window.__hangarApply(${JSON.stringify(p)});true`;

const compareScript = (mode: CompareMode) => `window.__hangarCompare&&window.__hangarCompare(${JSON.stringify(mode)});true`;

// A escolha vai no documento: aplicada depois de carregar, o cartão nasceria com a altura do outro modo e a conversa pularia.
function withCompareMode(doc: string): string {
  const { mode } = useCompareMode.getState();
  return mode && doc.includes('__hangarCompareMode') ? insertInHead(doc, `<script>window.__hangarCompareMode=${JSON.stringify(mode)}</script>`) : doc;
}

// Só o documento inicial carrega; qualquer navegação da página (link, location, window.open) para.
// ponytail: no Android a lib libera a navegação se o JS não responder em 250 ms (JS travado deixa
// passar); fechar isso de vez exige filtro nativo.
export const onlyInitial = (r: { url: string }) => r.url === 'about:blank' || r.url.startsWith('about:srcdoc');

// A lista desmonta o cartão fora da tela: voltar a ele não busca de novo nem pula de altura.
// ponytail: teto fixo de entradas, a mais antiga sai primeiro.
const CACHE_MAX = 20;
const cache = new Map<string, { html: string; reported: number | null }>();
function remember(key: string, entry: { html: string; reported: number | null }) {
  cache.delete(key);
  cache.set(key, entry);
  if (cache.size > CACHE_MAX) cache.delete(cache.keys().next().value as string);
}

/** Libera o HTML guardado das páginas quando o app vai para segundo plano. */
export function clearPageDocumentCache(): void {
  cache.clear();
}

registerMemoryTrimmer(clearPageDocumentCache);

// Altura nova da página: devolve se mudou, e guarda no cache para o cartão voltar sem pular.
export function rememberReported(key: string, height: number): boolean {
  const hit = cache.get(key);
  if (hit?.reported === height) return false;
  if (hit) hit.reported = height;
  return true;
}

// Cópia que a página pediu (`ui/copy`), com a mesma regra do link: sozinha ela não troca a área de transferência.
function copyPageText(text: string, touchedAt: { current: number }): void {
  if (takeGesture(touchedAt)) Clipboard.setStringAsync(text).catch(showError);
}

// A WebView da página, no cartão e na tela cheia: sem tema próprio, o do app entra ao carregar e a cada troca, sem
// recarregar; `touched` marca o toque do leitor que libera um link ou uma cópia.
export function usePageWebView(params: ThemeParams, own: boolean) {
  const web = useRef<WebView>(null);
  const touchedAt = useRef(0);
  const applyTheme = useCallback(() => { if (!own) web.current?.injectJavaScript(applyScript(params)); }, [params, own]);
  useEffect(applyTheme, [applyTheme]);
  // Escolha feita com a página já aberta: o antes e depois sai igual em toda a conversa e na tela cheia.
  const compare = useCompareMode((s) => s.mode);
  const applyCompare = useCallback(() => { if (compare) web.current?.injectJavaScript(compareScript(compare)); }, [compare]);
  useEffect(applyCompare, [applyCompare]);
  const applyHost = useCallback(() => { applyTheme(); applyCompare(); }, [applyTheme, applyCompare]);
  const touched = useCallback(() => { touchedAt.current = Date.now(); }, []);
  const openLink = useCallback((url: string) => openPageLink(url, touchedAt), []);
  const copy = useCallback((text: string) => copyPageText(text, touchedAt), []);
  // Só com toque do leitor: a página não troca sozinha a preferência dele.
  const chooseCompare = useCallback((mode: CompareMode) => {
    const store = useCompareMode.getState();
    if (mode !== store.mode && takeGesture(touchedAt)) store.choose(mode);
  }, []);
  return { web, applyHost, chooseCompare, touched, touchedAt, openLink, copy };
}

// Documento da página com o tema do app: a mesma busca e o mesmo cache para o cartão e a tela cheia.
export function usePageDocument(page: HtmlPageRef, sessionName: string, serverId?: string) {
  const { theme, rt } = useUnistyles();
  // A página mora na máquina da sessão, que nem sempre é a ativa.
  const server = useServers((s) => (serverId ? s.servers.find((x) => x.id === serverId) ?? null : s.active()));
  // Primitivos: o objeto do servidor muda a cada atualização da store e refaria a busca.
  const base = server ? baseOf(server) : null;
  const auth = server ? fileAuthHeader(server).Authorization ?? '' : '';
  const key = `${server?.id ?? ''}|${sessionName}|${page.id}`;
  const [state, setState] = useState<PageFetchState>(() => (cache.has(key) ? 'ready' : 'loading'));
  const [raw, setRaw] = useState(() => cache.get(key)?.html ?? '');
  const [reported, setReported] = useState<number | null>(() => cache.get(key)?.reported ?? null);

  const scheme = rt.themeName === 'light' ? 'light' : 'dark';
  const params = useMemo<ThemeParams>(() => {
    const vars = tokenVars(theme.tokens, theme.base.fontMono);
    return { theme: scheme, styles: { variables: themeVariables((n) => vars[n] ?? '') } };
  }, [scheme, theme.tokens, theme.base.fontMono]);
  const paramsRef = useRef(params);
  useEffect(() => { paramsRef.current = params; }, [params]);

  const seq = useRef(0);
  const load = useCallback(async () => {
    const n = ++seq.current;
    cache.delete(key);
    setState('loading');
    setReported(null);
    try {
      if (!base) throw new Error('no-server');
      const r = await fetch(pageUrls(base, sessionName, page.id).raw, { headers: { Authorization: auth } });
      // O 404 da página vencida traz o código; sem ele (convidado, rota ausente) é erro.
      const code = r.status === 404 ? await r.json().then((b) => b?.detail?.code, () => null) : null;
      const next = pageFetchState(r.status, code);
      const text = next === 'ready' ? await r.text() : '';
      if (n !== seq.current) return;
      // A apresentação volta com as escolhas de agora: guardada aqui, reabriria com as de antes.
      if (next === 'ready' && !page.presentation) remember(key, { html: text, reported: null });
      setRaw(text);
      setState(next);
    } catch {
      if (n === seq.current) setState(pageFetchState('network'));
    }
  }, [base, auth, key, sessionName, page.id, page.presentation]);

  useEffect(() => {
    // Página trocada: o que estava na tela era da anterior.
    const hit = cache.get(key);
    if (hit) { seq.current++; setRaw(hit.html); setReported(hit.reported); setState('ready'); }
    else void load();
    return () => { seq.current++; };
  }, [key, load]);

  // Tema próprio: a página fica como foi desenhada, sem as cores do app.
  const doc = useMemo(() => withCompareMode(withDeviceViewport(raw && !page.ownTheme ? themedPageDocument(raw, paramsRef.current.theme, paramsRef.current.styles.variables) : raw)), [raw, page.ownTheme]);
  // Fonte: a página como o agente escreveu (o servidor tira o tema e a ponte). Erro sobe para a tela mostrar.
  const loadSource = useCallback(async () => {
    if (!base) throw new Error('no-server');
    return fetchPageSource(pageUrls(base, sessionName, page.id).source, { Authorization: auth });
  }, [base, auth, sessionName, page.id]);
  return { key, state, doc, reported, setReported, load, params, loadSource };
}
