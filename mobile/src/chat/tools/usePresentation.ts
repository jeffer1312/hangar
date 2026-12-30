import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import type { WebView } from 'react-native-webview';
import { apiFetchForServer, presentationReply, sendInputForServer, themedPageDocument, type HtmlPageRef, type PresentationAsk } from '@hangar/core';
import { useServers } from '../../stores/servers';
import type { ThemeParams } from './pageDocument';
import { takeGesture } from './pageGesture';
import { withDeviceViewport } from './pageViewport';

type Kept = { id: string; key: string; title: string; html: string };
type KeptReply = { id: string; title: string; html: string; presentation?: { key?: string } | null };

const json = (method: string, body: unknown): RequestInit => ({ method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });

// Os pedidos da apresentação aberta: escolhas gravadas, guardadas e a resposta como mensagem da pessoa na sessão.
// `onSent`: a resposta saiu e a conversa volta à frente.
export function usePresentation({ page, sessionName, serverId, web, touchedAt, params, onSent }: {
  page: HtmlPageRef; sessionName: string; serverId: string; web: RefObject<WebView | null>; touchedAt: RefObject<number>; params: ThemeParams; onSent: () => void;
}) {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // Uma guardada aberta no lugar da publicada: as gravações passam a ser nela.
  const [kept, setKept] = useState<Kept | null>(null);
  const keptRef = useRef<Kept | null>(null);
  const onAsk = useCallback(async (ask: PresentationAsk) => {
    const key = keptRef.current?.key ?? page.presentation?.key;
    if (!server || !key || ask.key !== key) return;
    const reply = (ok: boolean | null, data?: unknown) => web.current?.injectJavaScript(presentationReply(ask.id, ok, data));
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
          const found = await call<KeptReply>(`/api/presentations/${encodeURIComponent(ask.page)}`);
          if (!found.presentation?.key) { reply(false); break; }
          const next = { id: found.id, key: found.presentation.key, title: found.title, html: found.html };
          keptRef.current = next;
          setKept(next);
          break;
        }
        case 'message': await sendInputForServer(server, sessionName, ask.text); reply(true); onSent(); break;
      }
    } catch {
      reply(false);
    }
  }, [server, page.id, page.presentation?.key, sessionName, web, touchedAt, onSent]);
  // Trocar o tema não refaz o documento, que recarregaria sem as escolhas de agora: a cor nova chega pela ponte.
  const paramsRef = useRef(params);
  useEffect(() => { paramsRef.current = params; }, [params]);
  const doc = useMemo(() => (kept ? withDeviceViewport(themedPageDocument(kept.html, paramsRef.current.theme, paramsRef.current.styles.variables)) : null), [kept]);
  return { onAsk, doc, title: kept?.title ?? null };
}
