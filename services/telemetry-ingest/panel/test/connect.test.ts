// Roda com `npm test`: falhas de entrada do Connect juntas por tipo, nome e resultado.
import { test } from "node:test";
import assert from "node:assert/strict";
import { accountGroup, action, connectView, eventDay, failureGroups, lastUse, machineUse, methods, runs, sortAccounts } from "../src/lib/connect.ts";
import type { ConnectAccount, ConnectEvent } from "../src/lib/types.ts";

const ev = (at: string, kind: string, name: string, outcome: string, ip = "1.1.1.1"): ConnectEvent => ({ at, kind, name, ip, outcome });
const now = Date.parse("2026-11-30T12:00:00Z");

test("falha junta por tipo, nome e resultado; sucesso, busca de rotina e falha antiga ficam fora", () => {
  const events = [
    ev("2026-11-30T11:00:00Z", "login", "ana", "wrong_password", "1.1.1.1"),
    ev("2026-11-30T11:30:00Z", "login", "ana", "wrong_password", "2.2.2.2"),
    ev("2026-11-30T11:40:00Z", "login", "ana", "wrong_password", "2.2.2.2"),
    ev("2026-11-30T11:50:00Z", "login", "ana", "ok"),
    ev("2026-11-30T10:00:00Z", "lookup", "bia", "none"),
    ev("2026-11-01T10:00:00Z", "login", "caio", "rate_limited"),
  ];
  assert.deepEqual(failureGroups(events, now - 7 * 86_400_000), [
    { key: "login|ana|wrong_password", kind: "login", name: "ana", outcome: "wrong_password", count: 3, ips: 2, last: "2026-11-30T11:40:00Z" },
  ]);
});

test("lista cortada com a mais antiga dentro da janela marca a contagem como piso", () => {
  const o = { accounts: [], events: [ev("2026-11-30T11:00:00Z", "login", "ana", "wrong_password"), ev("2026-11-30T09:00:00Z", "login", "ana", "wrong_password")], events_total: 5000 };
  assert.deepEqual([connectView(o, now).cut24h, connectView(o, now).cut7d], [true, true]);
  assert.deepEqual([connectView({ ...o, events_total: 2 }, now).cut24h], [false]);
});

test("resumo conta contas desativadas e falhas das últimas 24 h", () => {
  const m = (online: boolean, status: "approved" | "pending" | null) => ({ name: "pc", created_at: "", last_seen: null, online, status });
  const d = (status: "approved" | "pending") => ({ name: "cel", status, created_at: "", approved_at: null });
  const v = connectView({
    accounts: [
      { name: "ana", active: true, created_at: "", last_session: null, machines: [m(true, "approved"), m(false, "pending")], devices: [d("approved"), d("pending")] },
      { name: "bia", active: false, created_at: "", last_session: null, machines: [], devices: [d("approved")] },
    ],
    events: [ev("2026-11-30T11:00:00Z", "login", "ana", "wrong_password"), ev("2026-11-30T10:00:00Z", "lookup", "zed", "none"), ev("2026-11-28T11:00:00Z", "login", "ana", "error"), ev("2026-11-30T11:00:00Z", "login", "ana", "ok")],
    events_total: 4,
  }, now);
  assert.deepEqual({ ...v, groups: v.groups.length }, { accounts: 2, new7d: 0, new30d: 0, google: 0, used7d: 0, inactive: 1, fails24h: 1, groups: 2, cut24h: false, cut7d: false });
});

const local = (day: number, hour: number, month = 11, year = 2026) => new Date(year, month, day, hour).toISOString();
const noon = new Date(2026, 11, 28, 12).getTime();
const account = (name: string, created_at: string, more: Partial<ConnectAccount> = {}): ConnectAccount => ({ name, active: true, created_at, last_session: null, machines: [], devices: [], ...more });

test("formas de entrar: o e-mail só aparece quando foi usado ou é a única", () => {
  const at = local(1, 9), of = (more: Partial<ConnectAccount>) => methods(account("ana", at, more));
  assert.deepEqual(of({ google_linked_at: at, email_confirmed: true }), ["google"]);
  assert.deepEqual(of({ google_linked_at: at, email_confirmed: true, last_email_login: at }), ["google", "email"]);
  assert.deepEqual(of({ apple_linked_at: at, email_confirmed: true }), ["apple"]);
  assert.deepEqual(of({ email_confirmed: true }), ["email"]);
  assert.deepEqual(of({ email_confirmed: true, has_password: true }), ["password"]);
  assert.deepEqual(of({}), []);
});

test("máquinas da conta contra o limite dela", () => {
  const pc = { name: "pc", created_at: "", last_seen: null, online: false, status: null };
  const of = (n: number, machine_limit?: number | null) => machineUse(account("ana", local(1, 9), { machines: Array(n).fill(pc), machine_limit })).full;
  assert.deepEqual([of(2, 3), of(3, 3), of(4, 3), of(9, null), of(9)], [false, true, true, false, false]);
});

test("contas saem da mais nova para a mais velha, juntas por hoje, semana e mês", () => {
  const accounts = [account("a", local(10, 9, 10)), account("b", local(28, 8)), account("c", local(24, 9)), account("d", local(3, 9)), account("e", local(20, 9, 11, 2025))];
  const groups = runs(sortAccounts(accounts, "joined"), a => accountGroup(a.created_at, noon));
  assert.deepEqual(groups.map(g => [g.label, g.items.map(a => a.name)]), [["Hoje", ["b"]], ["Últimos 7 dias", ["c"]], ["Dezembro", ["d"]], ["Novembro", ["a"]], ["Dezembro de 2025", ["e"]]]);
  assert.deepEqual([eventDay(local(28, 1), noon), eventDay(local(27, 23), noon)], ["Hoje", "Ontem"]);
});

test("último uso é o mais recente entre a entrada e os aparelhos", () => {
  const device = { name: "cel", status: "approved" as const, created_at: "", approved_at: null, last_used: local(27, 9) };
  assert.equal(lastUse(account("ana", local(1, 9), { last_session: local(20, 9), devices: [device] })), local(27, 9));
  assert.equal(lastUse(account("ana", local(1, 9))), null);
});

test("a frase diz só o que aconteceu, e e-mail de aviso que não saiu não é falha de entrada", () => {
  assert.equal(action("login_google", "created"), "Criou a conta pelo Google");
  assert.equal(action("login_google", "ok"), "Entrou pelo Google");
  assert.equal(action("login_google", "cancelled"), "Tentou entrar pelo Google");
  // Conta criada, só o e-mail dela não saiu; no pedido de exclusão, sem o código nada foi apagado.
  assert.equal(action("signup", "mail_failed"), "Criou a conta com senha");
  assert.equal(action("delete_account", "mail_failed"), "Tentou apagar a conta");
  const lost = ["followup", "signup", "login_code"].map(kind => ev("2026-11-30T11:00:00Z", kind, "ana", "mail_failed"));
  assert.deepEqual(failureGroups(lost, 0).map(g => g.kind), ["login_code"]);
});
