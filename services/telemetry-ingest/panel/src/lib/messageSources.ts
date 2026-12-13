import type { Summary } from "./types";

export const MESSAGE_SOURCES = ["person", "hangar", "agent", "unknown"] as const;
export type MessageSource = (typeof MESSAGE_SOURCES)[number];

function source(value: string | undefined): MessageSource {
  return value === "person" || value === "hangar" || value === "agent" ? value : "unknown";
}

const counts = () => ({ person: 0, hangar: 0, agent: 0, unknown: 0 });

export function messageSources(data: Pick<Summary, "by_dims" | "trend">) {
  const period = counts();
  let total = 0, legacy = 0;
  for (const row of data.by_dims) {
    if (row.event !== "message_sent") continue;
    const sender = row.dims?.sent_by;
    period[source(sender)] += row.count;
    if (sender === undefined) legacy += row.count;
    total += row.count;
  }
  const byDay = new Map<string, Record<MessageSource, number>>();
  for (const row of data.trend) {
    if (row.event !== "message_sent") continue;
    const day = byDay.get(row.day) ?? counts();
    day[source(row.dims?.sent_by)] += row.count;
    byDay.set(row.day, day);
  }
  const items = total ? MESSAGE_SOURCES.map(key => ({ key, count: period[key], share: period[key] / total })) : [];
  return { total, legacy, items, byDay };
}
