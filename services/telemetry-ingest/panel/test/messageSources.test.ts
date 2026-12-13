import { test } from "node:test";
import assert from "node:assert/strict";
import { messageSources } from "../src/lib/messageSources.ts";

const sent = (dims: Record<string, string>, count: number) => ({ event: "message_sent", dims, count, machines: 2 });

test("soma só os envios do período, sem duplicar a série diária ou atribuir autoria pelo antigo origin", () => {
  const rows = [
    sent({ provider: "claude", sent_by: "person" }, 3),
    sent({ provider: "codex", sent_by: "person" }, 1),
    sent({ sent_by: "hangar" }, 3),
    sent({ sent_by: "agent" }, 2),
    sent({ origin: "person" }, 1),
    { ...sent({ sent_by: "person" }, 22), event: "turn_finished" },
    { ...sent({ sent_by: "agent" }, 9), event: "mcp_tool" },
  ];
  const result = messageSources({ by_dims: rows, trend: rows.map(r => ({ ...r, day: "2026-12-11" })) });
  assert.equal(result.total, 10);
  assert.equal(result.legacy, 1);
  assert.deepEqual(result.items.map(i => [i.key, i.count, i.share]), [
    ["person", 4, 0.4], ["hangar", 3, 0.3], ["agent", 2, 0.2], ["unknown", 1, 0.1],
  ]);
  assert.deepEqual(result.byDay.get("2026-12-11"), { person: 4, hangar: 3, agent: 2, unknown: 1 });
});

test("origem futura e incerta somam com as antigas em cada dia, só a ausência conta como legado", () => {
  const first = [sent({ sent_by: "unknown" }, 2), sent({ origin: "session" }, 3)];
  const second = [sent({ sent_by: "future" }, 4), sent({ sent_by: "agent" }, 2)];
  const result = messageSources({
    by_dims: [...first, ...second],
    trend: [...first.map(r => ({ ...r, day: "2026-12-10" })), ...second.map(r => ({ ...r, day: "2026-12-11" }))],
  });
  assert.equal(result.legacy, 3);
  assert.deepEqual(result.items.find(i => i.key === "unknown"), { key: "unknown", count: 9, share: 9 / 11 });
  assert.equal(result.byDay.get("2026-12-10")?.unknown, 5);
  assert.equal(result.byDay.get("2026-12-11")?.unknown, 4);
});

test("período sem mensagens fica vazio e não gera percentuais", () => {
  const result = messageSources({ by_dims: [], trend: [] });
  assert.equal(result.total, 0);
  assert.deepEqual(result.items, []);
  assert.equal(result.byDay.size, 0);
});
