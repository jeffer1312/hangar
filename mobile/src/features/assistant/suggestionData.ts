import { useCallback, useEffect, useState } from 'react';
import {
  accountUsedPct, errorText, getCodexAccountsForServer, getProvidersForServer, getRootsForServer, listClaudeConfigsForServer, modelOptionsForServer, probeServerResponse,
  cotaDaConta, scanDirForServer,
  type CotaContaResumo, type ModelOption, type Server,
} from '@hangar/core';

// O que os menus da frase leem de cada máquina, guardado um minuto: abrir de novo o mesmo menu não espera a rede. Uma entrada
// por chave, trocada na releitura, que leva junto o último valor bom.
const TTL = 60_000;
type Entry = { at: number; value: Promise<unknown>; last?: { data: unknown } };
const cache = new Map<string, Entry>();

function cached<T>(key: string, load: () => Promise<T>): Promise<T> {
  const hit = cache.get(key);
  if (hit && Date.now() - hit.at < TTL) return hit.value as Promise<T>;
  const entry: Entry = { at: Date.now(), value: Promise.resolve(), last: hit?.last };
  // Falha não fica guardada: a próxima leitura tenta de novo.
  entry.value = load().then((data) => { entry.last = { data }; return data; }, (e: unknown) => { entry.at = 0; throw e; });
  cache.set(key, entry);
  return entry.value as Promise<T>;
}

const lastGood = <T,>(key: string) => cache.get(key)?.last as { data: T } | undefined;
const stale = (key: string) => { const hit = cache.get(key); if (hit) hit.at = 0; };

export type Loaded<T> = { status: 'loading' } | { status: 'ok'; data: T } | { status: 'error'; error: string };

/** Lê pela chave; `null` não lê. O último valor bom aparece na hora enquanto a releitura corre. */
export function useLoaded<T>(key: string | null, load: () => Promise<T>): Loaded<T> & { retry: () => void } {
  const [tries, setTries] = useState(0);
  const [state, setState] = useState<{ key: string; value: Loaded<T> } | null>(null);
  useEffect(() => {
    if (!key) return;
    let alive = true;
    const known = lastGood<T>(key);
    setState({ key, value: known ? { status: 'ok', data: known.data } : { status: 'loading' } });
    cached(key, load).then(
      (data) => { if (alive) setState({ key, value: { status: 'ok', data } }); },
      (e: unknown) => { if (alive && !known) setState({ key, value: { status: 'error', error: errorText(e) } }); },
    );
    return () => { alive = false; };
    // `load` muda a cada render; quem decide a leitura é a chave.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, tries]);
  const retry = useCallback(() => { if (key) stale(key); setTries((n) => n + 1); }, [key]);
  const known = key ? lastGood<T>(key) : undefined;
  const value: Loaded<T> = state && state.key === key ? state.value : known ? { status: 'ok', data: known.data } : { status: 'loading' };
  return { ...value, retry };
}

const serverKey = (server: Server) => `${server.id}\n${server.baseUrl}`;

export interface AccountChoice { id: string; label: string; usedPct: number | null }

/** As contas do agente na máquina, como a lista dele as identifica (Claude: o config dir; Codex: o id), com o uso. */
export function accountsKey(server: Server | undefined, provider: string | null): string | null {
  return server && (provider === 'claude' || provider === 'codex' || !provider) ? `accounts\n${provider ?? 'claude'}\n${serverKey(server)}` : null;
}
export async function loadAccounts(server: Server, provider: string | null): Promise<AccountChoice[]> {
  if (provider === 'codex') {
    return (await getCodexAccountsForServer(server)).map((a) => ({ id: a.id, label: a.name, usedPct: null }));
  }
  const [configs, cotas] = await Promise.all([
    listClaudeConfigsForServer(server),
    // Sem cota lida a lista vem sem o número, como na Nova sessão; o corpo que não vira JSON também.
    probeServerResponse(server, '/api/cotas').then((r) => (r.ok ? r.json() as Promise<CotaContaResumo[]> : [])).catch((error: unknown): CotaContaResumo[] => {
      console.warn(`[assistente] cota das contas não veio de ${server.id}`, error);
      return [];
    }),
  ]);
  return configs.map((c) => {
    const used = accountUsedPct(cotaDaConta(cotas, c.path));
    return { id: c.path, label: c.label, usedPct: used === null ? null : Math.round(used) };
  });
}

export type ProviderProbe = Record<string, { disponivel: boolean; motivo: string | null; default?: boolean }>;
export const providersKey = (server: Server | undefined) => (server ? `providers\n${serverKey(server)}` : null);
export const loadProviders = (server: Server): Promise<ProviderProbe> => getProvidersForServer(server);

/** As pastas de projeto da máquina, como a Nova sessão lista: o que há dentro de cada raiz liberada. */
export const projectsKey = (server: Server | undefined) => (server ? `projects\n${serverKey(server)}` : null);
export const loadProjects = async (server: Server): Promise<string[]> => {
  const roots = await getRootsForServer(server);
  const scans = await Promise.all(roots.map((root) => scanDirForServer(server, root.path).catch(() => ({ entries: [] }))));
  return scans.flatMap((scan) => scan.entries.map((entry) => entry.path));
};

/** O caminho digitado conferido na máquina: dentro de uma raiz liberada e existente (`ok`), ausente ou fora das raízes. O
 * `~` vira a pasta pessoal que as raízes deixam ver. */
export type TypedFolder = { path: string; state: 'ok' | 'missing' | 'outside' };
export const typedFolderKey = (server: Server | undefined, typed: string | null) => (server && typed ? `typed\n${typed}\n${serverKey(server)}` : null);
export async function checkTypedFolder(server: Server, typed: string): Promise<TypedFolder> {
  const roots = (await getRootsForServer(server)).map((r) => r.path.replace(/\/+$/, ''));
  const home = roots.map((r) => /^\/(home|Users)\/[^/]+/.exec(r)?.[0]).find(Boolean);
  const raw = typed.trim();
  const path = (raw.startsWith('~') && home ? home + raw.slice(1) : raw).replace(/\/+$/, '') || '/';
  const root = roots.filter((r) => path === r || path.startsWith(`${r}/`)).sort((a, b) => b.length - a.length)[0];
  if (!root) return { path, state: 'outside' };
  const scan = await scanDirForServer(server, root, path === root ? undefined : path);
  return { path, state: scan.error ? 'missing' : 'ok' };
}

/** Os modelos do agente na conta da frase (Claude: o config dir; Codex: o id); sem conta, os da conta padrão da máquina. */
export const modelsKey = (server: Server | undefined, provider: string, account: string | null) =>
  (server ? `models\n${provider}\n${account ?? ''}\n${serverKey(server)}` : null);
export const loadModels = async (server: Server, provider: string, account: string | null): Promise<ModelOption[]> =>
  (await modelOptionsForServer(server, provider, null, provider === 'claude' ? account : null, provider === 'codex' ? account : null)).models;
