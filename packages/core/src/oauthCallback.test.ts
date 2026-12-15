import { afterEach, describe, expect, it, vi } from 'vitest';
import { finishIntegrationOAuth, parseOAuthCallback } from './oauthCallback';

const server = { id: 'a', label: 'Servidor A', baseUrl: 'https://a.test', token: 'token-a' };
const page = (title: string, body: string) =>
  `<!doctype html><html><head><title>${title}</title></head><body><h1>${title}</h1><p>${body}</p></body></html>`;

describe('retorno do login pelo app', () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it('lê code, error e state só de hangar://slack/callback', () => {
    expect(parseOAuthCallback('hangar://slack/callback?code=c1&state=s1')).toEqual({ state: 's1', code: 'c1' });
    expect(parseOAuthCallback('hangar://slack/callback?error=access_denied&state=s1')).toEqual({ state: 's1', error: 'access_denied' });
    expect(parseOAuthCallback('hangar://slack/callback?code=c1')).toBeNull();
    expect(parseOAuthCallback('hangar://slack/callback?state=s1')).toBeNull();
    expect(parseOAuthCallback('hangar://convite/h:8443/AB')).toBeNull();
    expect(parseOAuthCallback('hangar://slack/outra?code=c1&state=s1')).toBeNull();
  });

  it('repassa code e state ao servidor e entende a página de sucesso', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(page('Integração conectada', 'ok'), {
      headers: { 'content-type': 'text/html; charset=utf-8' },
    }));
    await expect(finishIntegrationOAuth(server, { state: 's 1', code: 'c/1' })).resolves.toEqual({ ok: true });
    const url = new URL(String(fetchMock.mock.calls[0][0]));
    expect(url.origin + url.pathname).toBe('https://a.test/api/integrations/oauth/callback');
    expect(Object.fromEntries(url.searchParams)).toEqual({ state: 's 1', code: 'c/1' });
  });

  it('200 em JSON não é a página de sucesso', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), {
      headers: { 'content-type': 'application/json' },
    }));
    await expect(finishIntegrationOAuth(server, { state: 's1', code: 'c1' })).resolves.toMatchObject({ ok: false });
  });

  it('recusa em JSON traz o motivo do servidor', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(JSON.stringify({
      detail: { code: 'integration_owner_only', params: {}, msg: 'só o dono administra integrações' },
    }), { status: 403, headers: { 'content-type': 'application/json' } }));
    const outcome = await finishIntegrationOAuth(server, { state: 's1', code: 'c1' });
    expect(outcome.ok).toBe(false);
    expect(outcome.ok ? '' : outcome.reason).toContain('só o dono administra integrações');
  });

  it('recusa do servidor vira o motivo escrito na página, sem HTML', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response(
      page('Falha ao conectar integração', 'invalid_grant: código &lt;x&gt; &amp; &quot;y&quot; &#x27;z&#x27;'),
      { status: 400, headers: { 'content-type': 'text/html; charset=utf-8' } }));
    await expect(finishIntegrationOAuth(server, { state: 's1', error: 'access_denied' }))
      .resolves.toEqual({ ok: false, reason: 'invalid_grant: código <x> & "y" \'z\'' });
  });
});
