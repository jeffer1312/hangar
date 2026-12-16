import { describe, expect, it } from 'vitest';
import { loginExpiringText, parseLoginExpiringEvent } from './loginExpiring';
import * as m from './paraglide/messages';

describe('parseLoginExpiringEvent', () => {
  it('lê as contas e descarta a que vem fora do formato', () => {
    const data = JSON.stringify({ accounts: [
      { label: 'Felizardo 2', expires_at: 1765800000.0 },
      { label: 'sem prazo' },
      { label: 3, expires_at: 1 },
      null,
    ] });
    expect(parseLoginExpiringEvent(data)).toEqual({ accounts: [{ label: 'Felizardo 2', expires_at: 1765800000 }] });
  });

  it('lista vazia é evento válido (tira o aviso); frame torto devolve null', () => {
    expect(parseLoginExpiringEvent('{"accounts":[]}')).toEqual({ accounts: [] });
    expect(parseLoginExpiringEvent('{torto')).toBeNull();
    expect(parseLoginExpiringEvent('{}')).toBeNull();
    expect(parseLoginExpiringEvent('null')).toBeNull();
  });
});

describe('loginExpiringText', () => {
  const now = 1_765_800_000_000;
  const at = (seconds: number) => ({ label: 'Felizardo 2', expires_at: now / 1000 + seconds });

  it('vencido no instante ou antes', () => {
    expect(loginExpiringText(at(0), now)).toBe(m.login_expiring_past({ label: 'Felizardo 2' }));
    expect(loginExpiringText(at(-90), now)).toBe(m.login_expiring_past({ label: 'Felizardo 2' }));
  });

  it('menos de uma hora', () => {
    expect(loginExpiringText(at(1), now)).toBe(m.login_expiring_soon({ label: 'Felizardo 2' }));
    expect(loginExpiringText(at(3599), now)).toBe(m.login_expiring_soon({ label: 'Felizardo 2' }));
  });

  it('horas arredondadas para cima', () => {
    expect(loginExpiringText(at(3600), now)).toBe(m.login_expiring_hours({ label: 'Felizardo 2', hours: 1 }));
    expect(loginExpiringText(at(3601), now)).toBe(m.login_expiring_hours({ label: 'Felizardo 2', hours: 2 }));
    expect(loginExpiringText(at(23 * 3600 + 1), now)).toBe(m.login_expiring_hours({ label: 'Felizardo 2', hours: 24 }));
  });
});
