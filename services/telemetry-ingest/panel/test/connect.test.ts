// Roda com `npm test`: falhas de entrada do Connect juntas por tipo, nome e resultado.
import { test } from "node:test";
import assert from "node:assert/strict";
import { connectView, failureGroups } from "../src/lib/connect.ts";
import type { ConnectEvent } from "../src/lib/types.ts";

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

test("resumo conta online, liberados, pendentes e falhas das últimas 24 h", () => {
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
  assert.deepEqual({ ...v, groups: v.groups.length }, { accounts: 2, inactive: 1, machines: 2, online: 1, devices: 2, pending: 2, fails24h: 1, groups: 2, cut24h: false, cut7d: false });
});
