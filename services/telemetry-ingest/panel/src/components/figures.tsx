import type { ReactNode } from "react";
import { ArrowDownRight, ArrowUpRight } from "lucide-react";
import { Num } from "@/components/kit";
import { compact, pct0 } from "@/lib/format";
import { cn } from "@/lib/utils";

export interface Figure { label: string; value: number; note: ReactNode; href?: string; bad?: boolean; change?: number | null; upIsBad?: boolean; trend?: number[]; hue?: string }

// Minilinha sem eixo: só o formato do período, o gráfico com eixo fica na página do assunto.
function Trend({ xs, color }: { xs: number[]; color: string }) {
  const max = Math.max(1, ...xs), at = (v: number, i: number) => ((i / (xs.length - 1)) * 100).toFixed(1) + " " + (29 - (v / max) * 26).toFixed(1);
  return (
    <svg viewBox="0 0 100 30" preserveAspectRatio="none" aria-hidden="true" className="mt-3 h-8 w-full">
      <path d={"M" + xs.map(at).join("L")} fill="none" stroke={color} strokeWidth="1.75" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

// Os números da página numa faixa só, divididos por linha, com a variação quando dá para comparar.
export function Figures({ items }: { items: Figure[] }) {
  return (
    <div className="grid grid-cols-2 gap-px overflow-hidden rounded-xl border bg-border xl:grid-cols-4">
      {items.map(f => {
        const Tag = f.href ? "a" : "div", up = (f.change ?? 0) > 0, Arrow = up ? ArrowUpRight : ArrowDownRight;
        return (
          <Tag key={f.label} href={f.href} className={cn("flex min-w-0 flex-col bg-card p-4 sm:p-5", f.href && "transition-colors hover:bg-[color-mix(in_srgb,var(--accent)_45%,var(--card))]")}>
            <span className="text-[14px] text-muted-foreground">{f.label}</span>
            <span className="mt-1 flex flex-wrap items-baseline gap-x-2.5">
              <Num value={f.value} format={v => compact.format(Math.round(v))} className={cn("text-[28px] font-semibold leading-tight tracking-[-0.025em]", f.bad && "text-destructive")} />
              {f.change && Math.abs(f.change) >= 0.005 ? <span className={cn("inline-flex items-center gap-0.5 text-[13.5px] font-medium tabular", f.upIsBad === undefined ? "text-muted-foreground" : up === f.upIsBad ? "text-destructive" : "text-ok")}>
                <Arrow className="size-3.5" strokeWidth={2} />{pct0.format(Math.abs(f.change))} {up ? "a mais" : "a menos"}</span> : null}
            </span>
            <span className="mt-0.5 text-[13.5px] text-muted-foreground text-pretty">{f.note}</span>
            {f.trend && f.trend.length > 1 ? <span className="mt-auto hidden sm:block"><Trend xs={f.trend} color={f.hue ?? "var(--hue)"} /></span> : null}
          </Tag>
        );
      })}
    </div>
  );
}
