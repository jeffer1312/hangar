/** Evento `connect` da lista do dono: o endereço do Connect já conferido de fora, ou `null` sem ele. */
export interface ConnectEvent { host: string | null }

const HOST = /^[a-z0-9-]+(\.[a-z0-9-]+)+$/i;

/** Torto ou desconhecido = `null`: quem ouve mantém o último. */
export function parseConnectEvent(data: string): ConnectEvent | null {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return null; }
  if (typeof raw !== 'object' || raw === null || !('host' in raw)) return null;
  const { host } = raw as { host: unknown };
  if (host === null) return { host: null };
  return typeof host === 'string' && HOST.test(host) ? { host } : null;
}
