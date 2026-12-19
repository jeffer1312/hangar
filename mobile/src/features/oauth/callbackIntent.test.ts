import { describe, expect, test } from 'vitest';
import { redirectSystemPath } from '../../../app/+native-intent';

describe.each([true, false])('retorno do login pelo app: initial=%s', (initial) => {
  test('leva code/error e state à tela do retorno, sem o resto da consulta', () => {
    const path = redirectSystemPath({ path: 'hangar://slack/callback?code=c%2F1&state=s1&extra=x', initial });
    const url = new URL(path, 'hangar://app');
    expect(url.pathname).toBe('/slack/callback');
    expect(Object.fromEntries(url.searchParams)).toEqual({ state: 's1', code: 'c/1' });
    const denied = new URL(redirectSystemPath({ path: 'hangar://slack/callback?error=access_denied&state=s1', initial }), 'hangar://app');
    expect(Object.fromEntries(denied.searchParams)).toEqual({ state: 's1', error: 'access_denied' });
  });

  test('retorno sem state cai na tela, que diz que o login expirou', () => {
    expect(redirectSystemPath({ path: 'hangar://slack/callback?code=c1', initial })).toBe('/slack/callback');
  });

  test('convite continua indo ao convite', () => {
    expect(redirectSystemPath({ path: 'hangar://convite/h.test:8443/ABCDEFGH', initial })).not.toContain('slack');
  });
});
