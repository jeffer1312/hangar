import { animate, useReducedMotion } from "motion/react";
import { Component, Fragment, createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AlertCircle, Check, CircleCheck, Info as InfoIcon, RotateCw, TriangleAlert, X, type LucideIcon } from "lucide-react";
import { Popover } from "radix-ui";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import { fmt, pct0 } from "@/lib/format";
import { section, sectionText } from "@/lib/sections";

// Busca: cada seção e cada cartão que casam pelo título mostram tudo o que têm dentro.
const QueryContext = createContext("");
// Muda a cada leitura dos dados: o bloco que quebrou tenta de novo com os dados novos.
const VersionContext = createContext(0);
export const DataVersion = VersionContext.Provider;
export const useQ = () => useContext(QueryContext);
export const QueryScope = QueryContext.Provider;
// Há busca, mesmo na seção que casou pelo nome e por isso mostra tudo: os blocos dela também contam como achado.
const SearchingContext = createContext(false);
export const matches = (q: string, text: string) => !q || text.toLowerCase().includes(q);

// A explicação fica a um toque, para o dado aparecer primeiro.
export function Info({ about, children }: { about: string; children: ReactNode }) {
  return (
    <Popover.Root>
      <Popover.Trigger aria-label={"O que é: " + about} className="relative -my-0.5 inline-grid size-5 shrink-0 place-items-center rounded-full align-middle text-faint transition-colors after:absolute after:-inset-2.5 hover:text-foreground data-[state=open]:text-foreground">
        <InfoIcon className="size-3.5" strokeWidth={1.75} />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content align="start" sideOffset={6} collisionPadding={16}
          className="z-50 max-w-[300px] rounded-lg border border-border-strong bg-popover px-3 py-2.5 text-[14px] leading-normal text-popover-foreground text-pretty data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=open]:duration-150">{children}</Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

export type Mood = "ok" | "warn" | "bad";
const MOOD: Record<Mood, [LucideIcon, string, string]> = { ok: [Check, "Tudo certo", "bg-ok/15 text-ok"], warn: [TriangleAlert, "Dá para melhorar", "bg-warn/15 text-warn"], bad: [X, "Precisa de atenção", "bg-destructive/15 text-destructive"] };

// O título é a pergunta da página e `lead`, a resposta; `mood` diz se ela é boa ou ruim. Sem resposta, entra a explicação.
export function Section({ id, lead, mood, aside, children }: { id: string; lead?: ReactNode; mood?: Mood; aside?: ReactNode; children: ReactNode }) {
  const s = section(id);
  const [Face, said, tint] = MOOD[mood ?? "ok"];
  const q = useQ();
  return (
    <SearchingContext.Provider value={!!q}><QueryScope value={matches(q, sectionText(s)) ? "" : q}>
      <section id={"s-" + id} data-section={id} aria-labelledby={"h-" + id} className="scroll-mt-20 space-y-4" style={{ "--hue": s.hue } as React.CSSProperties}>
        <header className="flex items-start gap-3.5 pt-1 pb-1">
          {mood ? <span role="img" aria-label={said} className={cn("mt-0.5 grid size-10 shrink-0 place-items-center rounded-full", tint)}><Face className="size-5" strokeWidth={2.25} /></span> : null}
          <div className="min-w-0 flex-1">
            <h2 id={"h-" + id} className="text-[23px] font-semibold leading-tight tracking-[-0.02em] text-balance">{s.ask}{" "}{lead ? <Info about={s.name}>{s.explain}</Info> : null}</h2>
            <p className={cn("mt-1.5 max-w-[68ch] text-[16px] leading-relaxed text-muted-foreground text-pretty [&_b]:font-medium [&_b]:text-foreground")}>{lead ?? s.explain}</p>
          </div>
          {aside}
        </header>
        <Guard version={useContext(VersionContext)}>{children}</Guard>
      </section>
    </QueryScope></SearchingContext.Provider>
  );
}

type BlockProps<T> = {
  title: string; explain?: ReactNode; action?: ReactNode; className?: string; id?: string; flush?: boolean;
  items?: T[]; text?: (item: T) => string; children: ReactNode | ((shown: T[]) => ReactNode);
};
export function Block<T>({ title, explain, action, className, id, flush, items, text, children }: BlockProps<T>) {
  const outer = useQ(), searching = useContext(SearchingContext);
  const q = matches(outer, title) ? "" : outer;
  const shown = items && text && q ? items.filter(i => matches(q, text(i))) : items ?? [];
  if (q && (!items || !shown.length)) return null;
  return (
    <QueryScope value={q}>
      <div id={id} data-block data-hits={searching ? Math.max(1, q ? shown.length : 1) : undefined}
        className={cn("flex min-w-0 flex-col gap-3 rounded-xl border bg-card", flush ? "gap-0 overflow-hidden" : "p-4 sm:p-5", className)}>
        <div className={cn("flex items-start gap-3", flush && "px-4 pt-4 pb-3 sm:px-5 sm:pt-5")}>
          <div className="min-w-0 flex-1">
            <h3 className="flex items-center gap-1.5 text-[15px] font-medium leading-snug">{title}{explain ? <Info about={title}>{explain}</Info> : null}</h3>
          </div>
          {action}
        </div>
        {typeof children === "function" ? children(shown) : children}
      </div>
    </QueryScope>
  );
}

export function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="space-y-3 has-[[data-group-body]:empty]:hidden">
      <h3 className="pt-2 text-[13px] font-medium uppercase tracking-[0.06em] text-faint">{title}</h3>
      <div data-group-body className="grid gap-4 md:grid-cols-2 xl:grid-cols-3 empty:hidden">{children}</div>
    </div>
  );
}

// Página longa em partes: mostra uma por vez; buscando, mostra todas.
export function Parts({ label, items }: { label: string; items: { id: string; name: string; count?: number; bad?: boolean; node: ReactNode }[] }) {
  const [pick, setPick] = useState(items[0]?.id);
  const searching = useContext(SearchingContext);
  if (searching || items.length < 2) return <>{items.map(i => <Fragment key={i.id}>{i.node}</Fragment>)}</>;
  const chosen = items.find(i => i.id === pick) ?? items[0];
  return (
    <div className="space-y-4">
      <div className="-mx-4 overflow-x-auto overscroll-x-contain px-4 [scrollbar-width:none] sm:mx-0 sm:px-0">
        <ToggleGroup type="single" variant="outline" size="sm" value={chosen.id} onValueChange={v => v && setPick(v)} aria-label={label}>
          {items.map(i => (
            <ToggleGroupItem key={i.id} value={i.id} className="h-10 gap-1.5 px-3 text-[14px] sm:h-8">
              {i.name}{i.count != null ? <span className={cn("text-[12.5px] tabular", i.bad ? "text-destructive" : "text-faint")}>{fmt.format(i.count)}</span> : null}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
      {chosen.node}
    </div>
  );
}

// Número que rola do valor anterior até o novo; na releitura ao vivo, o que mudou ganha um realce breve.
const intFormat = (v: number) => fmt.format(Math.round(v));
export function Num({ value, format = intFormat, className }: { value: number; format?: (v: number) => string; className?: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const last = useRef<number | null>(null);
  // O formato vem novo a cada render do pai; só o valor reinicia a animação.
  const formatRef = useRef(format);
  formatRef.current = format;
  const reduce = useReducedMotion();
  useLayoutEffect(() => {
    const node = ref.current!;
    const from = last.current;
    last.current = value;
    const show = (v: number) => { node.textContent = formatRef.current(v); };
    if (from === null || from === value || reduce) { show(value); return; }
    node.classList.remove("flash"); void node.offsetWidth; node.classList.add("flash");
    const controls = animate(from, value, { duration: 0.7, ease: [0.23, 1, 0.32, 1], onUpdate: show });
    return () => { controls.stop(); show(value); };
  }, [value, reduce]);
  return <span ref={ref} className={cn("tabular", className)}>{format(value)}</span>;
}

export interface BarItem { key: string; label: ReactNode; value: number; machines?: number; icon?: ReactNode; note?: ReactNode; color?: string; bad?: number }

// Lista de barras: rótulo e número numa linha, a barra fina embaixo; `bad` pinta de vermelho a parte que falhou.
export function BarList({ items, total, unit = ["vez", "vezes"], color = "var(--hue)", limit }: {
  items: BarItem[]; total?: number; unit?: [string, string]; color?: string; limit?: number;
}) {
  const [all, setAll] = useState(false);
  const q = useQ();
  const shown = !limit || all || q ? items : items.slice(0, limit);
  const max = Math.max(1, ...items.map(i => i.value));
  return (
    <div className="space-y-2">
      <ul className="space-y-3">
        {shown.map((it, i) => (
          <li key={it.key} className="text-[14px]">
            <div className="flex items-baseline gap-3">
              {it.icon ? <span className="shrink-0 self-center text-muted-foreground">{it.icon}</span> : null}
              <span className="min-w-0 flex-1 break-words">{it.label}</span>
              {it.note ? <span className={cn("shrink-0 text-[13px] tabular", it.bad && it.bad / it.value < 0.05 ? "text-muted-foreground" : "text-destructive")}>{it.note}</span> : null}
              <span className="shrink-0 font-medium"><Num value={it.value} /><span className="sr-only"> {unit[it.value === 1 ? 0 : 1]}</span></span>
              {it.machines != null ? <span className="w-[86px] shrink-0 whitespace-nowrap text-right text-[13px] text-muted-foreground tabular">{it.machines} {it.machines === 1 ? "máquina" : "máquinas"}</span> : null}
              {total ? <span className="w-9 shrink-0 text-right text-[13px] text-muted-foreground tabular">{pct0.format(it.value / total)}</span> : null}
            </div>
            <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-muted" aria-hidden="true">
              <div className="grow-x flex h-full gap-0.5 overflow-hidden rounded-full" style={{ width: Math.max(1.5, (it.value / max) * 100) + "%", "--i": Math.min(i, 12) } as React.CSSProperties}>
                <i className="h-full flex-1" style={{ background: it.color ?? color }} />
                {it.bad ? <i className="h-full min-w-[3px] bg-destructive" style={{ width: (it.bad / it.value) * 100 + "%" }} /> : null}
              </div>
            </div>
          </li>
        ))}
      </ul>
      {limit && items.length > limit && !q ? (
        <Button variant="ghost" size="sm" className="h-9 text-muted-foreground" onClick={() => setAll(a => !a)} aria-expanded={all}>
          {all ? "Mostrar só " + limit : "Mostrar todas as " + fmt.format(items.length)}
        </Button>
      ) : null}
    </div>
  );
}

export function Empty({ children, icon: Icon = CircleCheck, tone = "muted" }: { children: ReactNode; icon?: LucideIcon; tone?: "muted" | "ok" }) {
  return (
    <div className="flex items-center gap-3 rounded-lg border border-dashed px-4 py-5 text-[14px] text-muted-foreground">
      <Icon className={cn("size-[18px] shrink-0", tone === "ok" ? "text-ok" : "text-faint")} strokeWidth={1.75} />
      <span className="text-pretty">{children}</span>
    </div>
  );
}

export function ErrorBox({ message, detail, onRetry }: { message: string; detail?: string; onRetry?: () => void }) {
  return (
    <div role="alert" className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/30 bg-destructive/10 px-4 py-3 text-[14px]">
      <AlertCircle className="size-[18px] shrink-0 text-destructive" strokeWidth={1.75} />
      <span className="min-w-0 flex-1">{message}{detail ? <span className="block text-[13px] text-muted-foreground">{detail}</span> : null}</span>
      {onRetry ? <Button variant="outline" className="h-10 sm:h-8" onClick={onRetry}><RotateCw />Tentar de novo</Button> : null}
    </div>
  );
}

export function BlockSkeleton({ rows = 4, chart = false }: { rows?: number; chart?: boolean }) {
  return (
    <div aria-hidden="true" className="flex flex-col gap-3 rounded-xl border bg-card p-5">
      <Skeleton className="h-4 w-40" />
      <Skeleton className="h-3 w-64 max-w-full" />
      {chart ? <Skeleton className="h-44 w-full" /> : Array.from({ length: rows }, (_, i) => <Skeleton key={i} className="h-8" style={{ width: 100 - i * 12 + "%" }} />)}
    </div>
  );
}

export const Mono = ({ children, className }: { children: ReactNode; className?: string }) => (
  <code className={cn("font-mono text-[13.5px] [overflow-wrap:anywhere]", className)}>{children}</code>
);

// Um dado em formato inesperado derruba só o bloco, com a causa na tela; o resto do painel segue.
export class Guard extends Component<{ children: ReactNode; whole?: boolean; version?: number }, { error: Error | null }> {
  state: { error: Error | null } = { error: null };
  static getDerivedStateFromError(error: Error) { return { error }; }
  componentDidUpdate(prev: { version?: number }) {
    if (this.state.error && prev.version !== this.props.version) this.setState({ error: null });
  }
  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    // Arquivo do app que sumiu (versão nova publicada com a página aberta): recarregar traz a versão atual.
    const stale = /dynamically imported module|Importing a module script failed|Failed to fetch/i.test(error.message);
    const box = <ErrorBox message={stale ? "O painel foi atualizado no servidor." : "Este bloco não conseguiu desenhar os dados."}
      detail={stale ? "Recarregue para abrir a versão nova." : error.message} onRetry={() => (stale || this.props.whole ? location.reload() : this.setState({ error: null }))} />;
    return this.props.whole ? <div className="mx-auto max-w-lg p-6 pt-24">{box}</div> : box;
  }
}
