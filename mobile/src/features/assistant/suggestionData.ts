import { useCallback, useEffect, useState } from 'react';
import {
  accountUsedPct, errorText, getCodexAccountsForServer, getProvidersForServer, getRootsForServer, listClaudeConfigsForServer, modelOptionsForServer, probeServerResponse,
  apiFetchForServer, comTeto, cotaDaConta, folderPathKey, isTimeoutError, pickFolderRoot, scanDirForServer,
  type CotaContaResumo, type ModelOption, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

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

/** As pastas de projeto da máquina, como a Nova sessão lista: o que há dentro de cada raiz liberada. A leitura das raízes que
 * falha é erro (a tela mostra); a raiz que não leu fica de fora com o motivo em `error`. */
export type Projects = { roots: string[]; folders: string[]; error: string | null };
export const projectsKey = (server: Server | undefined) => (server ? `projects\n${serverKey(server)}` : null);
export const loadProjects = async (server: Server): Promise<Projects> => {
  const roots = (await getRootsForServer(server)).map((root) => root.path);
  let error: string | null = null;
  const folders: string[] = [];
  const scans = await Promise.allSettled(roots.map((root) => scanDirForServer(server, root)));
  scans.forEach((scan, i) => {
    if (scan.status === 'rejected') { error ??= `${roots[i]}: ${errorText(scan.reason)}`; return; }
    if (scan.value.error) error ??= `${roots[i]}: ${scan.value.error}`;
    folders.push(...scan.value.entries.map((entry) => entry.path));
  });
  return { roots, folders, error };
};

/** O que a pessoa digitou na busca da pasta, quando é caminho: absoluto (`/…`, `C:\\…`, `\\\\servidor\\…`) ou a pasta
 * pessoal (`~`, `~/…`), que o servidor abre. O resto é busca. */
export function typedFolder(query: string): string | null {
  const q = query.trim();
  return q === '~' || q.startsWith('~/') || q.startsWith('/') || q.startsWith('\\\\') || /^[A-Za-z]:[\\/]/.test(q) ? q : null;
}

export type TypedFolder = { state: 'use'; path: string } | { state: 'missing' | 'outside' } | { state: 'failed'; error: string };
/** O caminho digitado conferido na máquina: `use` com a pasta (o `~` aberto pelo servidor; o resto como foi digitado), `missing`,
 * `outside` das raízes liberadas, ou `failed` com o motivo. O absoluto vai à raiz que o contém; o `~` é tentado em cada raiz até uma aceitá-lo. */
export async function checkTypedFolder(server: Server, typed: string, roots: string[], signal?: AbortSignal): Promise<TypedFolder> {
  const home = typed.startsWith('~');
  const root = pickFolderRoot(roots.map((path) => ({ path })), typed);
  const candidates = home ? roots : root ? [root] : [];
  for (const candidate of candidates) {
    const qs = new URLSearchParams(folderPathKey(typed) === folderPathKey(candidate) ? { root: candidate } : { root: candidate, path: typed });
    const each = comTeto(signal, 8000);
    try {
      const scan = await apiFetchForServer<{ error?: string | null; path?: string }>(server, `/api/fs/scan?${qs}`, { signal: each });
      if (scan.error) return { state: 'failed', error: scan.error };
      if (!home) return { state: 'use', path: typed };
      // O servidor antigo não diz a pasta em que abriu o ~: gravar "~/x" literal criaria a sessão no lugar errado.
      return scan.path ? { state: 'use', path: scan.path } : { state: 'failed', error: m.assistant_suggest_path_server_old() };
    } catch (e) {
      // O cancelamento de quem chamou (a busca mudou) não é falha da pasta: sobe para ele descartar.
      if (signal?.aborted) throw e;
      if (isTimeoutError(e) || each.aborted) return { state: 'failed', error: m.assistant_suggest_path_timeout() };
      const status = (e as { status?: number } | null)?.status;
      if (status === 404) return { state: 'missing' };
      // O `~` fora desta raiz (400 escapa, 403 não liberada): a próxima pode tê-lo.
      if (home && (status === 400 || status === 403)) continue;
      return { state: 'failed', error: errorText(e) };
    }
  }
  return { state: 'outside' };
}

/** Os modelos do agente na conta da frase (Claude: o config dir; Codex: o id); sem conta, os da conta padrão da máquina. */
export const modelsKey = (server: Server | undefined, provider: string, account: string | null) =>
  (server ? `models\n${provider}\n${account ?? ''}\n${serverKey(server)}` : null);
export const loadModels = async (server: Server, provider: string, account: string | null): Promise<ModelOption[]> =>
  (await modelOptionsForServer(server, provider, null, provider === 'claude' ? account : null, provider === 'codex' ? account : null)).models;
