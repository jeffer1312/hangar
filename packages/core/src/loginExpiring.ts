// Evento `login_expiring` da lista do dono: contas Claude cujo login vence em até 24 h ou já venceu.
import * as m from './paraglide/messages';

export interface LoginExpiringAccount { label: string; expires_at: number }
export interface LoginExpiringEvent { accounts: LoginExpiringAccount[] }

/** Evento torto devolve `null` (o anterior fica); conta fora do formato sai da lista. Lista vazia = sem aviso. */
export function parseLoginExpiringEvent(data: string): LoginExpiringEvent | null {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return null; }
  const accounts = (raw as { accounts?: unknown } | null)?.accounts;
  if (!Array.isArray(accounts)) return null;
  return { accounts: accounts.flatMap((a) => {
    const { label, expires_at } = (a ?? {}) as { label?: unknown; expires_at?: unknown };
    return typeof label === 'string' && typeof expires_at === 'number' && Number.isFinite(expires_at) ? [{ label, expires_at }] : [];
  }) };
}

/** Linha do aviso de uma conta; `expires_at` em segundos, `nowMs` em milissegundos. */
export function loginExpiringText(account: LoginExpiringAccount, nowMs: number): string {
  const left = account.expires_at - nowMs / 1000;
  if (left <= 0) return m.login_expiring_past({ label: account.label });
  if (left < 3600) return m.login_expiring_soon({ label: account.label });
  return m.login_expiring_hours({ label: account.label, hours: Math.ceil(left / 3600) });
}
