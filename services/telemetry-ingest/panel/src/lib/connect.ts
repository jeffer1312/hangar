import type { ConnectEvent, ConnectOverview } from "./types";

export const KIND: Record<string, string> = { login: "Entrar", signup: "Criar conta", lookup: "Buscar nome" };

// Tom do resultado: ok entrou; warn foi engano de digitação; bad é senha errada, bloqueio ou falha do serviço.
export const OUTCOME: Record<string, [string, "ok" | "warn" | "bad"]> = {
  ok: ["Entrou", "ok"],
  created: ["Conta criada", "ok"],
  account: ["Achou a conta", "ok"],
  guest: ["Achou convidado", "ok"],
  none: ["Nome não encontrado", "warn"],
  no_account: ["Conta não existe", "warn"],
  invalid: ["Dados inválidos", "warn"],
  taken: ["Nome já em uso", "warn"],
  wrong_password: ["Senha errada", "bad"],
  inactive: ["Conta desativada", "bad"],
  rate_limited: ["Bloqueado por excesso", "bad"],
  error: ["Erro do serviço", "bad"],
};
export const outcome = (o: string): [string, "ok" | "warn" | "bad"] => OUTCOME[o] ?? [o, "bad"];
// Só o tom bad é falha: nome não encontrado é busca de rotina e não acende o alerta.
export const failed = (e: ConnectEvent) => outcome(e.outcome)[1] === "bad";
export const nameLabel = (n: string) => (n === "<guest>" ? "convidado" : n === "<invalid>" ? "nome inválido" : n);

export interface FailureGroup { key: string; kind: string; name: string; outcome: string; count: number; ips: number; last: string }

const DAY = 86_400_000;

// Falhas desde `since`, juntas por tipo, nome e resultado: a que mais repetiu primeiro.
export function failureGroups(events: ConnectEvent[], since: number): FailureGroup[] {
  const groups = new Map<string, FailureGroup & { seen: Set<string> }>();
  for (const e of events) {
    if (!failed(e) || Date.parse(e.at) < since) continue;
    const key = e.kind + "|" + e.name + "|" + e.outcome;
    const g = groups.get(key) ?? { key, kind: e.kind, name: e.name, outcome: e.outcome, count: 0, ips: 0, last: e.at, seen: new Set() };
    g.count++;
    g.seen.add(e.ip);
    g.ips = g.seen.size;
    if (e.at > g.last) g.last = e.at;
    groups.set(key, g);
  }
  return [...groups.values()].map(({ seen: _, ...g }) => g).sort((a, b) => b.count - a.count || b.last.localeCompare(a.last));
}

export function connectView(o: ConnectOverview, now: number) {
  // A lista vem cortada nas mais recentes: se a mais antiga cai dentro da janela, a contagem é só um piso.
  const oldest = o.events.length ? Date.parse(o.events[o.events.length - 1].at) : now;
  const cut = (since: number) => o.events_total > o.events.length && oldest > since;
  const machines = o.accounts.flatMap(a => a.machines);
  const devices = o.accounts.flatMap(a => a.devices);
  return {
    accounts: o.accounts.length,
    inactive: o.accounts.filter(a => !a.active).length,
    machines: machines.length,
    online: machines.filter(m => m.online).length,
    devices: devices.filter(d => d.status === "approved").length,
    pending: devices.filter(d => d.status === "pending").length + machines.filter(m => m.status === "pending").length,
    fails24h: o.events.filter(e => failed(e) && Date.parse(e.at) >= now - DAY).length,
    groups: failureGroups(o.events, now - 7 * DAY),
    cut24h: cut(now - DAY),
    cut7d: cut(now - 7 * DAY),
  };
}
