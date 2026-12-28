import type { ConnectAccount, ConnectEvent, ConnectOverview } from "./types";

export type Method = "google" | "email" | "password";
export const METHOD: Record<Method, string> = { google: "Google", email: "E-mail", password: "Senha" };

// O que a pessoa fez, quando deu certo e quando não deu.
const ACTION: Record<string, [string, string]> = {
  login: ["Entrou com senha", "Tentou entrar com senha"],
  login_email: ["Entrou com código do e-mail", "Tentou entrar com código do e-mail"],
  login_google: ["Entrou pelo Google", "Tentou entrar pelo Google"],
  login_code: ["Pediu código por e-mail", "Pediu código por e-mail"],
  signup: ["Criou a conta com senha", "Tentou criar a conta com senha"],
  link_google: ["Vinculou o Google", "Tentou vincular o Google"],
  unlink_google: ["Desvinculou o Google", "Tentou desvincular o Google"],
  email_change: ["Pediu para trocar o e-mail", "Tentou trocar o e-mail"],
  email_confirm: ["Confirmou o e-mail", "Tentou confirmar o e-mail"],
  reset_request: ["Pediu código para trocar a senha", "Pediu código para trocar a senha"],
  reset_confirm: ["Trocou a senha pelo e-mail", "Tentou trocar a senha pelo e-mail"],
  password_change: ["Trocou a senha", "Tentou trocar a senha"],
  delete_account: ["Apagou a conta", "Tentou apagar a conta"],
  followup: ["Recebeu o e-mail de ajuda", "E-mail de ajuda"],
  lookup: ["Buscou o nome", "Buscou o nome"],
};
const EVENT_METHOD: Record<string, Method> = {
  login: "password", signup: "password", reset_request: "password", reset_confirm: "password", password_change: "password",
  login_email: "email", login_code: "email", login_google: "google", link_google: "google", unlink_google: "google",
};
export const eventMethod = (kind: string): Method | null => EVENT_METHOD[kind] ?? null;

type Tone = "ok" | "warn" | "bad";
// Tom do resultado: ok deu certo; warn foi engano ou desistência; bad é senha errada, bloqueio ou falha do serviço.
const OUTCOME: Record<string, [string, Tone]> = {
  ok: ["Feito", "ok"],
  created: ["Conta criada", "ok"],
  sent: ["Enviado", "ok"],
  code_pending: ["Código já enviado", "ok"],
  deleted: ["Conta apagada", "ok"],
  account: ["Achou a conta", "ok"],
  guest: ["Achou convidado", "ok"],
  none: ["Nome não encontrado", "warn"],
  no_account: ["Conta não existe", "warn"],
  no_email: ["Conta sem e-mail", "warn"],
  invalid: ["Dados inválidos", "warn"],
  taken: ["Já em uso", "warn"],
  cancelled: ["Desistiu", "warn"],
  unproven: ["E-mail sem confirmação", "warn"],
  wrong_password: ["Senha errada", "bad"],
  wrong_code: ["Código errado", "bad"],
  denied: ["Recusado", "bad"],
  inactive: ["Conta desativada", "bad"],
  rate_limited: ["Bloqueado por excesso", "bad"],
  capped: ["Limite de e-mails", "bad"],
  email_capped: ["Limite de e-mails", "bad"],
  mail_failed: ["E-mail não saiu", "bad"],
  unavailable: ["Serviço indisponível", "bad"],
  error: ["Erro do serviço", "bad"],
};
// O mesmo resultado, com o nome certo para aquela ação.
const OUTCOME_OF: Record<string, string> = {
  "login|ok": "Entrou", "login_email|ok": "Entrou", "login_google|ok": "Entrou",
  "link_google|ok": "Vinculado", "unlink_google|ok": "Desvinculado", "email_confirm|ok": "Confirmado",
  "login_email|denied": "Código errado ou vencido", "reset_confirm|denied": "Código errado ou vencido", "email_confirm|denied": "Código errado ou vencido",
  "signup|taken": "Nome já em uso", "link_google|taken": "Google de outra conta",
};
export const outcome = (o: string, kind = ""): [string, Tone] => {
  const [label, tone] = OUTCOME[o] ?? [o, "warn"];
  return [OUTCOME_OF[kind + "|" + o] ?? label, tone];
};
// Só o tom bad é falha: nome não encontrado é busca de rotina e não acende o alerta.
export const failed = (e: Pick<ConnectEvent, "outcome">) => outcome(e.outcome)[1] === "bad";
export const nameLabel = (n: string) => (n === "<guest>" ? "convidado" : n === "<invalid>" ? "nome inválido" : n === "<email>" ? "não identificado" : n);

// A ação foi feita e só o e-mail dela não saiu.
const MAIL_ONLY = new Set(["mail_failed", "email_capped", "capped"]);
export const action = (kind: string, result: string) => ACTION[kind]?.[outcome(result)[1] === "ok" || MAIL_ONLY.has(result) ? 0 : 1] ?? kind;

// Quem entra sem senha cria a conta na primeira entrada: o Connect grava a entrada, e a conta nasce no mesmo instante.
const SAME_MOMENT = 5000;
export function eventAction(e: ConnectEvent, born?: string) {
  if (e.outcome === "ok" && born && Math.abs(Date.parse(e.at) - Date.parse(born)) <= SAME_MOMENT) {
    if (e.kind === "login_google") return "Criou a conta pelo Google";
    if (e.kind === "login_email") return "Criou a conta com código do e-mail";
  }
  return action(e.kind, e.outcome);
}

// O e-mail confirmado abre qualquer conta com um código: só conta como jeito de entrar quando foi usado ou é o único.
export function methods(a: ConnectAccount): Method[] {
  const out: Method[] = [];
  if (a.google_linked_at) out.push("google");
  if (a.email_confirmed && (a.last_email_login || (!a.google_linked_at && !a.has_password))) out.push("email");
  if (a.has_password) out.push("password");
  return out;
}

export const lastUse = (a: ConnectAccount): string | null =>
  [a.last_session, ...a.devices.map(d => d.last_used)].reduce<string | null>((max, t) => (t && (!max || t > max) ? t : max), null);

const midnight = (t: number) => new Date(t).setHours(0, 0, 0, 0);
export const daysAgo = (iso: string, now: number) => Math.round((midnight(now) - midnight(Date.parse(iso))) / 86_400_000);
const part = (d: Date, o: Intl.DateTimeFormatOptions) => d.toLocaleDateString("pt-BR", o).replace(".", "");
const time = (d: Date) => d.toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
const dayMonthName = (d: Date) => d.getDate() + " " + part(d, { month: "short" });
const weekday = (d: Date) => part(d, { weekday: "short" }) + "., " + dayMonthName(d);
const sameYear = (d: Date, now: number) => d.getFullYear() === new Date(now).getFullYear();

// "hoje, 09:12", "27 dez, 18:31" ou "3 nov 2025".
export function stamp(iso: string, now: number) {
  const d = new Date(iso);
  return daysAgo(iso, now) <= 0 ? "hoje, " + time(d) : sameYear(d, now) ? dayMonthName(d) + ", " + time(d) : dayMonthName(d) + " " + d.getFullYear();
}

const plural = (n: number, one: string, many: string) => "há " + n + " " + (n === 1 ? one : many);
// Quando a conta entrou: a data e, embaixo, há quanto tempo.
export function joined(iso: string, now: number): [string, string] {
  const d = new Date(iso), days = daysAgo(iso, now);
  if (days <= 0) {
    const min = Math.max(0, Math.round((now - d.getTime()) / 60_000));
    return ["hoje, " + time(d), min < 1 ? "agora" : min < 60 ? "há " + min + " min" : "há " + Math.round(min / 60) + " h"];
  }
  const since = days === 1 ? "ontem, " + time(d) : days < 30 ? plural(days, "dia", "dias") : days < 365 ? plural(Math.floor(days / 30), "mês", "meses") : plural(Math.floor(days / 365), "ano", "anos");
  return [days < 7 ? weekday(d) : dayMonthName(d) + " " + d.getFullYear(), since];
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
export function accountGroup(iso: string, now: number) {
  const d = new Date(iso), days = daysAgo(iso, now);
  if (days <= 0) return "Hoje";
  if (days < 7) return "Últimos 7 dias";
  return capital(part(d, { month: "long" })) + (sameYear(d, now) ? "" : " de " + d.getFullYear());
}
export function eventDay(iso: string, now: number) {
  const days = daysAgo(iso, now);
  return days <= 0 ? "Hoje" : days === 1 ? "Ontem" : capital(weekday(new Date(iso)));
}
// Junta os vizinhos do mesmo rótulo, na ordem em que vieram.
export function runs<T>(items: T[], label: (item: T) => string): { label: string; items: T[] }[] {
  const out: { label: string; items: T[] }[] = [];
  for (const item of items) {
    const l = label(item), last = out[out.length - 1];
    if (last?.label === l) last.items.push(item); else out.push({ label: l, items: [item] });
  }
  return out;
}

export type Sort = "joined" | "used" | "name";
export const sortAccounts = (accounts: ConnectAccount[], by: Sort) => [...accounts].sort((a, b) =>
  by === "name" ? a.name.localeCompare(b.name) : by === "used" ? (lastUse(b) ?? "").localeCompare(lastUse(a) ?? "") : b.created_at.localeCompare(a.created_at));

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
  const oldest = Math.min(now, ...o.events.map(e => Date.parse(e.at)));
  const cut = (since: number) => o.events_total > o.events.length && oldest > since;
  const machines = o.accounts.flatMap(a => a.machines);
  const devices = o.accounts.flatMap(a => a.devices);
  return {
    accounts: o.accounts.length,
    new7d: o.accounts.filter(a => daysAgo(a.created_at, now) < 7).length,
    new30d: o.accounts.filter(a => daysAgo(a.created_at, now) < 30).length,
    google: o.accounts.filter(a => a.google_linked_at).length,
    used7d: o.accounts.filter(a => Date.parse(lastUse(a) ?? "") >= now - 7 * DAY).length,
    inactive: o.accounts.filter(a => !a.active).length,
    machines: machines.length,
    online: machines.filter(m => m.online).length,
    devices: devices.filter(d => d.status === "approved").length,
    pending: devices.filter(d => d.status === "pending").length,
    fails24h: o.events.filter(e => failed(e) && Date.parse(e.at) >= now - DAY).length,
    groups: failureGroups(o.events, now - 7 * DAY),
    cut24h: cut(now - DAY),
    cut7d: cut(now - 7 * DAY),
  };
}
