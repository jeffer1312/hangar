import { Fragment, useState } from "react";
import { BarList, Block, Empty, ErrorBox, Mono, Parts, Section } from "@/components/kit";
import { ShareTable } from "@/components/share";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { envGroups } from "@/lib/environment";
import { bucketLabel, dimsLabel, type Derived, type EventCard } from "@/lib/derive";
import { fmt, localStamp, quantity, upper } from "@/lib/format";
import { OS_LABEL, VALUES } from "@/lib/labels";
import { section } from "@/lib/sections";
import type { Summary } from "@/lib/types";
import { cn } from "@/lib/utils";
import { standingText, versionView, type Tier, type VersionRow } from "@/lib/versions";

const UNIT: [string, string] = ["máquina", "máquinas"];

export function Machines({ data }: { data: Summary }) {
  const s = section("machines"), v = data.machines && data.published && Object.keys(data.published.channels).length ? versionView(data.machines, data.published) : null;
  const env = (key: string, say: (v: string) => string) => data.env.filter(e => e.key === key).sort((a, b) => b.machines - a.machines).map(e => ({ key: e.value, label: say(e.value), value: e.machines }));
  const cards = ([
    { event: "os", title: "Sistema", explain: "Sistema operacional de cada máquina.", bars: env("os", osName) },
    { event: "channel", title: "Canal de atualização", explain: "Estável recebe só versões publicadas; testes recebe antes.", bars: env("channel", c => VALUES.channel[c] ?? c) },
    { event: "per_owner", title: "Máquinas por pessoa", explain: "Em quantas máquinas cada pessoa usa o Hangar, nos últimos 30 dias.", unit: ["pessoa", "pessoas"],
      bars: data.per_owner.map(p => ({ key: String(p.machines), label: quantity(p.machines, "máquina", "máquinas"), value: p.owners })) },
  ] as EventCard[]).filter(c => c.bars.length);
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}
      mood={!v || !(v.ok + v.near + v.far) ? undefined : v.far ? "warn" : "ok"}
      lead={v && v.ok + v.near + v.far ? <><b>{fmt.format(v.ok)} de {quantity(v.ok + v.near + v.far, "máquina", "máquinas")}</b>.{v.near ? " Outras " + fmt.format(v.near) + " estão quase em dia." : ""}{v.far ? <> <b>{fmt.format(v.far)}</b> {v.far === 1 ? "ficou" : "ficaram"} bem para trás.</> : null}</> : undefined}>
      <Versions data={data} />
      {cards.length ? <ShareTable title="Como são essas máquinas" cards={cards} unit={UNIT} /> : null}
    </Section>
  );
}

export function Env({ data }: { data: Summary }) {
  const s = section("env"), groups = envGroups(data.machine_env ?? []);
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}>
      {groups.length ? groups.map(g => {
        const cards = g.cards.map(c => ({ ...c, event: c.key })), installed = cards.find(c => c.event === "cli_installed");
        return (
          <Fragment key={g.title}>
            {/* Uma máquina tem vários agentes: não é proporção, é contagem. */}
            {installed ? <Block title={installed.title} explain={installed.explain} items={installed.bars} text={b => b.label}>{shown => <BarList items={shown.map(b => ({ ...b, text: b.label }))} unit={UNIT} />}</Block> : null}
            <ShareTable title={g.title} explain="Pelo último envio de cada máquina no período." cards={cards.filter(c => c !== installed)} unit={UNIT} />
          </Fragment>
        );
      }) : <Block title={s.name}><Empty>Nenhuma máquina mandou esses dados no período.</Empty></Block>}
    </Section>
  );
}

export function Health({ d }: { d: Derived }) {
  const s = section("health"), stops = d.health.find(c => c.event === "server_exit")?.bars ?? [], crash = stops.find(b => /queda/.test(b.label));
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}
      mood={!stops.length ? undefined : crash ? "warn" : "ok"}
      lead={crash ? <>Ele parou {quantity(stops.reduce((n, b) => n + b.value, 0), "vez", "vezes")} no período e <b>{crash.value === 1 ? "uma foi queda" : fmt.format(crash.value) + " foram quedas"}</b>. As outras foram paradas normais.</> : stops.length ? <><b>Sim.</b> Nenhuma queda no período.</> : undefined}>
      {d.health.length ? <ShareTable title="O que o servidor registrou" cards={d.health} unit={["vez", "vezes"]} /> : <Block title={s.name}><Empty>Nenhum registro do servidor no período.</Empty></Block>}
    </Section>
  );
}

const osName = (os: string) => OS_LABEL[os] ?? os;
const SQUARE: Record<Tier, string> = { ok: "bg-ok", near: "bg-warn", far: "bg-destructive", none: "bg-faint" };
const CHIP: Record<Tier, string> = { ok: "bg-ok/15 text-ok", near: "bg-warn/15 text-warn", far: "bg-destructive/15 text-destructive", none: "bg-secondary text-muted-foreground" };
const LIST_LIMIT = 8;
const TITLE = "Em dia com a última versão";
type Filter = "all" | "late" | "checkout";
const FILTERS: [Filter, string][] = [["all", "Todas"], ["late", "Atrasadas"], ["checkout", "Do código"]];
const passes = (f: Filter, r: { tier: Tier; standing: { kind: string } }) =>
  f === "all" || (f === "late" ? r.tier === "near" || r.tier === "far" : r.standing.kind === "checkout");

// Sem a comparação (versões publicadas não lidas, receptor antigo): só as versões de cada máquina.
function VersionsOnly({ data, children }: { data: Summary; children: React.ReactNode }) {
  const items = data.env.filter(e => e.key === "version").map(e => ({ key: e.value, text: e.value, label: <span className="font-mono text-[13.5px]">{e.value}</span>, value: e.machines }));
  return (
    <Block title={TITLE} explain="Versão instalada em cada máquina, pelo último envio dela." items={items} text={i => i.text}>
      {shown => <>{children}{shown.length ? <BarList items={shown} unit={["máquina", "máquinas"]} limit={8} /> : <Empty>Sem dados.</Empty>}</>}
    </Block>
  );
}

// Uma máquina por quadrado, em linhas pelo atraso: mostra quantas e quais de uma vez. Tocar diz qual é.
function Fleet({ rows }: { rows: VersionRow[] }) {
  const [pick, setPick] = useState<string | null>(null);
  const id = (r: VersionRow) => r.machine.label + r.machine.os;
  const lines = new Map<string, VersionRow[]>();
  for (const r of [...rows].reverse()) {
    const name = r.tier === "none" ? "Fora da conta" : upper(standingText(r.standing));
    (lines.get(name) ?? lines.set(name, []).get(name)!).push(r);
  }
  // Fora da conta (checkout, outro canal) fica por último.
  const order = [...lines].sort((a, b) => Number(a[0] === "Fora da conta") - Number(b[0] === "Fora da conta"));
  const chosen = rows.find(r => id(r) === pick);
  return (
    <div className="space-y-3">
      <ul className="space-y-2.5">
        {order.map(([name, xs]) => (
          <li key={name} className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-3 gap-y-1.5 text-[14px] sm:grid-cols-[172px_minmax(0,1fr)_28px]">
            <span className="pt-0.5 text-muted-foreground">{name}</span>
            <span className="col-span-2 row-start-2 flex flex-wrap gap-1 sm:col-span-1 sm:row-start-auto">
              {xs.map(r => (
                <button key={id(r)} type="button" aria-pressed={pick === id(r)} aria-label={r.machine.label + ", " + osName(r.machine.os) + ", " + r.machine.version} onClick={() => setPick(p => (p === id(r) ? null : id(r)))}
                  className={cn("size-7 rounded-[7px] sm:size-6 sm:rounded-[6px] transition-opacity hover:opacity-100", SQUARE[r.tier], pick && pick !== id(r) ? "opacity-35" : "opacity-85", pick === id(r) && "opacity-100 ring-2 ring-foreground ring-offset-2 ring-offset-card")} />
              ))}
            </span>
            <b className="pt-0.5 text-right font-medium tabular">{xs.length}</b>
          </li>
        ))}
      </ul>
      <p role="status" className="min-h-5 text-[13.5px] text-muted-foreground">
        {chosen ? <><Mono className="text-foreground">{chosen.machine.label}</Mono>, {osName(chosen.machine.os)}, versão <Mono className="text-foreground">{chosen.machine.version}</Mono>, último envio {localStamp(chosen.machine.last)}</> : "Toque num quadrado para ver qual é a máquina."}
      </p>
    </div>
  );
}

function Versions({ data }: { data: Summary }) {
  const [all, setAll] = useState(false);
  const [filter, setFilter] = useState<Filter>("all");
  const { machines, published } = data;
  if (!machines || !published) {
    return <VersionsOnly data={data}><ErrorBox message="O receptor não mandou as versões publicadas, então não dá para dizer quem está atrás." /></VersionsOnly>;
  }
  if (!Object.keys(published.channels).length) {
    return (
      <VersionsOnly data={data}>
        {published.error
          ? <ErrorBox message="Não deu para ler as versões publicadas no GitHub, então não dá para dizer quem está atrás." detail={published.error} />
          : <p role="status" className="text-[14px] text-muted-foreground">Lendo as versões publicadas no GitHub…</p>}
      </VersionsOnly>
    );
  }
  if (!machines.length) return <Block title={TITLE}><Empty>Nenhuma máquina mandou dados no período.</Empty></Block>;
  const v = versionView(machines, published);
  const rows = v.rows.map(r => ({ ...r, text: [r.machine.label, osName(r.machine.os), r.machine.version, standingText(r.standing)].join(" ") }));
  return (
    <div className="grid items-start gap-4 lg:grid-cols-2">
      <Block title="Uma máquina por quadrado" explain="Cada quadrado é uma máquina, pelo último envio dela no período, comparado com o que está publicado no canal e no sistema dela.">
        <Fleet rows={v.rows} />
        <h4 className="border-t pt-3 text-[14px] font-medium">Versão mais nova de cada sistema</h4>
        <dl className="-mt-1 divide-y text-[14px]">
          {v.latest.map(l => (
            <div key={l.channel + l.os} className="flex flex-wrap items-baseline gap-x-3 py-2">
              <dt className="flex-1 whitespace-nowrap text-muted-foreground">{osName(l.os)}{l.channel === "latest" ? "" : ", " + (VALUES.channel[l.channel] ?? l.channel)}</dt>
              <dd><Mono>{l.version}</Mono></dd>
              <dd className="w-28 text-right text-[13px] text-muted-foreground">{localStamp(l.at)}</dd>
            </div>
          ))}
        </dl>
        {published.error ? <p className="text-[13px] text-muted-foreground">A última leitura no GitHub falhou ({published.error}); os canais já lidos usam a leitura anterior.</p> : null}
      </Block>
      <Block title="Cada máquina" explain="As máquinas são anônimas: o código é o começo do identificador dela." items={rows} text={r => r.text}>
        {found => { const shown = found.filter(r => passes(filter, r)); const whole = filter === "all" && found.length === rows.length; return (
          <div>
            <ToggleGroup type="single" value={filter} onValueChange={v => v && setFilter(v as Filter)} variant="outline" size="sm" aria-label="Filtrar máquinas"
              className="mb-1 flex-wrap justify-start">
              {FILTERS.map(([value, label]) => (
                <ToggleGroupItem key={value} value={value} className="h-10 px-3 sm:h-8">{label} · {found.filter(r => passes(value, r)).length}</ToggleGroupItem>
              ))}
            </ToggleGroup>
            {shown.length ? (
              <ul className="divide-y">
                {(all || !whole ? shown : shown.slice(0, LIST_LIMIT)).map(r => (
                  <li key={r.machine.label + r.machine.os} className="flex min-h-12 items-center gap-3 py-2.5 text-[14px]">
                    <div className="min-w-0 flex-1">
                      <Mono>{r.machine.label}</Mono> · {osName(r.machine.os)}
                      <div className="text-[13px] text-muted-foreground"><Mono>{r.machine.version}</Mono> · último envio {localStamp(r.machine.last)}</div>
                    </div>
                    <span className={cn("shrink-0 whitespace-nowrap rounded-full px-2 py-0.5 text-[13px] font-medium", CHIP[r.tier])}>
                      {r.tier === "ok" ? "✓ " : ""}{standingText(r.standing)}
                    </span>
                  </li>
                ))}
              </ul>
            ) : <Empty>Nenhuma máquina com esse filtro.</Empty>}
            {rows.length > LIST_LIMIT && whole ? (
              <Button variant="ghost" size="sm" className="h-9 text-muted-foreground" onClick={() => setAll(a => !a)} aria-expanded={all}>
                {all ? "Mostrar só " + LIST_LIMIT : "Mostrar todas as " + fmt.format(rows.length)}
              </Button>
            ) : null}
          </div>
        ); }}
      </Block>
    </div>
  );
}

export function Settings({ d }: { d: Derived }) {
  const s = section("settings");
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}>
      {!d.settingGroups.length ? <Block title="Preferências"><Empty>Nenhuma máquina mandou as preferências ainda: elas chegam a partir da versão que coleta esse retrato.</Empty></Block>
        : <Parts label="Grupo" items={d.settingGroups.map(([group, cards]) => ({ id: group, name: group, count: cards.length, node: <ShareTable title={group} cards={cards} unit={UNIT} /> }))} />}
    </Section>
  );
}

export function Raw({ data }: { data: Summary }) {
  const s = section("raw");
  const [open, setOpen] = useState(false);
  const RAW_LIMIT = 20;
  const rows = data.counters.map((c, i) => ({ i, c, detail: dimsLabel(c.dims), bucket: c.bucket ? bucketLabel(c.bucket) : "" }));
  return (
    <Section id={s.id} title={s.name} explain={s.explain} hue={s.hue} icon={s.icon}>
      <Block title={rows.length + " linhas, como chegaram"} items={rows} text={r => r.c.event + " " + r.detail + " " + r.bucket}
        action={<button type="button" onClick={() => setOpen(o => !o)} aria-expanded={open}
          className="inline-flex min-h-10 items-center gap-1 rounded-md px-2 text-[14px] text-primary hover:bg-accent/50">
          {open ? "Mostrar só " + RAW_LIMIT : "Mostrar todas"}</button>}>
        {found => { const shown = open || found.length < rows.length ? found : found.slice(0, RAW_LIMIT); return (
          shown.length ? (
            <>
              <div className="hidden md:block">
                <Table>
                  <TableHeader><TableRow><TableHead>Evento</TableHead><TableHead>Detalhe</TableHead><TableHead>Duração</TableHead>
                    <TableHead className="text-right">Vezes</TableHead><TableHead className="text-right">Máquinas</TableHead></TableRow></TableHeader>
                  <TableBody>
                    {shown.map(({ i, c, detail, bucket }) => (
                      <TableRow key={i}>
                        <TableCell><Mono>{c.event}</Mono></TableCell>
                        <TableCell className="whitespace-normal">{detail}</TableCell>
                        <TableCell className="text-muted-foreground">{bucket}</TableCell>
                        <TableCell className="text-right tabular">{fmt.format(c.count)}</TableCell>
                        <TableCell className="text-right tabular">{c.machines}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </div>
              <ul className="divide-y md:hidden">
                {shown.map(({ i, c, detail, bucket }) => (
                  <li key={i} className="flex items-start gap-3 py-2.5">
                    <div className="min-w-0 flex-1"><Mono className="block">{c.event}</Mono><span className="text-[13.5px] text-muted-foreground">{detail}{bucket ? " · " + bucket : ""}</span></div>
                    <div className="text-right text-[13px] text-muted-foreground"><b className="block text-[14px] font-medium text-foreground tabular">{fmt.format(c.count)}</b>{c.machines} máq.</div>
                  </li>
                ))}
              </ul>
            </>
          ) : <Empty>Nenhuma linha.</Empty>
        ); }}
      </Block>
    </Section>
  );
}
