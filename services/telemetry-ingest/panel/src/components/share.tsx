import { useState } from "react";
import { Block, Info, useQ } from "@/components/kit";
import { fmt, pct0 } from "@/lib/format";
import type { Bar, EventCard } from "@/lib/derive";
import { cn } from "@/lib/utils";

const LIMIT = 6;
// Um tom da cor da página por opção, do mais usado ao menos; a legenda ao lado traz o nome.
const STEPS = [100, 66, 44, 30, 21, 15];
const shade = (i: number, label: string) => (/falhou|queda/.test(label) ? "var(--destructive)" : "color-mix(in oklab, var(--hue) " + (STEPS[i] ?? 12) + "%, var(--muted))");

function Split({ bars, counted }: { bars: Bar[]; counted?: boolean }) {
  const q = useQ(), [all, setAll] = useState(false);
  const total = bars.reduce((n, b) => n + b.value, 0);
  const named = q || all ? bars : bars.slice(0, LIMIT);
  // Faixas ficam na ordem delas; o destaque vai para a mais comum.
  const byValue = [...bars].sort((a, b) => b.value - a.value), rank = (b: Bar) => byValue.indexOf(b);
  if (bars.length === 1) return <p className="text-[14px]"><b className="font-medium">{bars[0].label}</b> <span className="text-muted-foreground tabular">{counted ? fmt.format(total) : "100%"}</span></p>;
  return (
    <div className="min-w-0 space-y-2">
      <div className="grow-x flex h-3 gap-0.5 overflow-hidden rounded-full" aria-hidden="true">
        {bars.map(b => <i key={b.key} className="min-w-[3px]" style={{ flex: b.value, background: shade(rank(b), b.label) }} />)}
      </div>
      <ul className="flex flex-wrap gap-x-4 gap-y-1 text-[14px]">
        {named.map(b => (
          <li key={b.key} className={cn("inline-flex items-center gap-1.5", rank(b) > 0 && "text-muted-foreground")}>
            <i className="size-2 shrink-0 rounded-[2px]" style={{ background: shade(rank(b), b.label) }} aria-hidden="true" />
            <span className={cn(rank(b) === 0 && "font-medium")}>{b.label}</span><span className="tabular">{counted ? fmt.format(b.value) : pct0.format(b.value / total)}</span>
          </li>
        ))}
        {bars.length > named.length ? <li><button type="button" className="relative text-primary after:absolute after:-inset-2.5 hover:underline" onClick={() => setAll(true)}>mais {bars.length - named.length}</button></li> : null}
      </ul>
    </div>
  );
}

// Uma pergunta por linha: quantos escolheram cada opção, com as barras alinhadas para comparar.
// `counted`: a mesma máquina pode estar em mais de uma opção, então vale a contagem de cada uma, sem total nem porcentagem.
export function ShareTable({ title, explain, cards, unit, counted }: { title: string; explain?: string; cards: EventCard[]; unit: [string, string]; counted?: boolean }) {
  return (
    <Block title={title} explain={explain} flush items={cards} text={c => c.title + " " + c.bars.map(b => b.label + " " + (b.group ?? "")).join(" ")}>
      {shown => (
        <ul className="border-t">
          {shown.map(c => {
            const groups = [...new Set(c.bars.map(b => b.group))];
            const total = c.bars.reduce((n, b) => n + b.value, 0);
            return (
              <li key={c.event} className="grid gap-x-8 gap-y-2.5 border-b px-4 py-4 last:border-b-0 sm:px-5 md:grid-cols-[230px_minmax(0,1fr)]">
                <div>
                  <h4 className="flex items-center gap-1.5 text-[14.5px] font-medium">{c.title}<Info about={c.title}>{c.explain}</Info></h4>
                  {groups.length === 1 && !counted ? <p className="text-[13px] text-muted-foreground tabular">{fmt.format(total)} {(c.unit ?? unit)[total === 1 ? 0 : 1]}</p> : null}
                </div>
                <div className="min-w-0 space-y-3.5">
                  {groups.map(g => (
                    <div key={g ?? ""} className="space-y-1.5">
                      {g ? <p className="text-[13px] text-muted-foreground">{g}</p> : null}
                      <Split bars={c.bars.filter(b => b.group === g)} counted={counted} />
                    </div>
                  ))}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </Block>
  );
}
