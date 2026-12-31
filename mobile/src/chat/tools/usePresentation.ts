import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import type { WebView } from 'react-native-webview';
import { apiFetchForServer, presentationReply, sendInputForServer, themedPageDocument, type HtmlPageRef, type PresentationAsk } from '@hangar/core';
import { useServers } from '../../stores/servers';
import type { ThemeParams } from './pageDocument';
import { takeGesture } from './pageGesture';
import { withDeviceViewport } from './pageViewport';

export type Kept = { id: string; key: string; title: string; html: string; ownTheme: boolean };
type KeptReply = { id: string; title: string; html: string; own_theme?: boolean; presentation?: { key?: string } | null };

const asKept = (r: KeptReply): Kept | null => (r.presentation?.key ? { id: r.id, key: r.presentation.key, title: r.title, html: r.html, ownTheme: r.own_theme === true } : null);

const json = (method: string, body: unknown): RequestInit => ({ method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });

// Os pedidos da apresentação aberta: escolhas gravadas, guardadas e a resposta como mensagem da pessoa na sessão.
// `onSent`: a resposta saiu e a conversa volta à frente; `onFailed`: não saiu, e a tela pode já ter fechado. `expired`: a página sumiu com a sessão, e a tela procura a cópia guardada dela.
// `kept` mora na tela porque a WebView também segue o tema da guardada.
export function usePresentation({ page, sessionName, serverId, web, touchedAt, params, onSent, onFailed, expired, kept, setKept }: {
  page: HtmlPageRef; sessionName: string; serverId: string; web: RefObject<WebView | null>; touchedAt: RefObject<number>; params: ThemeParams; onSent: () => void; onFailed: () => void;
  expired: boolean; kept: Kept | null; setKept: (kept: Kept) => void;
}) {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // Uma guardada aberta no lugar da publicada: as gravações passam a ser nela.
  const keptRef = useRef<Kept | null>(null);
  const show = useCallback((next: Kept) => { keptRef.current = next; setKept(next); }, [setKept]);
  // Só depois de procurar a cópia a tela diz que a apresentação expirou.
  const [miss, setMiss] = useState<'gone' | 'failed' | null>(null);
  const wanted = expired && !!page.presentation && !!server && !kept;
  const searching = wanted && miss == null;
  useEffect(() => {
    if (!searching || !server) return;
    let live = true;
    apiFetchForServer<KeptReply>(server, `/api/presentations/${encodeURIComponent(page.id)}`, undefined, 15000).then((reply) => {
      if (!live) return;
      const found = asKept(reply);
      if (found) show(found); else setMiss('failed');
    }, (e: { status?: number }) => {
      // Só a ausência (ou o convidado, que não lê as guardadas) confirma que expirou; o resto deixa tentar de novo.
      if (live) setMiss(e.status === 404 || e.status === 403 ? 'gone' : 'failed');
    });
    return () => { live = false; };
  }, [searching, server, page.id, show]);
  const onAsk = useCallback(async (ask: PresentationAsk) => {
    const key = keptRef.current?.key ?? page.presentation?.key;
    if (!server || !key || ask.key !== key) return;
    // A tela que já mostra outra apresentação não recebe a resposta da anterior.
    const from = keptRef.current;
    const reply = (ok: boolean | null, data?: unknown) => { if (keptRef.current === from) web.current?.injectJavaScript(presentationReply(ask.id, ok, data)); };
    const call = <T,>(path: string, init?: RequestInit) => apiFetchForServer<T>(server, path, init, 15000);
    const own = `/api/sessions/${encodeURIComponent(sessionName)}/pages/${encodeURIComponent(page.id)}`;
    const saved = keptRef.current ? `/api/presentations/${encodeURIComponent(keptRef.current.id)}/state` : null;
    // Só logo depois de um toque: sozinha a página não fala com a sessão nem mexe nas guardadas.
    if ((ask.op === 'message' || ask.op === 'kept_open' || ask.op === 'kept_delete') && !takeGesture(touchedAt as { current: number })) { reply(false); return; }
    reply(null);
    try {
      switch (ask.op) {
        case 'state': await call(saved ?? `${own}/state`, json('PUT', { state: ask.state })); reply(true); break;
        case 'keep': await call(saved ?? `${own}/keep`, json(saved ? 'PUT' : 'POST', { state: ask.state })); reply(true); break;
        case 'kept': reply(true, await call('/api/presentations')); break;
        case 'kept_delete': await call(`/api/presentations/${encodeURIComponent(ask.page)}`, { method: 'DELETE' }); reply(true); break;
        case 'kept_open': {
          const next = asKept(await call<KeptReply>(`/api/presentations/${encodeURIComponent(ask.page)}`));
          if (!next) reply(false);
          else if (keptRef.current === from) show(next);
          break;
        }
        case 'message': await sendInputForServer(server, sessionName, ask.text); reply(true); onSent(); break;
      }
    } catch {
      reply(false);
      if (ask.op === 'message') onFailed();
    }
  }, [server, page.id, page.presentation?.key, sessionName, web, touchedAt, onSent, onFailed, show]);
  // Trocar o tema não refaz o documento, que recarregaria sem as escolhas de agora: a cor nova chega pela ponte.
  const paramsRef = useRef(params);
  useEffect(() => { paramsRef.current = params; }, [params]);
  const doc = useMemo(() => (kept ? withDeviceViewport(kept.ownTheme ? kept.html : themedPageDocument(kept.html, paramsRef.current.theme, paramsRef.current.styles.variables)) : null), [kept]);
  return { onAsk, doc, title: kept?.title ?? null, searching, failed: wanted && miss === 'failed', retry: useCallback(() => setMiss(null), []) };
}
