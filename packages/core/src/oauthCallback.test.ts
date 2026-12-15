import { afterEach, describe, expect, it, vi } from 'vitest';
import { finishIntegrationOAuth, isOAuthCallbackLink, parseOAuthCallback } from './oauthCallback';

const server = { id: 'a', label: 'Servidor A', baseUrl: 'https://a.test', token: 'token-a' };
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

describe('retorno do login pelo app', () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it('só hangar://slack/callback é o retorno do login', () => {
    expect(isOAuthCallbackLink('hangar://slack/callback')).toBe(true);
    expect(isOAuthCallbackLink('hangar://slack/callback?code=c1&state=s1')).toBe(true);
    expect(isOAuthCallbackLink('hangar://slack/callback#x')).toBe(true);
    expect(isOAuthCallbackLink('hangar://slack/callbackx?state=s1')).toBe(false);
    expect(isOAuthCallbackLink('hangar://convite/h:8443/AB')).toBe(false);
  });

  it('lê code, error e state só de hangar://slack/callback', () => {
    expect(parseOAuthCallback('hangar://slack/callback?code=c1&state=s1')).toEqual({ state: 's1', code: 'c1' });
    expect(parseOAuthCallback('hangar://slack/callback?error=access_denied&state=s1')).toEqual({ state: 's1', error: 'access_denied' });
    expect(parseOAuthCallback('hangar://slack/callback?code=c1')).toBeNull();
    expect(parseOAuthCallback('hangar://slack/callback?state=s1')).toBeNull();
    expect(parseOAuthCallback('hangar://convite/h:8443/AB')).toBeNull();
    expect(parseOAuthCallback('hangar://slack/outra?code=c1&state=s1')).toBeNull();
  });

  it('repassa code e state ao servidor pedindo JSON, e só {"ok":true} é sucesso', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(json({ ok: true })).mockResolvedValueOnce(json({}));
    await expect(finishIntegrationOAuth(server, { state: 's 1', code: 'c/1' })).resolves.toBe(true);
    const [target, init] = fetchMock.mock.calls[0];
    const url = new URL(String(target));
    expect(url.origin + url.pathname).toBe('https://a.test/api/integrations/oauth/callback');
    expect(Object.fromEntries(url.searchParams)).toEqual({ state: 's 1', code: 'c/1' });
    expect((init?.headers as Record<string, string>).Accept).toBe('application/json');
    await expect(finishIntegrationOAuth(server, { state: 's1', code: 'c1' })).resolves.toBe(false);
  });

  it('recusa do servidor lança com o código e o motivo dele', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(json({
      detail: { code: 'integration_owner_only', params: {}, msg: 'só o dono administra integrações' },
    }, 403));
    await expect(finishIntegrationOAuth(server, { state: 's1', error: 'access_denied' }))
      .rejects.toMatchObject({ status: 403, code: 'integration_owner_only', message: expect.stringContaining('só o dono administra integrações') });
  });
});
