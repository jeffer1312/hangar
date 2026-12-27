import { LogOut, Search, UserPlus, X, Copy, Check } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { BlockSkeleton, DataVersion, ErrorBox, QueryScope } from "@/components/kit";
import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { HttpError, api, isUnauthorized, useConnect, useLive, useSummary } from "@/lib/api";
import { connectView } from "@/lib/connect";
import { derive } from "@/lib/derive";
import { compact, fmt } from "@/lib/format";
import { SECTIONS, TABS, firstPage, pageOfHash, section, type TabId } from "@/lib/sections";
import { cn } from "@/lib/utils";
import { Overview } from "@/sections/overview";
import { Log, Problems } from "@/sections/problems";
import { Agents, Effort, Events, Places, Top } from "@/sections/usage";
import { Trail } from "@/sections/flow";
import { Speed } from "@/sections/speed";
import { Env, Health, Machines, Raw, Settings } from "@/sections/machines";
import { Connect } from "@/sections/connect";

const PERIODS = [7, 30, 90];
const initialDays = () => { const n = Number(new URLSearchParams(location.search).get("days")); return PERIODS.includes(n) ? n : 30; };
const initialPage = () => {
  const asked = TABS.find(t => t.id === new URLSearchParams(location.search).get("tab"));
  return pageOfHash(location.hash) ?? (asked ? firstPage(asked.id) : "overview");
};

function useNow(ms: number) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), ms); return () => clearInterval(t); }, [ms]);
  return now;
}

function Fresh({ live, updatedAt, failed, fetching, onRefresh, bare }: { bare?: boolean; live: boolean; updatedAt: number; failed: boolean; fetching: boolean; onRefresh: () => void }) {
  const now = useNow(5000);
  if (!updatedAt) return null;
  const s = Math.max(0, Math.round((now - updatedAt) / 1000));
  const age = s < 10 ? "agora" : s < 60 ? "há " + Math.floor(s / 10) * 10 + " s" : "há " + Math.floor(s / 60) + " min";
  const text = failed ? "Não atualizou · " + age : live ? "Ao vivo" : "Atualizado " + age;
  return (
    <button type="button" onClick={onRefresh} title={failed ? "A última releitura falhou. Toque para tentar de novo." : live ? "Atualiza quando chega pacote novo. Lido " + age + "." : "Relê a cada minuto. Toque para reler agora."}
      className={cn("inline-flex shrink-0 items-center text-muted-foreground transition-colors",
        bare ? "relative gap-1.5 text-[12px] after:absolute after:-inset-x-2 after:-inset-y-3" : "h-8 gap-2 rounded-full border px-3 text-[12.5px] hover:bg-accent/50",
        failed && "border-destructive/40 text-destructive")}>
      <span className="relative flex size-2">
        {live && !failed ? <span className="absolute inline-flex size-full animate-ping rounded-full bg-ok opacity-60 motion-reduce:hidden" /> : null}
        <span className={cn("relative inline-flex size-2 rounded-full", failed ? "bg-destructive" : live ? "bg-ok" : "bg-faint", fetching && "animate-pulse")} />
      </span>
      <span className="whitespace-nowrap">{text}</span>
    </button>
  );
}

function Invite({ open, onOpenChange }: { open: boolean; onOpenChange: (v: boolean) => void }) {
  const [state, setState] = useState<{ link?: string; days?: number; error?: string }>({});
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!open) return;
    let current = true;
    setState({}); setCopied(false);
    api<{ path: string; days: number }>("/panel/api/invites", { method: "POST" })
      .then(b => { if (current) setState({ link: location.origin + b.path, days: b.days }); })
      .catch(e => { if (isUnauthorized(e)) location.replace("/"); else if (current) setState({ error: (e as Error).message }); });
    return () => { current = false; };
  }, [open]);
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Convidar para o painel</DialogTitle>
          <DialogDescription>
            {state.error ? "Não deu para gerar o convite (" + state.error + ")." : state.link ? "Mande este link a quem você quer dar acesso. Vale " + state.days + " dias e cria uma conta só." : "Gerando o link…"}
          </DialogDescription>
        </DialogHeader>
        <div className="flex gap-2">
          <input readOnly value={state.link ?? ""} aria-label="Link do convite" onFocus={e => e.currentTarget.select()}
            className="h-11 min-w-0 flex-1 rounded-lg border bg-deep px-3 font-mono text-[12.5px] sm:h-9" />
          <Button className="h-11 sm:h-9" disabled={!state.link} onClick={async () => {
            try { await navigator.clipboard.writeText(state.link!); setCopied(true); setTimeout(() => setCopied(false), 2500); } catch { /* o campo fica selecionado para copiar à mão */ }
          }}>{copied ? <Check /> : <Copy />}{copied ? "Copiado" : "Copiar"}</Button>
        </div>
        <DialogFooter><Button variant="ghost" className="h-11 sm:h-9" onClick={() => onOpenChange(false)}>Fechar</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Account({ email }: { email: string }) {
  const [invite, setInvite] = useState(false);
  const [logoutError, setLogoutError] = useState("");
  return (
    <>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <button type="button" aria-label="Conta" className="grid size-10 shrink-0 place-items-center rounded-full bg-secondary text-[13px] font-semibold uppercase ring-1 ring-border-strong hover:bg-accent sm:size-8">
            {email[0] ?? "?"}
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-64">
          <DropdownMenuLabel className="truncate font-normal text-muted-foreground">{email}</DropdownMenuLabel>
          <DropdownMenuSeparator />
          <DropdownMenuItem className="min-h-11 sm:min-h-8" onSelect={() => setInvite(true)}><UserPlus />Convidar alguém</DropdownMenuItem>
          <DropdownMenuItem className="min-h-11 sm:min-h-8" onSelect={async e => {
            e.preventDefault();
            try {
              await api("/panel/api/logout", { method: "POST" });
              location.replace("/");
            } catch (err) {
              // 401: a sessão já tinha acabado, o que também é ter saído.
              if (isUnauthorized(err)) location.replace("/"); else setLogoutError((err as Error).message);
            }
          }}><LogOut />{logoutError ? "Não saiu (" + logoutError + "), tentar de novo" : "Sair"}</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <Invite open={invite} onOpenChange={setInvite} />
    </>
  );
}

function SearchBox({ value, onChange, className, autoFocus }: { value: string; onChange: (v: string) => void; className?: string; autoFocus?: boolean }) {
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const a = document.activeElement as HTMLElement | null;
      const typing = !!a && (/^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName) || a.isContentEditable);
      if (e.key !== "/" || e.ctrlKey || e.metaKey || e.altKey || typing || document.querySelector("[role=dialog]")) return;
      e.preventDefault();
      ref.current?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
  return (
    <label className={cn("relative flex h-11 min-w-0 items-center rounded-lg border bg-deep/60 transition-colors focus-within:border-ring sm:h-9", className)}>
      <Search className="ml-3 size-4 shrink-0 text-faint" />
      <input ref={ref} type="search" autoFocus={autoFocus} value={value} onChange={e => onChange(e.target.value)} autoComplete="off" aria-label="Buscar no painel"
        onKeyDown={e => { if (e.key === "Escape") { onChange(""); e.currentTarget.blur(); } }}
        placeholder="Buscar erro, passo, versão ou opção" className="h-full min-w-0 flex-1 bg-transparent px-2.5 text-[13.5px] outline-none placeholder:text-faint [&::-webkit-search-cancel-button]:hidden" />
      {value ? <button type="button" aria-label="Limpar busca" onClick={() => { onChange(""); ref.current?.focus(); }} className="mr-1 grid size-9 place-items-center rounded-md text-muted-foreground hover:bg-accent sm:size-7"><X className="size-4" /></button>
        : <kbd className="mr-2 hidden rounded border px-1.5 text-[11px] text-faint sm:block">/</kbd>}
    </label>
  );
}

function Period({ days, onChange }: { days: number; onChange: (d: number) => void }) {
  return (
    <ToggleGroup type="single" variant="outline" value={String(days)} onValueChange={v => v && onChange(Number(v))} aria-label="Período" className="shrink-0">
      {PERIODS.map(p => <ToggleGroupItem key={p} value={String(p)} className="h-11 px-3 text-[13px] sm:h-9">{p} dias</ToggleGroupItem>)}
    </ToggleGroup>
  );
}

function PeriodMenu({ days, onChange }: { days: number; onChange: (d: number) => void }) {
  return (
    <Select value={String(days)} onValueChange={v => onChange(Number(v))}>
      <SelectTrigger aria-label="Período" className="h-10! w-auto shrink-0 gap-1 px-3 text-[13px]"><SelectValue /></SelectTrigger>
      <SelectContent align="end">{PERIODS.map(p => <SelectItem key={p} value={String(p)} className="min-h-10">{p} dias</SelectItem>)}</SelectContent>
    </Select>
  );
}

type Badge = { n: number; hot?: boolean };
const BadgeCount = ({ b }: { b: Badge }) =>
  <span className={cn("rounded-md px-1.5 text-[11px] tabular", b.hot ? "bg-destructive/15 text-destructive" : "text-faint")}>{compact.format(b.n)}</span>;

export function Dashboard({ email }: { email: string }) {
  const [days, setDays] = useState(initialDays);
  const [q, setQ] = useState("");
  const live = useLive(true);
  const query = useSummary(days, live);
  const data = query.data;
  const d = useMemo(() => (data ? derive(data) : null), [data]);
  const connectQuery = useConnect();
  const connect = connectQuery.data;
  // A janela de 24 h anda a cada releitura, mesmo quando os dados vêm iguais.
  const connectFails = useMemo(() => (connect ? connectView(connect, Date.now()).fails24h : 0), [connect, connectQuery.dataUpdatedAt, connectQuery.errorUpdatedAt]);
  const needle = q.trim().toLowerCase();
  const [asked, setPage] = useState(initialPage);
  const [searching, setSearching] = useState(false);
  const [hits, setHits] = useState(0);
  const main = useRef<HTMLElement>(null);

  const tabs = TABS.filter(t => t.id !== "speed" || !d || d.speed.length > 0);
  // Só o dono do painel lê o Connect: para outra conta a página não existe.
  const noConnect = connectQuery.error instanceof HttpError && connectQuery.error.code === "connect_forbidden";
  const pages = (t: TabId) => SECTIONS.filter(s => s.tab === t && (s.id !== "connect" || !noConnect));
  // Velocidade sem medida no período sai do menu; quem estava nela cai no Início.
  const page = tabs.some(t => pages(t.id).some(s => s.id === asked)) ? asked : "overview";
  const tab = section(page).tab;
  // Fica no Início de vez: um pacote novo não pode levar a pessoa de volta sozinho.
  useEffect(() => { if (page !== asked) { setPage(page); history.replaceState(null, "", "?days=" + days + "#s-" + page); } }, [page, asked, days]);

  useEffect(() => { history.replaceState(null, "", "?days=" + days + (location.hash || "#s-" + page)); }, [days, page]);
  // O menu e os atalhos são links: o voltar do navegador anda entre as páginas.
  useEffect(() => {
    const go = () => { setQ(""); setSearching(false); setPage(pageOfHash(location.hash) ?? "overview"); };
    window.addEventListener("hashchange", go);
    return () => window.removeEventListener("hashchange", go);
  }, []);
  useLayoutEffect(() => {
    const inside = location.hash.startsWith("#s-") ? null : document.getElementById(location.hash.slice(1));
    if (inside) inside.scrollIntoView(); else window.scrollTo({ top: 0 });
    if (!matchMedia("(prefers-reduced-motion: reduce)").matches)
      main.current?.animate([{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], { duration: 220, easing: "cubic-bezier(0.23, 1, 0.32, 1)" });
  }, [page, !data]);

  // Depois de desenhar: quantos achados a busca deu.
  useLayoutEffect(() => {
    setHits([...(main.current?.querySelectorAll<HTMLElement>("[data-hits]") ?? [])].reduce((n, b) => n + Number(b.dataset.hits || 0), 0));
  });

  // Na faixa do celular, o item aceso nunca fica escondido de lado.
  useEffect(() => {
    const chip = document.querySelector<HTMLElement>('[data-chip="' + page + '"]');
    const strip = chip?.parentElement;
    if (!chip || !strip) return;
    strip.scrollTo({ left: chip.offsetLeft - (strip.clientWidth - chip.clientWidth) / 2, behavior: "smooth" });
  }, [page]);

  const logErrors = data?.logs.filter(l => l.level === "error").length ?? 0;
  const badges: Record<string, Badge | undefined> = {
    problems: d?.failCount ? { n: d.failCount, hot: true } : undefined,
    log: logErrors ? { n: logErrors, hot: true } : undefined,
    connect: connectFails ? { n: connectFails, hot: true } : undefined,
    machines: data ? { n: data.active.machines_30d } : undefined,
  };
  const hot = (t: TabId) => pages(t).some(s => badges[s.id]?.hot);
  // A busca percorre todas as páginas; fora dela, só a escolhida aparece.
  const on = (id: string) => !!needle || page === id;
  const leave = () => { setQ(""); setSearching(false); };
  const fresh = <Fresh live={live} updatedAt={query.dataUpdatedAt} failed={query.isError && !!data} fetching={query.isFetching} onRefresh={() => query.refetch()} />;
  const freshBare = <Fresh bare live={live} updatedAt={query.dataUpdatedAt} failed={query.isError && !!data} fetching={query.isFetching} onRefresh={() => query.refetch()} />;
  const sub = data ? fmt.format(data.active.machines_30d) + (data.active.machines_30d === 1 ? " máquina · " : " máquinas · ") + fmt.format(data.active.owners_30d)
    + (data.active.owners_30d === 1 ? " pessoa" : " pessoas") + " · dados anônimos" : "dados anônimos, envio a cada hora";

  return (
    <div className="lg:grid lg:grid-cols-[232px_minmax(0,1fr)]" style={{ paddingLeft: "var(--sl)", paddingRight: "var(--sr)" }}>
      <aside className="sticky top-0 hidden h-dvh flex-col border-r bg-[color-mix(in_srgb,var(--deep)_55%,var(--background))] lg:flex">
        <div className="flex items-center gap-2.5 px-4 pt-4 pb-3">
          <Logo size={30} />
          <div className="min-w-0"><div className="text-[14px] font-semibold leading-tight">Telemetria</div><div className="truncate text-[11.5px] text-muted-foreground">do Hangar</div></div>
          <div className="ml-auto"><Account email={email} /></div>
        </div>
        <nav aria-label="Páginas" className="flex-1 overflow-y-auto px-2 pb-4">
          {tabs.map(t => (
            <div key={t.id} className="mb-1.5">
              {t.id === "overview" ? null : (
                <p className="flex h-[26px] items-center gap-2 px-2.5 text-[12px] font-medium" style={{ color: t.hue }}><t.icon className="size-3.5" strokeWidth={1.9} />{t.name}</p>
              )}
              <ul className={cn(t.id !== "overview" && "ml-[16px] border-l pl-1.5")}>
                {pages(t.id).map(s => (
                  <li key={s.id}>
                    <a href={"#s-" + s.id} onClick={leave} aria-current={page === s.id && !needle ? "page" : undefined}
                      className={cn("flex h-[27px] items-center gap-2 rounded-md px-2.5 text-[13px] text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground",
                        page === s.id && !needle && "bg-accent font-medium text-foreground")}>
                      {t.id === "overview" ? <s.icon className="size-4" style={{ color: s.hue }} strokeWidth={1.75} /> : null}
                      <span className="flex-1 truncate">{s.menu ?? s.name}</span>
                      {badges[s.id] ? <BadgeCount b={badges[s.id]!} /> : null}
                    </a>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </nav>
      </aside>

      <div className="min-w-0">
        {/* Celular: o topo rola junto; a faixa de páginas fica presa em cima e as abas, embaixo. */}
        <header className="px-4 pt-[calc(var(--st)+10px)] pb-2.5 lg:hidden">
          <div className="flex items-center gap-2">
            <Logo size={30} />
            <div className="mr-auto min-w-0 pl-1"><h1 className="text-[15px] font-semibold leading-tight">Telemetria</h1>{freshBare}</div>
            <button type="button" aria-label="Buscar no painel" aria-expanded={searching || !!needle} onClick={() => { if (searching || needle) leave(); else setSearching(true); }}
              className="grid size-10 shrink-0 place-items-center rounded-lg border text-muted-foreground active:bg-accent">{searching || needle ? <X className="size-4" /> : <Search className="size-4" />}</button>
            <PeriodMenu days={days} onChange={setDays} />
            <Account email={email} />
          </div>
          {searching || needle ? <SearchBox value={q} onChange={setQ} autoFocus className="mt-2.5" /> : null}
        </header>
        {/* Faixa do entalhe: fixa e opaca, para nada passar por baixo do relógio do app instalado. */}
        <div aria-hidden="true" className="fixed inset-x-0 top-0 z-30 h-[var(--st)] bg-background lg:hidden" />
        {pages(tab).length > 1 && !needle ? (
          <nav aria-label={"Páginas de " + TABS.find(t => t.id === tab)!.name} className="sticky top-[var(--st)] z-20 flex gap-1 overflow-x-auto overscroll-x-contain border-b bg-background/92 px-3 backdrop-blur-md [scrollbar-width:none] lg:hidden">
            {pages(tab).map(s => (
              <a key={s.id} data-chip={s.id} href={"#s-" + s.id} aria-current={page === s.id ? "page" : undefined}
                className={cn("relative inline-flex h-11 shrink-0 items-center gap-1.5 px-2.5 text-[13.5px] text-muted-foreground",
                  page === s.id && "font-medium text-foreground after:absolute after:inset-x-2.5 after:bottom-0 after:h-0.5 after:rounded-full after:bg-(--tab)")} style={{ "--tab": s.hue } as React.CSSProperties}>
                {s.menu ?? s.name}{badges[s.id]?.hot ? <span className="text-[11px] text-destructive tabular">{compact.format(badges[s.id]!.n)}</span> : null}
              </a>
            ))}
          </nav>
        ) : null}
        <nav aria-label="Abas" className="fixed inset-x-0 bottom-0 z-30 grid auto-cols-fr grid-flow-col border-t bg-background/95 pb-[var(--sb)] backdrop-blur-md lg:hidden">
          {tabs.map(t => (
            <a key={t.id} href={"#s-" + firstPage(t.id)} onClick={leave} aria-current={tab === t.id && !needle ? "true" : undefined}
              className={cn("flex h-14 flex-col items-center justify-center gap-1 text-[11px] text-muted-foreground select-none", tab === t.id && !needle && "font-medium text-foreground")}>
              <span className="relative">
                <t.icon className="size-5" style={tab === t.id && !needle ? { color: t.hue } : undefined} strokeWidth={1.75} />
                {hot(t.id) ? <span role="img" aria-label="tem falha" className="absolute -top-0.5 -right-1 size-2 rounded-full bg-destructive ring-2 ring-background" /> : null}
              </span>
              {t.name}
            </a>
          ))}
        </nav>

        <div className="sticky top-0 z-20 hidden items-center gap-3 border-b bg-background/90 px-6 py-3 backdrop-blur-md lg:flex xl:px-8">
          <div className="mr-2 min-w-0"><h1 className="text-[15px] font-semibold leading-tight">Telemetria do Hangar</h1><p className="truncate text-[12px] text-muted-foreground">{sub}</p></div>
          <SearchBox value={q} onChange={setQ} className="ml-auto w-full max-w-sm" />
          <Period days={days} onChange={setDays} />
          {fresh}
        </div>

        <main ref={main} data-searching={needle ? "" : undefined} aria-busy={query.isFetching}
          className={cn("mx-auto max-w-[1360px] space-y-12 px-4 pt-4 pb-[calc(var(--sb)+80px)] transition-opacity sm:px-6 lg:pt-6 lg:pb-12 xl:px-8",
            query.isPlaceholderData && "opacity-60")}>
          {needle ? (
            <div role="status" className="flex items-center gap-3 rounded-lg border bg-card px-4 py-2.5 text-[13px]">
              <Search className="size-4 text-faint" />
              <span className="flex-1">{hits ? fmt.format(hits) + (hits === 1 ? " resultado" : " resultados") + " para “" + q.trim() + "”" : "Nada encontrado para “" + q.trim() + "”."}</span>
              <Button variant="ghost" className="h-10 sm:h-8" onClick={leave}>Limpar busca</Button>
            </div>
          ) : null}
          {!data ? (
            query.isError ? <ErrorBox message="Não foi possível ler os dados do painel." detail={(query.error as Error).message} onRetry={() => query.refetch()} /> : (
              <div className="space-y-4" aria-label="Carregando dados do painel">
                <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">{Array.from({ length: 4 }, (_, i) => <div key={i} className="h-[120px] animate-pulse rounded-xl border bg-card" />)}</div>
                <div className="grid gap-4 lg:grid-cols-[1.4fr_1fr]"><BlockSkeleton chart /><BlockSkeleton /></div>
                <BlockSkeleton rows={6} />
              </div>
            )
          ) : (
            <DataVersion value={query.dataUpdatedAt}><QueryScope value={needle}>
              {/* Sem pacote no período, toda página mostra o aviso da Visão geral em vez de ficar em branco. */}
              {!needle && (page === "overview" || !data.period.batches) ? <Overview data={data} d={d!} /> : null}
              {data.period.batches ? (
                <>
                  {on("problems") ? <Problems data={data} d={d!} /> : null}
                  {on("log") ? <Log data={data} /> : null}
                  {on("agents") ? <Agents d={d!} /> : null}
                  {on("effort") ? <Effort d={d!} /> : null}
                  {on("top") ? <Top d={d!} /> : null}
                  {on("places") ? <Places d={d!} /> : null}
                  {on("events") ? <Events d={d!} /> : null}
                  {needle || tab === "speed" ? <Speed data={data} d={d!} page={needle ? null : page} /> : null}
                  {on("trail") ? <Trail data={data} /> : null}
                  {on("machines") ? <Machines data={data} /> : null}
                  {on("env") ? <Env data={data} /> : null}
                  {on("health") ? <Health data={data} d={d!} /> : null}
                  {on("settings") ? <Settings d={d!} /> : null}
                  {on("raw") ? <Raw data={data} /> : null}
                </>
              ) : null}
            </QueryScope></DataVersion>
          )}
          {on("connect") && !noConnect ? (
            <DataVersion value={connectQuery.dataUpdatedAt}><QueryScope value={needle}>
              <Connect />
            </QueryScope></DataVersion>
          ) : null}
        </main>
      </div>
    </div>
  );
}
