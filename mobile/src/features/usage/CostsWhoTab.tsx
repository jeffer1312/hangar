import { useState } from 'react';
import { ScrollView, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { custoDesconhecido, partirOcultos, precoParcial, type DimBucket } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';
import { SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { useCosts } from './CostsModel';
import { Panel, RankRow, Segmented, SourceMark } from './CostsVisuals';
import { Action, compactNumber, Copy, number, Paged, percent } from './ReportUI';
import { dimensions, rawTokens, type Dimension } from './costs-model';

type Who = 'project' | 'sessions' | 'model' | 'servidor' | 'provider' | 'source';

function usePalette() {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  return [...theme.tokens.chart, sc.muted];
}

export function CostsWhoTab() {
  const { selected } = useCosts();
  const [who, setWho] = useState<Who>('project');
  // Fica fora de Projects: a lista some enquanto o relatório recarrega e voltaria sem os escondidos.
  const [hidden, setHidden] = useState(new Set<string>());
  const [limit, setLimit] = useState(12);
  const options = [{ key: 'project', label: m.custos_quem_projetos() }, { key: 'sessions', label: m.custos_quem_sessoes() }, { key: 'model', label: m.custos_quem_modelos() },
    ...(selected.length > 1 ? [{ key: 'servidor', label: m.custos_quem_maquinas() }] : []), { key: 'provider', label: m.custos_quem_provedor() }, { key: 'source', label: m.custos_quem_cli() }];
  const current = options.some((option) => option.key === who) ? who : 'project';
  return <CostsPage title={m.custos_quem_titulo()}>
    <ScrollView horizontal showsHorizontalScrollIndicator={false}><Segmented label={m.custos_quem_titulo()} value={current} onChange={(key) => setWho(key as Who)} options={options} /></ScrollView>
    {current === 'project' ? <Projects hidden={hidden} setHidden={setHidden} limit={limit} setLimit={setLimit} /> : current === 'sessions' ? <Sessions /> : current === 'model' ? <Models /> : <Ranking dim={current} />}
  </CostsPage>;
}

/** O que a linha mostra embaixo do nome: a parte do total, os tokens e, quando há, o aviso de preço. */
function useMeta() {
  const { labelPrice } = useCosts();
  return (bucket: DimBucket, sum: number, model?: string) => [m.mobile_costs_share_total({ pct: custoDesconhecido(bucket) ? '—' : percent(bucket.cost, sum) }),
    `${compactNumber(rawTokens(bucket))} ${m.ctx_tokens()}`, labelPrice(bucket, model)].filter(Boolean).join(' · ');
}

const byCost = (a: DimBucket, b: DimBucket) => b.cost - a.cost || a.key.localeCompare(b.key);

function Ranking({ dim }: { dim: Exclude<Dimension, 'project' | 'model'> }) {
  const { view, report, cost, labelOf, toggleFilter, filter } = useCosts();
  const palette = usePalette();
  const sc = useSettingsColors();
  const meta = useMeta();
  const buckets = [...(dim === 'servidor' ? report.by_servidor : view.groups[dim])].sort(byCost);
  const max = Math.max(1e-9, ...buckets.map((bucket) => bucket.cost));
  const sum = buckets.reduce((total, bucket) => total + bucket.cost, 0);
  const hint = dim === 'provider' ? m.custos_quem_cobra() : dim === 'source' ? m.custos_qual_agente() : m.custos_onde_sessao();
  return <Panel title={dim === 'provider' ? m.custos_por_provedor() : dim === 'source' ? m.custos_por_fonte() : m.custos_por_maquina()} icon={dim === 'servidor' ? 'Monitor' : dim === 'source' ? 'Terminal' : 'Building2'} tone={sc.accent}>
    <Copy muted>{hint}</Copy>
    {!buckets.length && <Copy muted>{m.uso_vazio_secao()}</Copy>}
    {buckets.map((bucket, index) => {
      const name = dim === 'provider' ? labelOf(dim, bucket.key) : bucket.label ?? labelOf(dim, bucket.key);
      return <RankRow key={bucket.key} index={index} highlight={index === 0 || !!filter[dim]?.includes(bucket.key)} color={palette[index % palette.length]}
        mark={dim === 'servidor' ? <Icon name="Monitor" size={15} color={palette[index % palette.length]} /> : <SourceMark source={bucket.key} color={palette[index % palette.length]} />}
        name={name} value={cost(bucket)} meta={meta(bucket, sum)} fraction={bucket.cost / max} onPress={() => toggleFilter(dim, bucket.key)} accessibilityHint={m.mobile_costs_who_hint()} />;
    })}
    {buckets.length > 0 && <Copy muted>{m.mobile_costs_who_hint()}</Copy>}
  </Panel>;
}

function Projects({ hidden, setHidden, limit, setLimit }: { hidden: Set<string>; setHidden: (next: Set<string>) => void; limit: number; setLimit: (next: number) => void }) {
  const { view, cost, money, toggleFilter, filter } = useCosts();
  const palette = usePalette();
  const sc = useSettingsColors();
  const meta = useMeta();
  const split = partirOcultos([...view.groups.project].sort(byCost), hidden);
  const max = Math.max(1e-9, ...split.visiveis.map((bucket) => bucket.cost));
  const sum = split.visiveis.reduce((total, bucket) => total + bucket.cost, 0);
  const hiddenTotal = split.escondidos.reduce((total, bucket) => total + bucket.cost, 0);
  return <Panel title={m.custos_por_projeto()} icon="Folder" tone={sc.accent}>
    <Copy muted>{m.custos_pasta_sessao()}</Copy>
    {!split.visiveis.length && <Copy muted>{m.uso_vazio_secao()}</Copy>}
    {split.visiveis.slice(0, limit).map((bucket, index) => <RankRow key={bucket.key} index={index} mark={String(index + 1)} color={palette[index % palette.length]}
      highlight={index === 0 || !!filter.project?.includes(bucket.key)} name={bucket.label ?? bucket.key} value={cost(bucket)}
      meta={`${meta(bucket, sum)}${index === 0 ? ` · ${number(bucket.sessions)} ${m.uso_col_sessoes()}` : ''}`} fraction={bucket.cost / max}
      onPress={() => toggleFilter('project', bucket.key)} onLongPress={() => setHidden(new Set([...hidden, bucket.key]))} accessibilityHint={m.mobile_costs_project_hint()} />)}
    {split.visiveis.length > limit && <Action label={limit === 12 ? m.custos_ver_projetos({ n: split.visiveis.length }) : m.uso_mostrar_mais({ n: Math.min(50, split.visiveis.length - limit) })} icon="ChevronRight" onPress={() => setLimit(Math.min(limit + 50, split.visiveis.length))} />}
    {limit > 12 && <Action label={m.custos_mostrar_menos()} onPress={() => setLimit(12)} />}
    {split.visiveis.length > 0 && <Copy muted>{m.mobile_costs_project_hint()}</Copy>}
    {split.escondidos.length > 0 && <View style={{ gap: SPACE[1] }}>
      <Copy muted>{m.custos_fora_da_lista({ n: split.escondidos.length, valor: hiddenTotal === 0 && split.escondidos.some(custoDesconhecido) ? '—' : money(hiddenTotal) })}</Copy>
      {split.escondidos.map((bucket) => <Action key={bucket.key} label={bucket.key} icon="Eye" onPress={() => setHidden(new Set([...hidden].filter((key) => key !== bucket.key)))} />)}
      <Action label={m.custos_mostrar_todos()} onPress={() => setHidden(new Set())} />
    </View>}
  </Panel>;
}

function Sessions() {
  const { report, filter, load, cost, money, labelOf } = useCosts();
  const palette = usePalette();
  const sc = useSettingsColors();
  const [expanded, setExpanded] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const sessions = report.sessoes.filter((session) => dimensions.every((dim) => !filter[dim]?.length || filter[dim]!.includes(session[dim]))).sort((a, b) => b.cost - a.cost);
  const max = Math.max(1e-9, ...sessions.map((session) => session.cost));
  const withCost = (text: string, value: number | undefined) => value === undefined ? text : `${text} · ${money(value)}`;
  return <Panel title={m.custos_sessoes_caras()} icon="Flame" tone={sc.accent}>
    <Copy muted>{m.custos_sessoes_hint()}</Copy>
    {!report.sessoes.length && <Copy muted>{load.parts.some((p) => p.report && !Array.isArray(p.report.sessoes)) ? m.custos_sessoes_atualize() : m.custos_sessoes_vazio()}</Copy>}
    {sessions.slice(0, expanded ? 30 : 10).map((session, index) => {
      const key = `${session.servidor}:${session.session_id}`;
      const color = palette[index % palette.length];
      return <View key={key}>
        <RankRow index={index} highlight={index === 0} color={color} mark={<SourceMark source={session.source} color={color} />} name={session.project || session.session_id}
          value={cost(session, session.model)} meta={`${session.model} · ${labelOf('servidor', session.servidor)}`} fraction={session.cost / max}
          expanded={open === key} onPress={() => setOpen(open === key ? null : key)} />
        {open === key && <View style={{ gap: SPACE[1], paddingLeft: SPACE[8] + SPACE[2], paddingBottom: SPACE[2] }}>
          <Copy>{`${session.source} · ${labelOf('provider', session.provider)}`}</Copy>
          <Copy>{`${withCost(m.custos_sessao_entrada({ tokens: compactNumber(session.input + session.cache_write) }), session.cost_input === undefined || session.cost_cache_write === undefined ? undefined : session.cost_input + session.cost_cache_write)} · ${withCost(m.custos_sessao_saida({ tokens: compactNumber(session.output) }), session.cost_output)} · ${m.custos_subagentes()}: ${number(session.subagentes)}`}</Copy>
          {session.custo_regravado > 0 && <Copy>{m.custos_sessao_cache_perdido({ valor: money(session.custo_regravado) })}</Copy>}
          <Copy muted>{`${session.session_id} · ${session.inicio} — ${session.fim}`}</Copy>
        </View>}
      </View>;
    })}
    {sessions.length > 10 && <Action label={expanded ? m.custos_mostrar_menos() : m.custos_ver_sessoes({ n: Math.min(30, sessions.length) })} onPress={() => setExpanded(!expanded)} />}
  </Panel>;
}

function Models() {
  const { view, report, rates, cost, money, toggleFilter, filter } = useCosts();
  const palette = usePalette();
  const sc = useSettingsColors();
  const meta = useMeta();
  const [sort, setSort] = useState<'cost' | 'tokens' | 'name'>('cost');
  const [ratesOpen, setRatesOpen] = useState(false);
  const buckets = [...view.groups.model].sort((a, b) => sort === 'name' ? a.key.localeCompare(b.key) : sort === 'tokens' ? rawTokens(b) - rawTokens(a) || a.key.localeCompare(b.key) : byCost(a, b));
  const max = Math.max(1e-9, ...buckets.map((bucket) => sort === 'tokens' ? rawTokens(bucket) : bucket.cost));
  const sum = buckets.reduce((total, bucket) => total + bucket.cost, 0);
  return <Panel title={m.custos_por_modelo()} icon="Cpu" tone={sc.accent}>
    <Copy muted>{m.custos_com_tarifa()}</Copy>
    <Segmented label={m.custos_por_modelo()} value={sort} onChange={(v) => setSort(v as typeof sort)} options={[{ key: 'cost', label: m.custos_custo() }, { key: 'tokens', label: m.ctx_tokens() }, { key: 'name', label: m.uso_col_nome() }]} />
    <Paged key={sort} items={buckets} render={(bucket, index) => <View style={{ gap: SPACE[1] }}>
      <RankRow index={index} mark={String(index + 1)} color={palette[index % palette.length]} highlight={index === 0 || !!filter.model?.includes(bucket.key)} name={bucket.key} value={cost(bucket, bucket.key)}
        meta={`${m.custos_col_entrada()}: ${compactNumber(bucket.input + bucket.cache_write + bucket.cache_read)} / ${compactNumber(bucket.input)}${bucket.cache_write === 0 && bucket.cache_read > 0 ? '*' : ''} · ${meta(bucket, sum, bucket.key)}`}
        fraction={(sort === 'tokens' ? rawTokens(bucket) : bucket.cost) / max} onPress={() => toggleFilter('model', bucket.key)} accessibilityHint={m.mobile_costs_who_hint()} />
      {precoParcial(bucket.key, bucket.cost > 0 || rates.has(bucket.key), report.sem_tarifa) && <Copy muted>{m.custos_preco_parcial()}</Copy>}
    </View>} />
    {buckets.some((bucket) => bucket.cache_write === 0 && bucket.cache_read > 0) && <Copy muted>{m.custos_sem_cache_escrito_ajuda()}</Copy>}
    <Copy muted>{m.custos_col_entrada_ajuda()}</Copy>
    <Action label={m.custos_tarifas()} icon={ratesOpen ? 'ChevronDown' : 'ChevronRight'} selected={ratesOpen} onPress={() => setRatesOpen(!ratesOpen)} />
    {ratesOpen && buckets.map((bucket) => <View key={bucket.key} style={{ gap: SPACE[0.5] }}>
      <Copy>{bucket.key}</Copy>
      {!report.rates.some((rate) => rate.model === bucket.key) && <Copy muted>{`${m.custos_tarifa_in_out()}: — · ${m.custos_origem()}: —`}</Copy>}
      {report.rates.filter((rate) => rate.model === bucket.key).map((rate, index) => <Copy key={index} muted>{`${rate.provider} · ${m.custos_tarifa_in_out()}: ${money(rate.input)} / ${money(rate.output)} · ${m.custos_tipo_cache_escrito()}: ${money(rate.cache_write)} · ${m.custos_tipo_cache_lido()}: ${money(rate.cache_read)} · ${m.custos_origem()}: ${rate.origin}${rate.cache_estimado ? ` · ${m.custos_cache_estimado()}` : ''}`}</Copy>)}
    </View>)}
    {buckets.length > 0 && <Copy muted>{m.mobile_costs_who_hint()}</Copy>}
  </Panel>;
}
