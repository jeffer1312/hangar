import { keepPreviousData, QueryCache, QueryClient, useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import type { ConnectAccount, ConnectOverview, Summary, Trail } from "./types";

export class HttpError extends Error {
  readonly status: number;
  readonly code?: string;
  constructor(status: number, code?: string) {
    super(code ? "HTTP " + status + " (" + code + ")" : "HTTP " + status);
    this.status = status;
    this.code = code;
  }
}
export const isUnauthorized = (e: unknown) => e instanceof HttpError && e.status === 401;

export async function api<T>(path: string, init?: RequestInit & { json?: unknown }): Promise<T> {
  const { json, ...rest } = init ?? {};
  let res: Response;
  try {
    res = await fetch(path, { cache: "no-store", ...rest, ...(json === undefined ? {} : { body: JSON.stringify(json), headers: { "content-type": "application/json" } }) });
  } catch (e) {
    if ((e as Error).name === "AbortError") throw e;
    throw new Error("Sem conexão com o servidor.");
  }
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new HttpError(res.status, body?.error);
  }
  return (res.status === 204 ? undefined : await res.json()) as T;
}

export const queryClient: QueryClient = new QueryClient({
  // Sessão que acabou em qualquer leitura: `me` relê, recebe 401 e o app volta à entrada.
  queryCache: new QueryCache({ onError: (e, query) => { if (isUnauthorized(e) && query.queryKey[0] !== "me") queryClient.invalidateQueries({ queryKey: ["me"] }); } }),
  defaultOptions: { queries: { retry: (n, e) => !isUnauthorized(e) && n < 1, retryDelay: 1500, staleTime: 15_000 } },
});

export const REFRESH_MS = 60_000;

// Com o canal ao vivo aberto, a releitura vem dele; sem ele, a cada minuto com a página visível.
export function useSummary(days: number, live: boolean) {
  return useQuery({
    queryKey: ["data", days],
    queryFn: ({ signal }) => api<Summary>("/panel/data?days=" + days, { signal }),
    placeholderData: keepPreviousData,
    refetchInterval: live ? false : REFRESH_MS,
  });
}

// O mesmo número no período anterior sai da janela maior que o receptor já serve; 90 dias não têm com o que comparar.
const WIDER: Record<number, number> = { 7: 30, 30: 90 };
export function useWider(days: number, live: boolean) {
  const wider = WIDER[days];
  return useQuery({ queryKey: ["data", wider], queryFn: ({ signal }) => api<Summary>("/panel/data?days=" + wider, { signal }), enabled: !!wider,
    refetchInterval: live ? false : REFRESH_MS }).data;
}

export function useTrail(machine: string | undefined, day: string | undefined) {
  return useQuery({
    queryKey: ["trail", machine, day],
    queryFn: ({ signal }) => api<Trail>("/panel/trail?" + new URLSearchParams({ machine: machine!, day: day! }), { signal }),
    enabled: !!machine && !!day,
    placeholderData: keepPreviousData,
  });
}

// Sem configuração ou conta que não é do dono: é resposta, não falha, e não muda até o próximo deploy.
type ConnectOff = "connect_off" | "connect_forbidden";
const offCode = (e: unknown) => (e instanceof HttpError && (e.code === "connect_off" || e.code === "connect_forbidden") ? (e.code as ConnectOff) : null);

// O Connect não avisa por canal ao vivo: relê a cada minuto com a página visível.
export function useConnect() {
  const query = useQuery({
    queryKey: ["connect"],
    queryFn: async ({ signal }): Promise<{ view?: ConnectOverview; off?: ConnectOff }> => {
      try { return { view: await api<ConnectOverview>("/panel/connect", { signal }) }; }
      catch (e) { const off = offCode(e); if (off) return { off }; throw e; }
    },
    refetchInterval: q => (q.state.data?.off ? false : REFRESH_MS),
    retry: (n, e) => !isUnauthorized(e) && n < 3,
  });
  // Sem nenhuma leitura boa, a nova tentativa apaga o erro da consulta: a contagem de erros é que fica.
  return { ...query, data: query.data?.view, off: query.data?.off, lost: query.isError || (!query.data && query.errorUpdateCount > 0) };
}

const limitKey = (account: string) => ["machine-limit", account];

// `null` é sem limite. A conta muda na leitura guardada: a próxima releitura só confirma.
export function useMachineLimit(account: string) {
  const client = useQueryClient();
  const save = useMutation({
    mutationKey: limitKey(account),
    // A falha não some sozinha: fica até outro envio ou até mexer no limite.
    gcTime: Infinity,
    mutationFn: (machine_limit: number | null) => api<void>("/panel/connect/accounts/" + encodeURIComponent(account) + "/machine-limit", { method: "PUT", json: { machine_limit } }),
    onSuccess: async (_, machine_limit) => {
      await client.cancelQueries({ queryKey: ["connect"] });
      client.setQueryData<{ view?: ConnectOverview }>(["connect"], old => old?.view && { ...old, view: { ...old.view, accounts: old.view.accounts.map(a => (a.name === account ? { ...a, machine_limit } : a)) } });
    },
    // A resposta pode ter se perdido com o limite já gravado: relê para mostrar o que vale.
    onError: e => client.invalidateQueries({ queryKey: [isUnauthorized(e) ? "me" : "connect"] }),
  });
  const forget = () => {
    const cache = client.getMutationCache();
    for (const m of cache.findAll({ mutationKey: limitKey(account) })) cache.remove(m);
    save.reset();
  };
  return { save, forget };
}

// O último envio desta conta, mesmo com o controle já fora da tela; `unsaved` é o limite que falhou e não vale no Connect.
export function useLastLimit(account: ConnectAccount): { pending: boolean; error: Error | null; unsaved?: number | null } {
  const last = useMutationState({ filters: { mutationKey: limitKey(account.name) }, select: m => m.state }).at(-1);
  const sent = last?.variables as number | null | undefined;
  const failed = last?.status === "error" && sent !== account.machine_limit;
  return { pending: last?.status === "pending", error: failed ? last.error : null, unsaved: failed ? sent : undefined };
}

export function useMe() {
  return useQuery({ queryKey: ["me"], queryFn: () => api<{ email: string }>("/panel/api/me"), retry: false, staleTime: Infinity });
}

// Pacote novo no receptor: relê o resumo e o dia aberto do caminho, juntando avisos seguidos.
// O servidor manda `ping` a cada 20 s; sem nada por este tempo, a conexão está meio aberta e é refeita.
const SILENCE_MS = 50_000;

export function useLive(enabled: boolean) {
  const client = useQueryClient();
  const [live, setLive] = useState(false);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!enabled || typeof EventSource === "undefined") return;
    const source = new EventSource("/panel/events");
    let timer = 0, silence = 0, opened = round > 0;
    const reread = () => {
      // Página escondida só marca como velho: relê quando voltar à tela.
      const refetchType = document.hidden ? "none" : "active";
      client.invalidateQueries({ queryKey: ["data"], refetchType });
      client.invalidateQueries({ queryKey: ["trail"], refetchType });
    };
    const heard = () => { clearTimeout(silence); silence = window.setTimeout(() => setRound(r => r + 1), SILENCE_MS); };
    source.onopen = () => {
      setLive(true);
      heard();
      // Reconectou: o que chegou enquanto estava fora não avisou ninguém.
      if (opened) reread();
      opened = true;
    };
    source.onerror = () => setLive(source.readyState === EventSource.OPEN);
    source.addEventListener("ping", heard);
    source.addEventListener("batch", () => { heard(); clearTimeout(timer); timer = window.setTimeout(reread, 1200); });
    return () => { clearTimeout(timer); clearTimeout(silence); source.close(); setLive(false); };
  }, [enabled, client, round]);
  return live;
}
