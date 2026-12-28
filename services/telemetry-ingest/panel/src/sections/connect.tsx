import { ChevronDown, KeyRound, Mail, Smartphone } from "lucide-react";
import { AnimatePresence, MotionConfig, motion, useReducedMotion } from "motion/react";
import { useState, type ReactNode } from "react";
import { Block, BlockSkeleton, Empty, ErrorBox, Mono, Parts, Section, useQ } from "@/components/kit";
import { Figures } from "@/components/figures";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { HttpError, useConnect } from "@/lib/api";
import { accountGroup, action, connectView, eventAction, eventDay, eventMethod, joined, lastUse, METHOD, methods, nameLabel, outcome, runs, sortAccounts, stamp, type FailureGroup, type Method, type Sort } from "@/lib/connect";
import { ago, fmt, quantity } from "@/lib/format";
import { section } from "@/lib/sections";
import type { ConnectAccount, ConnectEvent } from "@/lib/types";
import { cn } from "@/lib/utils";

const since = (iso: string) => ago(iso.slice(0, 19).replace("T", " "));
const TONE = { ok: "bg-ok/15 text-ok", warn: "bg-warn/15 text-warn", bad: "bg-destructive/15 text-destructive" };
const LIMIT = 15;
const EASE = [0.23, 1, 0.32, 1] as const;
const METHODS: Method[] = ["google", "email", "password"];

const ERRORS: Record<string, string> = {
  connect_off: "O painel não tem o endereço e a chave do Connect (CONNECT_ADMIN_URL e CONNECT_ADMIN_KEY).",
  connect_key: "O Connect recusou a chave do painel ou está sem HC_ADMIN_KEY.",
  connect_unreachable: "O serviço do Connect não respondeu.",
};

function Outcome({ value, kind }: { value: string; kind: string }) {
  const [label, tone] = outcome(value, kind);
  return <span className={cn("inline-flex shrink-0 whitespace-nowrap rounded-full px-2.5 py-0.5 text-[13px] font-medium", TONE[tone])}>{label}</span>;
}

function Name({ value }: { value: string }) {
  return value.startsWith("<") ? <span className="italic text-muted-foreground">{nameLabel(value)}</span> : <Mono>{value}</Mono>;
}

function GoogleMark() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" className="size-3.5 shrink-0">
      <path fill="#4285F4" d="M23.5 12.3c0-.8-.1-1.6-.2-2.3H12v4.5h6.5a5.5 5.5 0 0 1-2.4 3.6v3H20c2.3-2.1 3.5-5.2 3.5-8.8z" />
      <path fill="#34A853" d="M12 24c3.2 0 6-1.1 8-2.9l-3.9-3c-1.1.7-2.5 1.2-4.1 1.2-3.1 0-5.8-2.1-6.7-5H1.3v3.1A12 12 0 0 0 12 24z" />
      <path fill="#FBBC05" d="M5.3 14.3a7.2 7.2 0 0 1 0-4.6V6.6h-4a12 12 0 0 0 0 10.8z" />
      <path fill="#EA4335" d="M12 4.8c1.8 0 3.3.6 4.6 1.8L20 3.2A12 12 0 0 0 1.3 6.6l4 3.1c.9-2.9 3.6-4.9 6.7-4.9z" />
    </svg>
  );
}

function MethodIcon({ of }: { of: Method | null }) {
  if (of === "google") return <GoogleMark />;
  const Icon = of === "email" ? Mail : of === "password" ? KeyRound : null;
  return Icon ? <Icon aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" strokeWidth={2} /> : <span className="w-3.5 shrink-0" />;
}

// `bare` deixa só o ícone à vista: no celular a segunda forma de entrar não cabe por extenso.
function MethodChip({ of, bare }: { of: Method; bare?: boolean }) {
  return (
    <span className={cn("inline-flex h-6 items-center gap-1.5 whitespace-nowrap rounded-full text-[12.5px]", bare ? "px-1.5" : "px-2.5", of === "google" ? "bg-[#eeeaec] font-medium text-[#1a171c]" : "bg-secondary")}>
      <MethodIcon of={of} /><span className={cn(bare && "sr-only")}>{METHOD[of]}</span>
    </span>
  );
}

function Failures({ groups, cut }: { groups: FailureGroup[]; cut: boolean }) {
  const explain = "Últimos 7 dias, juntas por nome e motivo. Senha errada repetida ou bloqueio por excesso de um nome só pede atenção." +
    (cut ? " Contadas só nas tentativas mais recentes que o Connect mandou: o número real é maior." : "");
  if (!groups.length) return <Block title="Falhas de entrada" explain={explain}><Empty tone={cut ? "muted" : "ok"}>{cut ? "Nenhuma falha nas tentativas mais recentes; as anteriores não vieram." : "Nenhuma falha de entrada nos últimos 7 dias."}</Empty></Block>;
  return (
    <Block title="Falhas de entrada" explain={explain} items={groups} text={g => [action(g.kind, g.outcome), nameLabel(g.name), outcome(g.outcome, g.kind)[0]].join(" ")}
      className="border-destructive/30 bg-[color-mix(in_srgb,var(--destructive)_5%,var(--card))]">
      {shown => (
        <ul className="divide-y">
          {shown.map(g => (
            <li key={g.key} className="flex min-h-12 items-center gap-3 py-2.5 text-[14px]">
              <div className="min-w-0 flex-1 space-y-1 sm:flex sm:items-center sm:gap-3 sm:space-y-0">
                <Outcome value={g.outcome} kind={g.kind} />
                <span className="block min-w-0 sm:flex-1"><span className="text-muted-foreground">{action(g.kind, g.outcome)} · </span><Name value={g.name} /></span>
                <span className="block text-[13px] text-muted-foreground tabular">{g.ips} IP{g.ips === 1 ? "" : "s"} · última {since(g.last)}</span>
              </div>
              <b className="w-10 shrink-0 text-right font-semibold tabular">{fmt.format(g.count)}×</b>
            </li>
          ))}
        </ul>
      )}
    </Block>
  );
}

function Chips<T extends string>({ label, value, onChange, items }: { label: string; value: T; onChange: (v: T) => void; items: { id: T; name: string; count: number }[] }) {
  return (
    <div className="min-w-0 overflow-x-auto overscroll-x-contain [scrollbar-width:none]">
      <ToggleGroup type="single" variant="outline" size="sm" value={value} onValueChange={v => v && onChange(v as T)} aria-label={label}>
        {items.map(i => (
          <ToggleGroupItem key={i.id} value={i.id} className="h-10 gap-1.5 rounded-full px-3 text-[13px] sm:h-8">
            {i.name}<span className="text-[12.5px] text-faint tabular">{fmt.format(i.count)}</span>
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </div>
  );
}

function Dot({ on }: { on: boolean }) {
  return <span role="img" aria-label={on ? "online" : "desligada"} className={cn("inline-block size-2 shrink-0 rounded-full", on ? "bg-ok" : "bg-faint")} />;
}

const PIECE = "md:grid md:grid-cols-[1.4fr_1fr_1fr_1fr] md:items-center md:gap-3";

function PieceList({ title, empty, items }: { title: string; empty: string; items: { key: string; name: ReactNode; linked: string; seen: string; city: string | null | undefined }[] }) {
  return (
    <div>
      <div className={cn("border-b pt-2 pb-1.5 text-[12.5px] font-medium text-faint", PIECE)}>
        <h4>{title} · {items.length}</h4>
        <span className="hidden md:block">Ligou em</span><span className="hidden md:block">Visto</span><span className="hidden md:block">Cidade</span>
      </div>
      {items.length ? (
        <ul className="divide-y">
          {items.map(i => (
            <li key={i.key} className={cn("py-1.5 text-[13px] text-muted-foreground tabular", PIECE)}>
              <span className="flex min-w-0 items-center gap-2 text-[14px] text-foreground">{i.name}</span>
              <span className="md:hidden">{[i.linked, i.seen, i.city].filter(Boolean).join(" · ")}</span>
              <span className="hidden md:block">{i.linked}</span><span className="hidden md:block">{i.seen}</span><span className="hidden md:block">{i.city ?? "—"}</span>
            </li>
          ))}
        </ul>
      ) : <p className="py-2 text-[13.5px] text-faint">{empty}</p>}
    </div>
  );
}

const Waiting = () => <span className="shrink-0 rounded-full bg-warn/15 px-2 py-0.5 text-[12.5px] text-warn">esperando liberação</span>;

function Pieces({ a, now }: { a: ConnectAccount; now: number }) {
  return (
    <div className="space-y-2 pb-4 pl-[42px] md:pl-[42px]">
      <PieceList title="Máquinas" empty="Nenhuma máquina ligada." items={a.machines.map(m => ({
        key: m.name, linked: stamp(m.created_at, now), seen: m.online ? "agora" : m.last_seen ? since(m.last_seen) : "nunca conectou", city: m.city,
        name: <><Dot on={m.online} /><Mono>{m.name}</Mono>{m.status === "pending" ? <Waiting /> : null}</>,
      }))} />
      <PieceList title="Aparelhos" empty="Nenhum aparelho registrado." items={a.devices.map((d, i) => ({
        key: String(i), linked: stamp(d.approved_at ?? d.created_at, now), seen: d.last_used ? since(d.last_used) : "—", city: d.city,
        name: <><Smartphone aria-hidden="true" className="size-3.5 shrink-0 text-faint" strokeWidth={1.75} /><span className="min-w-0 truncate">{d.name}</span>
          {d.test ? <span className="shrink-0 rounded-full bg-warn/15 px-2 py-0.5 text-[12.5px] text-warn">teste</span> : null}{d.status === "pending" ? <Waiting /> : null}</>,
      }))} />
    </div>
  );
}

const ROW = "md:grid md:grid-cols-[minmax(0,1.5fr)_minmax(0,1.15fr)_minmax(0,1.4fr)_minmax(0,.85fr)_minmax(0,.95fr)_minmax(0,.6fr)] md:gap-3";

function Account({ a, now, open, onToggle }: { a: ConnectAccount; now: number; open: boolean; onToggle: () => void }) {
  const reduce = useReducedMotion();
  const [date, elapsed] = joined(a.created_at, now), use = lastUse(a), used = use ? since(use) : null, ways = methods(a);
  const online = a.machines.filter(m => m.online).length, id = "conta-" + a.name;
  return (
    <div className={cn("transition-colors", open && "bg-primary/[0.07]")}>
      <button type="button" aria-expanded={open} aria-controls={open ? id : undefined} onClick={onToggle}
        className={cn("flex min-h-[62px] w-full items-center gap-3 px-4 py-2 text-left transition-colors hover:bg-accent/40 sm:px-5 md:min-h-[52px]", ROW)}>
        <span className="flex min-w-0 flex-1 items-center gap-3">
          <span aria-hidden="true" className="grid size-[30px] shrink-0 place-items-center rounded-full bg-secondary text-[13px] font-semibold uppercase ring-1 ring-border-strong">{a.name[0]}</span>
          <span className="min-w-0">
            <span className="flex min-w-0 items-center gap-2"><Mono className={cn("min-w-0", !a.active && "text-muted-foreground")}>{a.name}</Mono>
              {a.active ? null : <span className="shrink-0 rounded-full bg-secondary px-2 py-0.5 text-[12.5px] text-muted-foreground">Desativada</span>}</span>
            <span className="block text-[12.5px] text-muted-foreground md:hidden">entrou <b className="font-medium text-foreground">{date}</b></span>
          </span>
        </span>
        <span className="hidden tabular md:block"><b className="block font-medium leading-tight">{date}</b><span className="text-[12.5px] text-muted-foreground">{elapsed}</span></span>
        <span className="hidden flex-wrap gap-1.5 md:flex">{ways.length ? ways.map(w => <MethodChip key={w} of={w} />) : <span className="text-faint">—</span>}</span>
        <span className={cn("hidden text-[13.5px] md:block", !used && "text-faint")}>{used ?? "nunca usou"}</span>
        <span className="hidden items-center gap-2 text-[13.5px] text-muted-foreground tabular md:flex">{a.machines.length ? <><Dot on={online > 0} />{online} de {a.machines.length}</> : "nenhuma"}</span>
        <span className="hidden text-[13.5px] text-muted-foreground tabular md:block">{a.devices.length}</span>
        <span className="shrink-0 text-right md:hidden">
          <span className="flex justify-end gap-1">{ways.map((w, i) => <MethodChip key={w} of={w} bare={i > 0} />)}</span>
          <span className="mt-1 block text-[12px] text-muted-foreground">{used ? "usou " + used : "nunca usou"}</span>
        </span>
      </button>
      <AnimatePresence initial={false}>
        {open ? (
          <motion.div id={id} key="pieces" className="overflow-hidden px-4 sm:px-5" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }}
            transition={{ duration: reduce ? 0 : 0.28, ease: EASE }}>
            <Pieces a={a} now={now} />
          </motion.div>
        ) : null}
      </AnimatePresence>
    </div>
  );
}

const SORT: Record<Sort, string> = { joined: "Mais novas primeiro", used: "Uso mais recente", name: "Nome" };

function SortMenu({ value, onChange }: { value: Sort; onChange: (v: Sort) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" className="h-10 text-muted-foreground sm:ml-auto sm:h-8" aria-label={"Ordem: " + SORT[value]}>{SORT[value]}<ChevronDown /></Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {(Object.keys(SORT) as Sort[]).map(s => <DropdownMenuItem key={s} onSelect={() => onChange(s)}>{SORT[s]}</DropdownMenuItem>)}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

const inside = (a: ConnectAccount) => [...a.machines.map(m => m.name), ...a.devices.map(d => d.name)].join(" ");

function Accounts({ accounts }: { accounts: ConnectAccount[] }) {
  const [only, setOnly] = useState<"all" | Method>("all");
  const [sort, setSort] = useState<Sort>("joined");
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const now = Date.now();
  const toggle = (name: string) => setOpen(old => { const next = new Set(old); if (!next.delete(name)) next.add(name); return next; });
  return (
    <Block flush title="Contas" explain="Quando a conta foi criada, como a pessoa entra e a última vez que ela entrou ou abriu o app. E-mail aparece quando ela já entrou com o código nos últimos 30 dias ou quando é a única forma de entrar. Máquina online é a que falou com o Connect no último minuto e meio. Aparelho revogado não aparece. Cidade aproximada pelo endereço de rede, com dados da DB-IP."
      items={accounts} text={a => [a.name, ...methods(a).map(m => METHOD[m]), inside(a)].join(" ")}>
      {found => <AccountList found={found} only={only} setOnly={setOnly} sort={sort} setSort={setSort} open={open} toggle={toggle} now={now} />}
    </Block>
  );
}

function AccountList({ found, only, setOnly, sort, setSort, open, toggle, now }: {
  found: ConnectAccount[]; only: "all" | Method; setOnly: (v: "all" | Method) => void; sort: Sort; setSort: (v: Sort) => void;
  open: ReadonlySet<string>; toggle: (name: string) => void; now: number;
}) {
  const q = useQ();
  if (!found.length) return <div className="px-4 pb-4 sm:px-5"><Empty>Nenhuma conta criada ainda.</Empty></div>;
  const rows = sortAccounts(only === "all" ? found : found.filter(a => methods(a).includes(only)), sort);
  const groups = sort === "joined" ? runs(rows, a => accountGroup(a.created_at, now)) : [{ label: "", items: rows }];
  // A busca casou por uma máquina ou aparelho: a conta abre para mostrar qual.
  const shown = (a: ConnectAccount) => open.has(a.name) || (!!q && inside(a).toLowerCase().includes(q));
  const slide = { layout: "position" as const, initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 }, transition: { duration: 0.3, ease: EASE } };
  return (
    <>
      <div className="flex flex-col gap-1 px-4 pb-3 sm:flex-row sm:items-center sm:px-5">
        <Chips label="Filtrar pela forma de entrar" value={only} onChange={setOnly}
          items={[{ id: "all" as const, name: "Todas", count: found.length }, ...METHODS.map(m => ({ id: m, name: METHOD[m], count: found.filter(a => methods(a).includes(m)).length }))]} />
        <SortMenu value={sort} onChange={setSort} />
      </div>
      <div className={cn("hidden border-y bg-deep/40 px-5 py-2 text-[12.5px] text-faint", ROW)}>
        <span className={cn(sort === "name" && "font-medium text-foreground")}>Conta</span><span className={cn(sort === "joined" && "font-medium text-foreground")}>Entrou em</span><span>Como entra</span>
        <span className={cn(sort === "used" && "font-medium text-foreground")}>Último uso</span><span>Máquinas online</span><span>Aparelhos</span>
      </div>
      {rows.length ? (
        <MotionConfig reducedMotion="user">
          <ul className="relative">
            <AnimatePresence initial={false} mode="popLayout">
              {groups.flatMap(g => [
                g.label ? <motion.li key={"g|" + g.label} {...slide} className="w-full px-4 pt-3 pb-1.5 text-[12.5px] font-medium sm:px-5" style={{ color: "var(--hue)" }}>{g.label}<span className="ml-2 font-normal text-faint tabular">{g.items.length}</span></motion.li> : null,
                ...g.items.map(a => <motion.li key={"a|" + a.name} {...slide} className="w-full border-t"><Account a={a} now={now} open={shown(a)} onToggle={() => toggle(a.name)} /></motion.li>),
              ])}
            </AnimatePresence>
          </ul>
        </MotionConfig>
      ) : <div className="px-4 pb-4 sm:px-5 md:pt-4"><Empty>{only === "all" ? "Nenhuma conta." : "Nenhuma conta com " + METHOD[only] + "."}</Empty></div>}
    </>
  );
}

type EntryFilter = "all" | Method | "lookup";
const isLookup = (e: ConnectEvent) => e.kind === "lookup";

function Entries({ events, total, born }: { events: ConnectEvent[]; total: number; born: Map<string, string> }) {
  const [only, setOnly] = useState<EntryFilter>("all");
  const [all, setAll] = useState(false);
  const q = useQ();
  const now = Date.now();
  const text = (e: ConnectEvent) => [eventAction(e, born.get(e.name)), nameLabel(e.name), e.city ?? "", e.ip, outcome(e.outcome, e.kind)[0]].join(" ");
  const cut = total > events.length ? " Mostra as " + fmt.format(events.length) + " mais recentes de " + fmt.format(total) + "." : "";
  const fits = (e: ConnectEvent, f: EntryFilter) => (f === "lookup" ? isLookup(e) : !isLookup(e) && (f === "all" || eventMethod(e.kind) === f));
  return (
    <Block flush title="Entradas" explain={"Quem entrou, criou conta ou mexeu no acesso nos últimos 30 dias. A busca de um nome antes de entrar fica no filtro próprio. “Não identificado” é quem só digitou um e-mail: o Connect não guarda o endereço." + cut} items={events} text={text}>
      {found => {
        const rows = found.filter(e => fits(e, only)), shown = all || q ? rows : rows.slice(0, LIMIT);
        const filters: { id: EntryFilter; name: string }[] = [{ id: "all", name: "Tudo" }, ...METHODS.map(m => ({ id: m, name: METHOD[m] })), { id: "lookup", name: "Buscas de nome" }];
        return (
          <>
            <div className="px-4 pb-3 sm:px-5"><Chips label="Filtrar entradas" value={only} onChange={setOnly} items={filters.map(f => ({ ...f, count: found.filter(e => fits(e, f.id)).length }))} /></div>
            {shown.length ? runs(shown, e => eventDay(e.at, now)).map(day => (
              <div key={day.label}>
                <h4 className="border-t px-4 pt-3 pb-1.5 text-[12.5px] font-medium sm:px-5" style={{ color: "var(--hue)" }}>{day.label}</h4>
                <ul>
                  {day.items.map((e, i) => (
                    <li key={i} className="flex min-h-[58px] items-center gap-3 border-t px-4 py-2 text-[14px] sm:px-5 md:grid md:min-h-[46px] md:grid-cols-[52px_minmax(0,1.5fr)_minmax(0,1.1fr)_minmax(0,1.4fr)_auto]">
                      <span className="w-[42px] shrink-0 text-[13px] text-muted-foreground tabular">{new Date(e.at).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" })}</span>
                      <span className="min-w-0 flex-1 md:contents">
                        <span className="flex min-w-0 items-center gap-2"><MethodIcon of={eventMethod(e.kind)} />{eventAction(e, born.get(e.name))}</span>
                        <span className="block min-w-0 text-[13px] text-muted-foreground md:text-[14px] md:text-foreground"><Name value={e.name} /></span>
                        <span className="block min-w-0 text-[13px] text-muted-foreground">{e.city ? e.city + " · " : ""}<Mono className="text-[12.5px] text-faint">{e.ip}</Mono></span>
                      </span>
                      <span className="justify-self-end"><Outcome value={e.outcome} kind={e.kind} /></span>
                    </li>
                  ))}
                </ul>
              </div>
            )) : <div className="px-4 pb-4 sm:px-5"><Empty>Nenhum registro no período.</Empty></div>}
            {rows.length > LIMIT && !q ? (
              <div className="border-t px-2 py-1.5 sm:px-3">
                <Button variant="ghost" size="sm" className="h-9 text-muted-foreground" onClick={() => setAll(a => !a)} aria-expanded={all}>
                  {all ? "Mostrar só " + LIMIT : "Mostrar todas as " + fmt.format(rows.length)}
                </Button>
              </div>
            ) : null}
          </>
        );
      }}
    </Block>
  );
}

export function Connect() {
  const s = section("connect");
  const query = useConnect();
  const q = useQ();
  const o = query.data;
  const v = o ? connectView(o, Date.now()) : null;
  const code = query.off ?? (query.error instanceof HttpError ? query.error.code ?? "" : "");
  return (
    <Section id={s.id}
      lead={v ? <><b>{v.new7d ? quantity(v.new7d, "conta nova", "contas novas") : "Nenhuma conta nova"} em 7 dias.</b> {v.google ? quantity(v.google, "conta já entra", "contas já entram") : "Nenhuma conta entra"} pelo Google.</> : undefined}>
      {!o || !v ? (
        query.off || query.lost ? <ErrorBox message={ERRORS[code] ?? "Não foi possível ler o Connect."} detail={query.error?.message} onRetry={() => query.refetch()} /> : (
          <div className="space-y-4" aria-label="Carregando o Connect">
            <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">{Array.from({ length: 4 }, (_, i) => <div key={i} className="h-[112px] animate-pulse rounded-xl border bg-card" />)}</div>
            <BlockSkeleton rows={5} />
          </div>
        )
      ) : (
        <>
          {query.isError ? <ErrorBox message={(ERRORS[code] ?? "Não foi possível reler o Connect.") + " Mostrando a última leitura."} onRetry={() => query.refetch()} /> : null}
          {!q ? (
            <Figures items={[
              { label: "Contas", value: v.accounts, note: (v.new30d ? quantity(v.new30d, "nova", "novas") : "nenhuma nova") + " em 30 dias" + (v.inactive ? ", " + quantity(v.inactive, "desativada", "desativadas") : "") },
              { label: "Entram pelo Google", value: v.google, note: "de " + quantity(v.accounts, "conta", "contas") },
              { label: "Usaram em 7 dias", value: v.used7d, note: v.accounts > v.used7d ? quantity(v.accounts - v.used7d, "parada", "paradas") : "nenhuma parada" },
              { label: "Falhas de entrada", value: v.fails24h, note: v.cut24h ? "pelo menos, nas últimas 24 h" : "nas últimas 24 h", bad: v.fails24h > 0 },
            ]} />
          ) : null}
          <Parts label="Parte do Connect" items={[
            { id: "accounts", name: "Contas", count: o.accounts.length, node: <Accounts accounts={o.accounts} /> },
            { id: "entries", name: "Entradas", count: o.events.filter(e => !isLookup(e)).length, node: <Entries events={o.events} total={o.events_total} born={new Map(o.accounts.map(a => [a.name, a.created_at]))} /> },
            { id: "failures", name: "Falhas", count: v.groups.reduce((n, g) => n + g.count, 0), bad: v.groups.length > 0, node: <Failures groups={v.groups} cut={v.cut7d} /> },
          ]} />
        </>
      )}
    </Section>
  );
}
