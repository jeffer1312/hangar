// Fim do login OAuth que volta pelo app (`hangar://slack/callback`): o app repassa code e state ao servidor
// que começou o login, sem nuvem no meio.
import { integrationsFetchForServer } from './api';
import type { Server } from './servers';

export interface OAuthCallbackParams { state: string; code?: string; error?: string }

/** O retorno do login, e não convite, importação ou par. */
export const isOAuthCallbackLink = (link: string): boolean => /^hangar:\/\/slack\/callback(?:[?#]|$)/.test(link);

/** `hangar://slack/callback?code=…&state=…` (ou `error=…`); outro link ou sem `state` dá `null`. */
export function parseOAuthCallback(link: string): OAuthCallbackParams | null {
  if (!isOAuthCallbackLink(link)) return null;
  let url: URL;
  try { url = new URL(link); } catch { return null; }
  const state = url.searchParams.get('state');
  const code = url.searchParams.get('code');
  const error = url.searchParams.get('error');
  if (!state || (!code && !error)) return null;
  return { state, ...(code ? { code } : {}), ...(error ? { error } : {}) };
}

/** `true` só quando o servidor confirma o login (`{"ok":true}`); a recusa dele lança como nas outras rotas. */
export async function finishIntegrationOAuth(s: Server, params: OAuthCallbackParams): Promise<boolean> {
  const query = new URLSearchParams({ state: params.state });
  if (params.code) query.set('code', params.code);
  if (params.error) query.set('error', params.error);
  // Sem o Accept a rota responde a página do navegador.
  const res = await integrationsFetchForServer<{ ok?: unknown }>(s, `/api/integrations/oauth/callback?${query}`,
    { headers: { Accept: 'application/json' } }, 30_000);
  return res?.ok === true;
}
