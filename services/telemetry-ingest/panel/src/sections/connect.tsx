import { Laptop, ShieldAlert, Smartphone, Users, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { Block, BlockSkeleton, Empty, ErrorBox, Mono, Section, useQ } from "@/components/kit";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { HttpError, useConnect } from "@/lib/api";
import { connectView, failed, KIND, nameLabel, outcome, type FailureGroup } from "@/lib/connect";
import { ago, fmt, localStamp } from "@/lib/format";
import { section } from "@/lib/sections";
import type { ConnectAccount, ConnectEvent } from "@/lib/types";
import { cn } from "@/lib/utils";

const since = (iso: string) => ago(iso.slice(0, 19).replace("T", " "));
const date = (iso: string) => new Date(iso).toLocaleDateString("pt-BR");
const TONE = { ok: "bg-ok/15 text-ok", warn: "bg-warn/15 text-warn", bad: "bg-destructive/15 text-destructive" };
const LIMIT = 40;

const ERRORS: Record<string, string> = {
  connect_off: "O painel não tem o endereço e a chave do Connect (CONNECT_ADMIN_URL e CONNECT_ADMIN_KEY).",
  connect_key: "O Connect recusou a chave do painel ou está sem HC_ADMIN_KEY.",
  connect_unreachable: "O serviço do Connect não respondeu.",
};

function Outcome({ value }: { value: string }) {
  const [label, tone] = outcome(value);
  return <span className={cn("inline-flex shrink-0 whitespace-nowrap rounded-full px-2 py-0.5 text-[12px] font-medium", TONE[tone])}>{label}</span>;
}

function Name({ value }: { value: string }) {
  return value.startsWith("<") ? <span className="italic text-muted-foreground">{nameLabel(value)}</span> : <Mono>{value}</Mono>;
}

function Stat({ icon: Icon, label, value, note, bad }: { icon: LucideIcon; label: string; value: number; note: string; bad?: boolean }) {
  return (
    <div className={cn("flex min-h-[112px] flex-col rounded-xl border bg-card p-4 sm:p-5", bad && "border-destructive/35 bg-[color-mix(in_srgb,var(--destructive)_7%,var(--card))]")}>
      <span className="flex items-center gap-2 text-[12.5px] text-muted-foreground">
        <Icon className="size-4" style={{ color: bad ? "var(--destructive)" : "var(--hue)" }} strokeWidth={1.75} />{label}
      </span>
      <b className="mt-2 text-[30px] font-semibold leading-none tracking-[-0.025em] tabular">{fmt.format(value)}</b>
      <span className="mt-auto pt-2 text-[12px] text-muted-foreground">{note}</span>
    </div>
  );
}

function Failures({ groups, cut }: { groups: FailureGroup[]; cut: boolean }) {
  const explain = "Últimos 7 dias, juntas por nome e motivo. Senha errada repetida ou bloqueio por excesso de um nome só pede atenção." +
    (cut ? " Contadas só nas tentativas mais recentes que o Connect mandou: o número real é maior." : "");
  if (!groups.length) return <Block title="Falhas de entrada" explain={explain}><Empty tone="ok">Nenhuma falha de entrada nos últimos 7 dias.</Empty></Block>;
  return (
    <Block title="Falhas de entrada" explain={explain} items={groups} text={g => [KIND[g.kind] ?? g.kind, nameLabel(g.name), outcome(g.outcome)[0]].join(" ")}
      className="border-destructive/30 bg-[color-mix(in_srgb,var(--destructive)_5%,var(--card))]">
      {shown => (
        <ul className="divide-y">
          {shown.map(g => (
            <li key={g.key} className="flex min-h-12 items-center gap-3 py-2.5 text-[13px]">
              <div className="min-w-0 flex-1 space-y-1 sm:flex sm:items-center sm:gap-3 sm:space-y-0">
                <Outcome value={g.outcome} />
                <span className="block min-w-0 sm:flex-1"><span className="text-muted-foreground">{KIND[g.kind] ?? g.kind} · </span><Name value={g.name} /></span>
                <span className="block text-[12px] text-muted-foreground tabular">{g.ips} IP{g.ips === 1 ? "" : "s"} · última {since(g.last)}</span>
              </div>
              <b className="w-10 shrink-0 text-right font-semibold tabular">{fmt.format(g.count)}×</b>
            </li>
          ))}
        </ul>
      )}
    </Block>
  );
}

function Account({ a }: { a: ConnectAccount }) {
  return (
    <li className="py-4 first:pt-1">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="grid size-8 shrink-0 place-items-center rounded-full bg-secondary text-[13px] font-semibold uppercase ring-1 ring-border-strong">{a.name[0]}</span>
        <Mono className="text-[13.5px] font-medium">{a.name}</Mono>
        <span className={cn("rounded-full px-2 py-0.5 text-[12px] font-medium", a.active ? "bg-ok/15 text-ok" : "bg-secondary text-muted-foreground")}>{a.active ? "Ativa" : "Desativada"}</span>
        <span className="ml-auto text-[12px] text-muted-foreground">criada {date(a.created_at)} · {a.last_session ? "última entrada " + since(a.last_session) : "sem entrada nos últimos 30 dias"}</span>
      </div>
      <div className="mt-3 grid gap-3 sm:grid-cols-2 sm:pl-11">
        <div>
          <h4 className="mb-1 text-[11.5px] font-medium uppercase tracking-[0.06em] text-faint">Máquinas · {a.machines.length}</h4>
          {a.machines.length ? (
            <ul className="space-y-1">
              {a.machines.map(m => (
                <li key={m.name} className="flex min-h-8 items-center gap-2 text-[13px]">
                  <span className={cn("size-2 shrink-0 rounded-full", m.online ? "bg-ok" : "bg-faint")} />
                  <Mono>{m.name}</Mono>
                  {m.status === "pending" ? <span className="rounded-full bg-warn/15 px-2 py-0.5 text-[11.5px] text-warn">esperando liberação</span> : null}
                  <span className="ml-auto text-[12px] text-muted-foreground">{[m.city, m.online ? "online" : m.last_seen ? "visto " + since(m.last_seen) : "nunca conectou"].filter(Boolean).join(" · ")}</span>
                </li>
              ))}
            </ul>
          ) : <p className="text-[12.5px] text-faint">Nenhuma máquina ligada.</p>}
        </div>
        <div>
          <h4 className="mb-1 text-[11.5px] font-medium uppercase tracking-[0.06em] text-faint">Aparelhos · {a.devices.length}</h4>
          {a.devices.length ? (
            <ul className="space-y-1">
              {a.devices.map((d, i) => (
                <li key={i} className="flex min-h-8 items-center gap-2 text-[13px]">
                  <Smartphone className="size-3.5 shrink-0 text-faint" strokeWidth={1.75} />
                  <span className="min-w-0 truncate">{d.name}</span>
                  {d.test ? <span className="shrink-0 rounded-full bg-warn/15 px-2 py-0.5 text-[11.5px] text-warn">teste</span> : null}
                  <span className={cn("ml-auto shrink-0 text-[12px]", d.status === "approved" ? "text-muted-foreground" : "text-warn")}>
                    {[d.city, d.last_used ? "usado " + since(d.last_used) : null,
                      d.status === "approved" ? "liberado " + (d.approved_at ? date(d.approved_at) : "") : "esperando liberação"].filter(Boolean).join(" · ")}
                  </span>
                </li>
              ))}
            </ul>
          ) : <p className="text-[12.5px] text-faint">Nenhum aparelho registrado.</p>}
        </div>
      </div>
    </li>
  );
}

function Accounts({ accounts }: { accounts: ConnectAccount[] }) {
  return (
    <Block title="Contas" explain="Máquina online é a que falou com o Connect no último minuto e meio. Aparelho revogado não aparece. Cidade aproximada pelo endereço de rede, com dados da DB-IP."
      items={accounts} text={a => [a.name, ...a.machines.map(m => m.name), ...a.devices.map(d => d.name)].join(" ")}>
      {shown => shown.length ? <ul className="divide-y">{shown.map(a => <Account key={a.name} a={a} />)}</ul> : <Empty>Nenhuma conta criada ainda.</Empty>}
    </Block>
  );
}

const eventText = (e: ConnectEvent) => [KIND[e.kind] ?? e.kind, nameLabel(e.name), e.ip, outcome(e.outcome)[0]].join(" ");

function Attempts({ events, total }: { events: ConnectEvent[]; total: number }) {
  const [only, setOnly] = useState<"all" | "failed">("all");
  const [all, setAll] = useState(false);
  const q = useQ();
  const cut = total > events.length ? "Mostra as " + fmt.format(events.length) + " mais recentes de " + fmt.format(total) + "." : "";
  return (
    <Block title="Tentativas de entrada" explain={"Entrar, criar conta e buscar o nome, dos últimos 30 dias. " + cut} items={events} text={eventText}>
      {found => {
        const rows = only === "failed" ? found.filter(failed) : found;
        const shown = all || q ? rows : rows.slice(0, LIMIT);
        return (
          <div>
            <ToggleGroup type="single" value={only} onValueChange={v => v && setOnly(v as "all" | "failed")} variant="outline" size="sm" aria-label="Filtrar tentativas" className="mb-1 justify-start">
              <ToggleGroupItem value="all" className="h-10 px-3 sm:h-8">Todas · {fmt.format(found.length)}</ToggleGroupItem>
              <ToggleGroupItem value="failed" className="h-10 px-3 sm:h-8">Falhas · {fmt.format(found.filter(failed).length)}</ToggleGroupItem>
            </ToggleGroup>
            {shown.length ? (
              <>
                <div className="hidden md:block">
                  <Table>
                    <TableHeader><TableRow><TableHead>Quando</TableHead><TableHead>Tipo</TableHead><TableHead>Nome</TableHead><TableHead>IP</TableHead><TableHead>Resultado</TableHead></TableRow></TableHeader>
                    <TableBody>
                      {shown.map((e, i) => (
                        <TableRow key={i} className={cn(outcome(e.outcome)[1] === "bad" && "bg-destructive/[0.04]")}>
                          <TableCell className="text-muted-foreground tabular">{localStamp(e.at)}</TableCell>
                          <TableCell>{KIND[e.kind] ?? e.kind}</TableCell>
                          <TableCell><Name value={e.name} /></TableCell>
                          <TableCell><Mono className="text-muted-foreground">{e.ip}</Mono></TableCell>
                          <TableCell><Outcome value={e.outcome} /></TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </div>
                <ul className="divide-y md:hidden">
                  {shown.map((e, i) => (
                    <li key={i} className="flex items-start gap-3 py-2.5 text-[13px]">
                      <div className="min-w-0 flex-1">
                        <span className="text-muted-foreground">{KIND[e.kind] ?? e.kind} · </span><Name value={e.name} />
                        <div className="text-[12px] text-muted-foreground">{localStamp(e.at)} · <Mono>{e.ip}</Mono></div>
                      </div>
                      <Outcome value={e.outcome} />
                    </li>
                  ))}
                </ul>
              </>
            ) : <Empty>{only === "failed" ? "Nenhuma falha no período." : "Nenhuma tentativa no período."}</Empty>}
            {rows.length > LIMIT && !q ? (
              <Button variant="ghost" size="sm" className="h-9 text-muted-foreground" onClick={() => setAll(a => !a)} aria-expanded={all}>
                {all ? "Mostrar só " + LIMIT : "Mostrar todas as " + fmt.format(rows.length)}
              </Button>
            ) : null}
          </div>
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
  const code = query.error instanceof HttpError ? query.error.code ?? "" : "";
  if (code === "connect_forbidden") return null;
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}
      aside={v ? <div className="hidden shrink-0 text-right sm:block"><b className="block text-[22px] font-semibold leading-tight tracking-[-0.02em] tabular">{fmt.format(v.accounts)}</b><small className="text-[12px] text-muted-foreground">conta{v.accounts === 1 ? "" : "s"}</small></div> : null}>
      {!o || !v ? (
        query.isError ? <ErrorBox message={ERRORS[code] ?? "Não foi possível ler o Connect."} detail={(query.error as Error).message} onRetry={() => query.refetch()} /> : (
          <div className="space-y-4" aria-label="Carregando o Connect">
            <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">{Array.from({ length: 4 }, (_, i) => <div key={i} className="h-[112px] animate-pulse rounded-xl border bg-card" />)}</div>
            <BlockSkeleton rows={5} />
          </div>
        )
      ) : (
        <>
          {query.isError ? <ErrorBox message={(ERRORS[code] ?? "Não foi possível reler o Connect.") + " Mostrando a última leitura."} onRetry={() => query.refetch()} /> : null}
          {!q ? (
            <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
              <Stat icon={Users} label="Contas" value={v.accounts} note={v.inactive ? fmt.format(v.inactive) + " desativada" + (v.inactive === 1 ? "" : "s") : "todas ativas"} />
              <Stat icon={Laptop} label="Máquinas online" value={v.online} note={"de " + fmt.format(v.machines) + " ligada" + (v.machines === 1 ? "" : "s") + " ao Connect"} />
              <Stat icon={Smartphone} label="Aparelhos liberados" value={v.devices} note={v.pending ? fmt.format(v.pending) + " esperando liberação" : "nenhum esperando"} />
              <Stat icon={ShieldAlert} label="Falhas de entrada" value={v.fails24h} note={v.cut24h ? "pelo menos, nas últimas 24 h" : "nas últimas 24 h"} bad={v.fails24h > 0} />
            </div>
          ) : null}
          <Failures groups={v.groups} cut={v.cut7d} />
          <Accounts accounts={o.accounts} />
          <Attempts events={o.events} total={o.events_total} />
        </>
      )}
    </Section>
  );
}
