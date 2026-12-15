// Fim do login OAuth que volta pelo app (`hangar://slack/callback`): o app repassa code e state ao servidor
// que começou o login, sem nuvem no meio.
import { errorDetail, integrationsPageForServer } from './api';
import type { Server } from './servers';

export interface OAuthCallbackParams { state: string; code?: string; error?: string }
export type OAuthCallbackOutcome = { ok: true } | { ok: false; reason: string };

/** `hangar://slack/callback?code=…&state=…` (ou `error=…`); outro link ou sem `state` dá `null`. */
export function parseOAuthCallback(link: string): OAuthCallbackParams | null {
  let url: URL;
  try { url = new URL(link); } catch { return null; }
  if (url.protocol !== 'hangar:' || url.host !== 'slack' || url.pathname !== '/callback') return null;
  const state = url.searchParams.get('state');
  const code = url.searchParams.get('code');
  const error = url.searchParams.get('error');
  if (!state || (!code && !error)) return null;
  return { state, ...(code ? { code } : {}), ...(error ? { error } : {}) };
}

const ENTITIES: Record<string, string> = { '&lt;': '<', '&gt;': '>', '&quot;': '"', '&#x27;': "'", '&amp;': '&' };

/** O texto do `<p>` da página que a rota devolve (o servidor escapa só estas cinco entidades). */
function pageReason(text: string): string {
  const body = /<p>([\s\S]*?)<\/p>/.exec(text)?.[1];
  return body === undefined ? text : body.replace(/&(?:lt|gt|quot|#x27|amp);/g, (e) => ENTITIES[e]);
}

export async function finishIntegrationOAuth(s: Server, params: OAuthCallbackParams): Promise<OAuthCallbackOutcome> {
  const query = new URLSearchParams({ state: params.state });
  if (params.code) query.set('code', params.code);
  if (params.error) query.set('error', params.error);
  let res: Response;
  try {
    res = await integrationsPageForServer(s, `/api/integrations/oauth/callback?${query}`, 30_000);
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
  // Só o sucesso é 200 com página; recusa do OAuth vem em página fora de 2xx, e a das outras travas em JSON.
  const page = (res.headers.get('content-type') ?? '').startsWith('text/html');
  if (res.ok && page) return { ok: true };
  return { ok: false, reason: page ? pageReason(await res.text()) : `${res.status}: ${await errorDetail(res)}` };
}
