<script lang="ts">
  import { untrack } from 'svelte';
  import * as m from '../paraglide/messages';
  import NavBar from '../components/NavBar.svelte';
  import Select from '../components/Select.svelte';
  import { listOwnServers, onServersChanged, type Server } from '../lib/auth';
  import { clienteQuery, custos, uso } from '../lib/queries';
  import {
    mergeReports, fillDayGaps, tarifasPorModelo, custoDesconhecido, precoParcial, partirOcultos,
    custoSemCacheDe, equivalenteDe, isFree, Aquecendo, mergeUso,
    type ServerResult, type MergedReport, type CostReport, type UsoBucket, type UsoReport,
  } from '@hangar/core';
  import { agruparPor, aplicar, casa, filtrar, somar, valores, type Filtro } from '../lib/cubo';
  import {
    brutos, contaInflada, serieComparada, totaisComparados, valorDe, type Metrica,
  } from '../lib/comparar';
  import { dec, tok, money, money2, type Cur } from '../lib/fmt';
  // Alias: `moeda` já é o formatador local desta tela (money com a taxa aplicada).
  import { moeda as moedaApp } from '../lib/moeda.svelte';
  import { projectLabel } from '@hangar/core';
  import type { ComboLocal, DimBucket } from '@hangar/core';

  interface Props { onBack: () => void; }
  let { onBack }: Props = $props();

  // ── Tipos de token: a quebra que existe DENTRO de todo bucket ───────────────
  // O backend manda `cost_input`/`cost_output`/`cost_cache_write`/`cost_cache_read` em CADA corte,
  // então a forma do gasto (projeto de output ≠ projeto de cache) aparece sem precisar clicar.
  type Tipo = 'input' | 'output' | 'cache_write' | 'cache_read';
  // `--chart-N` vem do app.css (bloco escuro + bloco claro), não daqui: cor de tema tem que
  // trocar junto com o tema, e hex dentro do componente fica de fora dessa troca.
  const TIPOS: { id: Tipo; label: string; slot: string }[] = [
    { id: 'input', label: m.custos_input_sem_cache(), slot: '--chart-1' },
    { id: 'output', label: m.custos_output_total(), slot: '--chart-2' },
    { id: 'cache_write', label: m.custos_tipo_cache_escrito(), slot: '--chart-3' },
    { id: 'cache_read', label: m.custos_tipo_cache_lido(), slot: '--chart-4' },
  ];
  const tokensDe = (b: DimBucket, t: Tipo) =>
    t === 'input' ? b.input : t === 'output' ? b.output : t === 'cache_write' ? b.cache_write : b.cache_read;
  const custoDe = (b: DimBucket, t: Tipo) =>
    t === 'input' ? b.cost_input : t === 'output' ? b.cost_output
      : t === 'cache_write' ? b.cost_cache_write : b.cost_cache_read;
  // Tokens que o modelo viu pela primeira vez. O cache lido fica de fora: numa conversa longa ele
  // é quase todo o volume, e somado ao resto o número do topo virava "6 Bi" com 100 Mi de trabalho.
  const freshTokens = (b: { input: number; output: number; cache_write: number }) =>
    (b.input ?? 0) + (b.cache_write ?? 0) + (b.output ?? 0);

  // ── Estado ──────────────────────────────────────────────────────────────────
  type Periodo = '1d' | '7d' | '30d' | '90d' | 'all';
  type Dim = 'provider' | 'source' | 'project' | 'model' | 'servidor';

  const PERIODOS: { id: Periodo; label: string; dias: number }[] = [
    { id: '1d', label: m.custos_periodo_1d(), dias: 1 },
    { id: '7d', label: m.custos_periodo_7d(), dias: 7 },
    { id: '30d', label: m.custos_periodo_30d(), dias: 30 },
    { id: '90d', label: m.custos_periodo_90d(), dias: 90 },
    { id: 'all', label: m.custos_periodo_tudo(), dias: 0 },
  ];
  const DIMS: Dim[] = ['provider', 'source', 'project', 'model', 'servidor'];
  const NOME_DIM: Record<Dim, string> = {
    provider: m.custos_dim_provedor(), source: m.custos_dim_fonte(), project: m.custos_dim_projeto(), model: m.custos_dim_modelo(),
    servidor: m.custos_dim_maquina(),
  };

  // ── Empilhamento do gráfico por FONTE ───────────────────────────────────────
  // Cor por fonte, não por posição na lista: com a paleta seguindo a ordem do ranking, um dia em
  // que o Codex passasse o Claude trocaria as duas cores no meio da série.
  const SLOT_FONTE: Record<string, string> = {
    claude: '--chart-1', codex: '--chart-2', pi: '--chart-3', omp: '--chart-4', kimi: '--text-secondary',
  };
  const corDaFonte = (k: string) => SLOT_FONTE[k] ?? '--chart-4';
  const SOURCE_NAMES: Record<string, string> = { claude: m.custos_claude_code(), codex: 'Codex', pi: 'Pi', omp: 'oh-my-pi', kimi: 'Kimi' };
  const sourceName = (key: string) => SOURCE_NAMES[key] ?? key;

  const vazio = (): DimBucket => ({
    key: 'totals', sessions: 0, input: 0, output: 0, cache_write: 0, cache_read: 0,
    cost: 0, cost_input: 0, cost_output: 0, cost_cache_write: 0, cost_cache_read: 0,
  });
  const relatorioVazio = (): MergedReport => ({
    partial: false, mismatched: [], failed: [],
    report: {
      totals: vazio(), by_day: [], by_provider: [], by_source: [], by_project: [], by_model: [],
      by_servidor: [], by_kind: [], rates: [], sem_tarifa: [], custo_sem_cache: 0,
      equivalente_cobrado: 0, anterior: null, combos: [], sessoes: [], cache_detalhado: true,
      applied: { period: 'all' }, usd_brl: null,
    },
  });

  let loading = $state(true);
  let pendingServers = $state(0);
  let merged = $state<MergedReport>(relatorioVazio());
  let period = $state<Periodo>('30d');
  // A escolha é do APP inteiro (lib/moeda), não desta tela: o mesmo custo aparece no painel de
  // contexto, no card do quadro e na folha de uso, e mostrar em real aqui e em dólar lá era a
  // mesma sessão com dois preços.
  const currency = $derived(moedaApp.cur);
  // Recorte do cliente, agora CRUZADO: provedor, fonte, projeto, modelo e subagente valem ao mesmo
  // tempo. Antes era uma dimensão por vez porque o servidor mandava só o total de CADA dimensão
  // (marginais) e "projeto X E fonte Codex" não era derivável do fio; agora ele manda o
  // detalhamento (`combos`), e todo recorte vira uma soma.
  let filtro = $state<Filtro>({});
  // Camadas desligadas na legenda do gráfico: fonte quando há detalhamento, tipo de token quando
  // não há. Set de string porque o que a legenda lista muda com o modo.
  let camadasOff = $state<Set<string>>(new Set());
  let ocultos = $state<Set<string>>(new Set(lerOcultos()));
  let larguraGrafico = $state(0);
  let diaSobHover = $state<number | null>(null);
  let dailyMetric = $state<Metrica>('tokens');
  const dailyValue = (value: number) => dailyMetric === 'tokens' ? tok(value) : moeda(value);

  const OCULTOS_KEY = 'cp_proj_ocultos';
  function lerOcultos(): string[] {
    try {
      const v = JSON.parse(localStorage.getItem(OCULTOS_KEY) || '[]');
      return Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [];
    } catch { return []; }
  }
  function salvarOcultos() {
    localStorage.setItem(OCULTOS_KEY, JSON.stringify([...ocultos]));
  }

  // Guarda os DESMARCADOS, não os marcados: máquina nova cadastrada depois entra por padrão.
  // Mesma regra do cp_proj_ocultos. Escolha por navegador, de propósito — a lista de servidores
  // já é do cliente (cp_servers), o backend não sabe que ela existe.
  const SERVERS_OFF_KEY = 'cp_costs_servers_off';
  function lerServidoresOff(): string[] {
    try {
      const v = JSON.parse(localStorage.getItem(SERVERS_OFF_KEY) || '[]');
      return Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [];
    } catch { return []; }
  }

  // `listServers()` lê localStorage e NÃO é reativo: a hidratação do vault chega depois do mount
  // (App.svelte mantém um contador só por causa disso, e `setServers` nem dispara o aviso). Um
  // snapshot no init deixaria os chips com a lista velha. Assinar é uma linha.
  let servidores = $state<Server[]>(listOwnServers());
  $effect(() => onServersChanged(() => { servidores = listOwnServers(); }));

  let servidoresOff = $state<Set<string>>(new Set(lerServidoresOff()));
  const marcados = $derived(servidores.filter((s) => !servidoresOff.has(s.id)));
  // Desmarcar tudo não é estado válido: um relatório vazio seria indistinguível de "sem dados no
  // período". Cai em todos.
  const servidoresAtivos = $derived(marcados.length ? marcados : servidores);
  let mostrarServidores = $state(false);

  function alternarServidor(id: string) {
    const s = new Set(servidoresOff);
    if (s.has(id)) s.delete(id); else s.add(id);
    servidoresOff = s;
    localStorage.setItem(SERVERS_OFF_KEY, JSON.stringify([...s]));
  }
  function todosServidores() {
    servidoresOff = new Set();
    localStorage.setItem(SERVERS_OFF_KEY, '[]');
  }

  function setCurrency(c: Cur) {
    moedaApp.escolher(c);
  }

  // Máquinas cuja primeira leitura do histórico ainda roda no backend (202 `Aquecendo`), com o
  // progresso que elas reportaram. Não é falha: a faixa mostra a barra e a busca repete sozinha.
  let aquecendo = $state<Record<string, { label: string; lidos: number; total: number }>>({});
  const AQUECENDO_INTERVALO_MS = 3000;
  const AQUECENDO_TENTATIVAS = 100; // ~5 min: acima disso cai no aviso de máquina sem resposta, que já tem botão
  const esperar = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

  async function buscarEsperandoAquecer(s: Server, p: Periodo, meu: number, fresco: boolean): Promise<Partial<CostReport>> {
    for (let tentativa = 0; ; tentativa++) {
      try {
        const r = await clienteQuery.fetchQuery(custos(s, p, fresco));
        const { [s.id]: _, ...resto } = aquecendo;
        aquecendo = resto;
        return r;
      } catch (e) {
        if (!(e instanceof Aquecendo) || tentativa >= AQUECENDO_TENTATIVAS || meu !== geracao) {
          const { [s.id]: _, ...resto } = aquecendo;
          aquecendo = resto;
          throw e;
        }
        aquecendo = { ...aquecendo, [s.id]: { label: s.label, lidos: e.lidos, total: e.total } };
        await esperar(AQUECENDO_INTERVALO_MS);
      }
    }
  }

  // Só o PERÍODO vai ao servidor — é o único corte que o backend aplica (`?period=`).
  let geracao = 0;
  async function load(p: Periodo, alvo: Server[], forcar = false) {
    const meu = ++geracao;
    loading = true;
    pendingServers = alvo.length;
    // "Tentar de novo" tem de furar o cache: quem clica ali está dizendo que o que está na tela
    // não serve. Sem isto o botão devolveria o mesmo dado cacheado e pareceria não fazer nada.
    if (forcar) await clienteQuery.invalidateQueries({ queryKey: ['custos'] });
    const results: ServerResult[] = [];
    await Promise.all(
      alvo.map(async (s) => {
        let result: ServerResult;
        try { result = { report: await buscarEsperandoAquecer(s, p, meu, forcar), label: s.label, id: s.id }; }
        catch { result = { report: null, label: s.label, id: s.id }; }
        if (meu !== geracao) return;
        results.push(result);
        pendingServers -= 1;
        merged = mergeReports(results, p);
        // Uma máquina lenta não segura os relatórios que já chegaram.
        if (result.report || pendingServers === 0) loading = false;
      }),
    );
    if (meu !== geracao) return; // resposta de um período que o usuário já trocou
    merged = mergeReports(results, p);
    loading = false;
  }
  // Desmarcar uma máquina recarrega: ela deixa de ser CHAMADA (não paga o timeout de 4s do
  // lib/api.ts:176) e some do aviso de parcial, que hoje lista 6 máquinas offline como se fosse
  // notícia. O `geracao` continua correto com duas dependências — é contador monotônico.
  //
  // A dependência do effect é a CHAVE de identidade, não o array: `servidoresAtivos` renasce a
  // cada onServersChanged (listServers() faz JSON.parse e devolve objetos novos mesmo sem mudança),
  // e renomear o rótulo de um servidor (renameServer/updateServer → notifyChanged) não pode
  // refazer o Promise.all das máquinas. Token entra na chave de propósito: consertar uma credencial
  // TEM que recarregar (a máquina que falhava passa a responder); trocar rótulo, não.
  const chaveAtivos = $derived(servidoresAtivos.map((s) => `${s.id}|${s.baseUrl}|${s.token}`).join('\n'));
  $effect(() => { const p = period; chaveAtivos; load(p, untrack(() => servidoresAtivos)); });

  // ── Derivados ───────────────────────────────────────────────────────────────
  const report = $derived(merged.report);
  const rate = $derived(report.usd_brl);
  // `moeda`, não `m`: o `m` do import do paraglide (mensagens) precisa do nome curto —
  // sombreá-lo com a função de moeda quebrava todas as chamadas m.chave() do componente.
  const moeda = (n: number) => money(n, currency, rate);
  const m2 = (n: number) => money2(n, currency, rate);
  const pct = (n: number, total: number) => (total > 0 ? `${dec((n / total) * 100, 1)}%` : '—');

  // Detalhamento cruzado. Vazio = servidor antigo da malha (ou período sem dado): a tela cai no
  // recorte de UMA dimensão a partir dos `by_*`, que é o que ela fazia antes desta fase.
  const base = $derived<ComboLocal[]>(report.combos ?? []);
  const temCombos = $derived(base.length > 0);

  // Em tokens o gráfico empilha por TIPO mesmo com detalhamento: a pergunta ali é "quanto foi
  // trabalho novo e quanto foi releitura", e por fonte o cache lido escondia tudo. Em custo, com
  // detalhamento, segue por fonte; sem ele, os `by_*` só sabem a quebra por tipo.
  const porTipo = $derived(!temCombos || dailyMetric === 'tokens');
  const modoCamadas = $derived(porTipo ? (dailyMetric === 'tokens' ? 'tipo-tokens' : 'tipo-custo') : 'fonte');
  // O cache lido nasce desligado em tokens: é dezenas de vezes o resto e achataria as outras
  // camadas numa linha no chão. A legenda liga de volta.
  const camadasPadrao = (modo: string) => new Set<string>(modo === 'tipo-tokens' ? ['cache_read'] : []);
  const legendaNoPadrao = $derived.by(() => {
    const p = camadasPadrao(modoCamadas);
    return camadasOff.size === p.size && [...p].every((x) => camadasOff.has(x));
  });
  // `camadasOff` guarda ids de vocabulários diferentes: fonte (claude/codex/pi) ou tipo de token
  // (input/output/…). Se o modo virar no meio da sessão, ids do vocabulário velho ficavam no Set e
  // a heurística de reset em clique (`s.size === camadas.length`) podia nunca disparar — uma
  // camada sumia do gráfico até o usuário clicar em limpar filtros. Volta ao padrão do modo novo.
  $effect(() => { camadasOff = camadasPadrao(modoCamadas); });

  const listaCrua = (d: Dim): DimBucket[] =>
    d === 'provider' ? report.by_provider : d === 'source' ? report.by_source
      : d === 'project' ? report.by_project : d === 'model' ? report.by_model
        : report.by_servidor;

  // O filtro só vale se a chave ainda existe no período carregado: trocar de 30d pra 7d pode
  // apagar o projeto selecionado, e manter o chip apontando pro vazio mostraria zero como se
  // fosse gasto zero. Checa em `base` (todos os combos), SEM cruzar com os outros filtros: cruzar
  // com o `filtro` cru deixava um valor velho de período/subagente envenenar o pick novo em
  // OUTRA dimensão (revisão 06/08 — trocar de período e escolher um provedor rejeitava o pick
  // porque ele era cruzado contra o projeto morto que ainda morava no filtro cru).
  const existe = (d: Dim, v: string) =>
    temCombos ? base.some((c) => c[d] === v) : listaCrua(d).some((b) => b.key === v);
  // Multi-seleção: cada dimensão é uma lista; só sobrevive o que ainda existe no período.
  const manter = (d: Dim): string[] | undefined => {
    const v = valores(filtro[d]).filter((x) => existe(d, x));
    return v.length ? v : undefined;
  };
  // Leitura por dimensão: a lista marcada (vazia = todos) e "está marcado?".
  const sel = (d: Dim): string[] => valores(filtroAtivo[d]);
  const marcado = (d: Dim, key: string) => sel(d).includes(key);
  // Rótulo do seletor fechado: "todos (N)", o nome do único marcado, ou "2 de N".
  const rotuloMulti = (v: string[], todos: string, total: number, nome: (k: string) => string) =>
    v.length === 0 ? todos : v.length === 1 ? nome(v[0]) : m.uso_n_de_m({ n: v.length, m: total });
  const filtroAtivo = $derived.by<Filtro>(() => ({
    provider: manter('provider'), source: manter('source'),
    project: manter('project'), model: manter('model'),
    servidor: manter('servidor'),
    // Separar subagente exige o detalhamento: os `by_*` já vêm somados com ele dentro.
    subagente: temCombos ? filtro.subagente : undefined,
  }));
  const temFiltro = $derived(Object.values(filtroAtivo).some((v) => v !== undefined));

  // ── Por área do código ──────────────────────────────────────────────────────
  // Vem do relatório de uso: tokens de cada turno divididos pelas áreas dos arquivos tocados.
  // Lá só existem projeto e modelo; provedor, fonte e máquina não recortam as áreas.
  const comoLista = (v: string | string[] | undefined) => (v === undefined ? [] : Array.isArray(v) ? v : [v]);
  let areasUso = $state<UsoBucket[] | null>(null);
  let areasErro = $state(false);
  const chaveAreas = $derived(JSON.stringify([comoLista(filtroAtivo.project), comoLista(filtroAtivo.model)]));
  async function usoEsperandoAquecer(s: Server, p: Periodo, f: { projeto: string[]; modelo: string[] }, vivo: () => boolean) {
    for (let tentativa = 0; ; tentativa++) {
      try { return await clienteQuery.fetchQuery(uso(s, p, f)); }
      catch (e) {
        if (!(e instanceof Aquecendo) || tentativa >= AQUECENDO_TENTATIVAS || !vivo()) return null;
        await esperar(AQUECENDO_INTERVALO_MS);
      }
    }
  }
  $effect(() => {
    const p = period;
    chaveAtivos; chaveAreas;
    const alvo = untrack(() => servidoresAtivos);
    const f = untrack(() => ({ projeto: comoLista(filtroAtivo.project), modelo: comoLista(filtroAtivo.model) }));
    let vivo = true;
    areasUso = null;
    areasErro = false;
    Promise.all(alvo.map((s) => usoEsperandoAquecer(s, p, f, () => vivo))).then((rs) => {
      if (!vivo) return;
      areasErro = rs.every((r) => r === null);
      areasUso = mergeUso(rs.map((r, i) => ({ report: r as Partial<UsoReport> | null, id: alvo[i].id, label: alvo[i].label })), p).report.by_area;
    });
    return () => { vivo = false; };
  });
  const areasForaDoRecorte = $derived(filtroAtivo.provider !== undefined || filtroAtivo.source !== undefined || filtroAtivo.servidor !== undefined);
  // A cor segue a área, nunca a posição: 4 cores pras áreas de código, cinza pra conversa e cinza
  // claro pro resto (docs, outros, áreas do mapa pessoal) — a tabela nomeia cada uma.
  const ORDEM_AREA = ['front', 'back', 'banco', 'infra', 'docs', 'outros', 'conversa'];
  const COR_AREA: Record<string, string> = {
    front: 'var(--chart-1)', back: 'var(--chart-2)', banco: 'var(--chart-3)', infra: 'var(--chart-4)', conversa: 'var(--text-muted)',
  };
  const NOME_AREA: Record<string, () => string> = {
    front: m.uso_area_front, back: m.uso_area_back, banco: m.uso_area_banco, infra: m.uso_area_infra,
    docs: m.uso_area_docs, outros: m.uso_area_outros, conversa: m.uso_area_conversa,
  };
  const posArea = (a: string) => { const i = ORDEM_AREA.indexOf(a); return i < 0 ? ORDEM_AREA.length : i; };
  const tokensDaArea = (b: UsoBucket) => b.input + b.output + b.cache_write + b.cache_read;
  const areas = $derived.by(() => {
    const itens = [...(areasUso ?? [])].filter((b) => tokensDaArea(b) > 0)
      .sort((a, b) => posArea(a.key) - posArea(b.key) || tokensDaArea(b) - tokensDaArea(a));
    return {
      total: itens.reduce((n, b) => n + tokensDaArea(b), 0),
      itens: itens.map((b) => ({ key: b.key, nome: NOME_AREA[b.key]?.() ?? b.key, cor: COR_AREA[b.key] ?? 'var(--border-strong)', toks: tokensDaArea(b), cost: b.cost })),
    };
  });
  const recorte = $derived(filtrar(base, filtroAtivo));

  // O que se LÊ de um corte. A chave da conta Anthropic é 'anthropic:<uuid>' — identidade que não
  // colide entre servidores da malha, mas ilegível na tela: a linha de topo do "Por provedor",
  // com 87% do gasto, aparecia como o uuid cru. O backend manda o e-mail no `label` dos `by_*`;
  // o detalhamento manda só a chave, então o rótulo se busca neste mapa.
  const rotulos = $derived(new Map(
    report.by_provider.filter((b) => b.label).map((b) => [b.key, b.label as string])));
  function providerName(key: string, label?: string | null): string {
    const name = label || rotulos.get(key) || key;
    const cli = key.startsWith('anthropic:') ? sourceName('claude')
      : key.startsWith('codex:') ? sourceName('codex') : '';
    return cli && !name.startsWith(`${cli} · `) ? `${cli} · ${name}` : name;
  }
  const rot = (b: DimBucket) => providerName(b.key, b.label);
  // Nome legível de uma chave no rótulo do recorte: provedor usa o e-mail (rotulos), projeto o
  // basename — o caminho cru de 80 chars no texto do recorte não é "nome amigável" de nada.
  // Prefere o rótulo VIVO de `servidores`: o load é chaveado por id|baseUrl|token (rename não
  // refaz o fetch), então o label snapshot do by_servidor ficaria velho até o próximo reload. O
  // by_servidor é o fallback pro caso da máquina que não respondeu e por isso não virou bucket.
  const nomeServidor = (id: string) =>
    servidores.find((s) => s.id === id)?.label
    ?? report.by_servidor.find((b) => b.key === id)?.label ?? id;

  const nomeDa = (d: Dim, key: string) =>
    d === 'provider' ? providerName(key)
      : d === 'project' ? projectLabel(key)
        : d === 'servidor' ? nomeServidor(key) : d === 'source' ? sourceName(key) : key;

  // A lista de UMA dimensão é o RECORTE COMPLETO, incluindo o filtro da própria dimensão:
  // com o modelo X selecionado, a tabela "Por modelo" mostra só o X — decidido 2026-08-06, o
  // desenho antigo (nunca o próprio filtro) mostrava todos os modelos com custos do período
  // inteiro, e a tela parecia ignorar o filtro. Quem usa é o PAINEL da dimensão.
  const listaDa = (d: Dim): DimBucket[] =>
    temCombos ? agruparPor(filtrar(base, filtroAtivo), d) : listaCrua(d);

  // O que cada SELETOR lista: cruzado com os OUTROS filtros, nunca com o próprio. Se o seletor
  // também filtasse a si mesmo, ao escolher um valor ele encolheria pra 1 opção e não haveria
  // como trocar de modelo/projeto sem "limpar filtros" — o filtro funciona, a navegação é que
  // quebrava (medido na revisão de 06/08). O valor selecionado continua na lista, porque o filtro
  // da própria dimensão não é aplicado ao listá-la.
  const opcoesDa = (d: Dim): DimBucket[] => {
    if (!temCombos) return listaCrua(d);
    const cruzado = agruparPor(filtrar(base, { ...filtroAtivo, [d]: undefined }), d);
    // Valor selecionado que NÃO sobrevive ao cruzamento (subagente/prazo mudou e o valor só
    // existia no outro modo): anexa um balde zerado pra o `<select value=...>` nunca ficar em
    // branco — o recorte vazio é sinalizado como "sem dados" no KPI, não como estado sumindo da
    // UI. Nunca afeta os painéis (eles usam `listaDa`, não `opcoesDa`).
    for (const s of sel(d)) {
      if (!cruzado.some((b) => b.key === s) && base.some((c) => c[d] === s)) {
        cruzado.push({ ...vazio(), key: s });
      }
    }
    return cruzado;
  };
  const opcoesProvedor = $derived(opcoesDa('provider'));
  const opcoesFonte = $derived(opcoesDa('source'));
  const opcoesProjeto = $derived(opcoesDa('project'));
  const opcoesModelo = $derived(opcoesDa('model'));
  // Do by_servidor, não do cruzamento: máquina que respondeu SEM detalhamento (versão antiga)
  // não tem combo nenhum e sumiria da lista — ficando impossível de filtrar.
  const opcoesServidor = $derived(report.by_servidor);

  // Os números do topo saem do CRUZAMENTO. Sem detalhamento sai do balde de UMA dimensão nos
  // `by_*`, exatamente como a tela fazia antes — e o `aplicar` garante que ali só existe uma
  // dimensão no filtro, senão este `find` descartaria a segunda em silêncio, com o rótulo do
  // recorte ainda anunciando as duas.
  const foco = $derived.by(() => {
    if (temCombos) return somar(recorte);
    const d = DIMS.find((x) => sel(x).length);
    if (!d) return report.totals;
    return listaCrua(d).find((b) => b.key === sel(d)[0]) ?? report.totals;
  });

  // O recorte também se lê pelo rótulo: com um provedor de conta selecionado, o aviso dizia
  // "Recorte: provedor anthropic:758a9521-…". Vários valores saem separados por vírgula.
  const descricaoFiltro = $derived([
    ...DIMS.filter((d) => sel(d).length)
      .map((d) => `${NOME_DIM[d]} ${sel(d).map((k) => nomeDa(d, k)).join(', ')}`),
    ...(filtroAtivo.subagente === undefined
      ? [] : [filtroAtivo.subagente ? m.custos_so_subagente() : m.custos_so_conversa()]),
  ].join(' · '));

  // As duas escritas passam pelo `aplicar`, que é quem sabe se o recorte pode CRUZAR: sem
  // detalhamento ele volta a ser de uma dimensão só, senão o rótulo diria "provedor X · projeto Y"
  // enquanto `foco` (que só acha um balde nos `by_*`) mostraria o número de X sozinho.
  // Clique numa linha/aba ALTERNA a chave dentro da lista da dimensão (marca ou desmarca).
  function alternar(dim: Dim, key: string) {
    const atual = valores(filtro[dim]);
    filtro = aplicar(filtro, dim, atual.includes(key) ? atual.filter((k) => k !== key) : [...atual, key], temCombos);
  }
  function setFiltro(dim: Dim, valor: string[]) {
    filtro = aplicar(filtro, dim, valor, temCombos);
  }
  function limpar() {
    filtro = {};
    camadasOff = camadasPadrao(modoCamadas);
  }

  // `sessions` é +1 por LINHA de transcript (backend/app/costs.py:_somar), e desde a fase 2 cada
  // Task disparada é uma linha própria — a palavra tem que seguir os TRÊS estados do filtro de
  // subagente, não só "exclui ou não": "só subagente" filtra pra SÓ linha de Task (`filtrar` em
  // cubo.ts), e "sessões e subagentes" ali afirmaria conversa que não está na conta. Sem
  // detalhamento (servidor antigo) não existe o filtro, e a soma é sempre mistura.
  // Com o filtro em "tudo" os dois lados saem SEPARADOS (`N sessões · M subagentes`) em vez da
  // soma de antes: um Task dispara dezenas de linhas de subagente, e somadas à conversa a
  // palavra "sessões" contava um número que ninguém abriu.
  const sess = (b: { sessions: number; subagentes?: number }) => {
    const n = b.sessions;
    const um = n === 1;
    if (temCombos && filtroAtivo.subagente === false) return `${n} ${um ? m.sessao_singular() : m.lista_sessoes_plural()}`;
    if (temCombos && filtroAtivo.subagente === true) return `${n} ${um ? m.custos_subagente() : m.custos_subagentes()}`;
    const sub = b.subagentes ?? 0;
    if (temCombos && sub > 0) {
      const conversa = n - sub;
      return `${conversa} ${conversa === 1 ? m.sessao_singular() : m.lista_sessoes_plural()}`
        + ` · ${sub} ${sub === 1 ? m.custos_subagente() : m.custos_subagentes()}`;
    }
    return `${n} ${um ? m.custos_sessao_ou_subagente() : m.custos_sessoes_e_subagentes()}`;
  };

  const diasDoPeriodo = $derived(
    PERIODOS.find((p) => p.id === period)!.dias || report.by_day.length || 1,
  );

  // Delta vs. a janela anterior — só sem recorte: `anterior` é o total da malha, e compará-lo
  // com o custo de UM projeto daria uma queda inventada.
  const delta = $derived.by(() => {
    if (temFiltro || !report.anterior || report.anterior.cost <= 0) return '';
    const d = ((report.totals.cost - report.anterior.cost) / report.anterior.cost) * 100;
    if (Math.abs(d) < 1) return m.custos_delta_igual();
    const rot = PERIODOS.find((p) => p.id === period)!.label;
    // Gastar mais não é "bom" nem "ruim" — é um fato. Sem verde/vermelho, que aqui seria
    // julgamento e não informação.
    return `${d > 0 ? '▲' : '▼'} ${m.custos_delta_vs({ n: dec(Math.abs(d), 0), rot })}`;
  });

  // ── Série do gráfico ────────────────────────────────────────────────────────
  // Custo com detalhamento: cada dia empilhado por FONTE — o cruzamento dia × fonte, que os
  // `by_*` não carregavam. Tokens, ou sem detalhamento: por tipo de token (ver `porTipo`).
  const camadas = $derived(
    porTipo
      ? TIPOS.map((t) => ({ id: t.id as string, label: t.label, slot: t.slot }))
      : agruparPor(recorte, 'source')
          .map((b) => ({ id: b.key, label: sourceName(b.key), slot: corDaFonte(b.key) })),
  );
  const porTipoDoDia = (b: DimBucket) =>
    new Map<string, number>(TIPOS.map((t) => [t.id as string, dailyMetric === 'tokens' ? tokensDe(b, t.id) : custoDe(b, t.id)]));
  const camadasVisiveis = $derived(camadas.filter((c) => !camadasOff.has(c.id)));

  interface DiaSerie { key: string; bucket: DimBucket; custos: Map<string, number> }
  // `fillDayGaps` devolve os buckets originais nos dias com registro e um zero magro nos buracos.
  // Recupero o dia completo pelo mapa: dia sem sessão é dia de gasto ZERO, não dia inexistente —
  // sem isso um fim de semana parado some e o eixo mente sobre o ritmo.
  const serie = $derived.by<DiaSerie[]>(() => {
    let dias: DiaSerie[];
    if (temCombos) {
      const porDia = new Map<string, ComboLocal[]>();
      for (const c of recorte) {
        const l = porDia.get(c.dia);
        if (l) l.push(c); else porDia.set(c.dia, [c]);
      }
      dias = [...porDia].map(([key, linhas]) => {
        const bucket = { ...somar(linhas), key };
        return {
          key, bucket,
          custos: porTipo ? porTipoDoDia(bucket)
            : new Map(agruparPor(linhas, 'source').map((b) => [b.key, valorDe(b, dailyMetric)])),
        };
      }).sort((a, b) => b.key.localeCompare(a.key));
    } else {
      dias = report.by_day.map((b) => ({ key: b.key, bucket: b, custos: porTipoDoDia(b) }));
    }
    const mapa = new Map(dias.map((d) => [d.key, d]));
    const zeroDia = (key: string): DiaSerie =>
      ({ key, bucket: { ...vazio(), key }, custos: new Map() });
    return fillDayGaps(dias.map((d) => d.bucket))
      .map((b) => mapa.get(b.key) ?? zeroDia(b.key))
      .reverse(); // os dias vêm desc; o eixo do tempo anda pra frente
  });
  const rotuloDia = (k: string) => `${k.slice(8)}/${k.slice(5, 7)}`;

  // Largura MEDIDA do contêiner, nunca um viewBox esticado: com preserveAspectRatio="none" o
  // texto encolhe junto com a escala e no celular os rótulos do eixo viram borrão de 3px.
  // `bind:clientWidth` já é um ResizeObserver — redesenha sozinho quando a janela muda.
  const grafico = $derived.by(() => {
    const dias = serie;
    const W = Math.max(280, larguraGrafico || 640);
    const H = 220, padB = 22, padT = 8;
    const padL = W < 480 ? 46 : 56;
    const colunas = dias.map((d) => {
      let acc = 0;
      const segs = camadasVisiveis.map((cam) => {
        const c = d.custos.get(cam.id) ?? 0;
        const seg = { slot: cam.slot, label: cam.label, base: acc, cost: c };
        acc += c;
        return seg;
      }).filter((s) => s.cost > 0);
      return { dia: d, segs, total: acc };
    });
    // `Math.max(0, …) || 1`, não `Math.max(1, …)`: o piso em US$ 1 achatava dias de centavos
    // contra uma régua de 1 dólar (uma coluna de 3px pra US$ 0,04). O `|| 1` só salva o caso
    // degenerado de tudo zerado, onde a divisão por `topo` daria NaN.
    const max = Math.max(0, ...colunas.map((c) => c.total)) || 1;
    const nice = Math.pow(10, Math.floor(Math.log10(max)));
    const passo = max / nice > 5 ? nice * 2 : max / nice > 2 ? nice : nice / 2;
    const topo = Math.ceil(max / passo) * passo;
    const plotH = H - padB - padT, plotW = W - padL;
    const bw = Math.max(2, Math.min(26, plotW / Math.max(1, dias.length) - 2));
    const x = (i: number) => padL + (i + 0.5) * (plotW / Math.max(1, dias.length)) - bw / 2;
    const y = (v: number) => padT + plotH - (v / topo) * plotH;
    const linhas: number[] = [];
    if (passo > 0) for (let g = 0; g <= topo + 1e-9; g += passo) linhas.push(g);
    // rótulos do eixo: quantos CABEM (≈52px cada), não um número fixo
    const cada = Math.ceil(dias.length / Math.max(3, Math.floor(plotW / 52)));
    return {
      W, H, padL, padT, plotH, plotW, bw, topo, linhas, cada, colunas,
      barras: colunas.map((c, i) => ({
        ...c,
        x: x(i),
        segs: c.segs.map((s) => ({
          ...s,
          y: y(s.base + s.cost),
          h: Math.max(1, y(s.base) - y(s.base + s.cost) - 2), // 2px de respiro entre fatias
        })),
      })),
      yDe: y,
      xDe: x,
    };
  });

  // ── Painéis ─────────────────────────────────────────────────────────────────
  // Cada ranking é a SUA dimensão cruzada com os outros filtros — clicar num projeto reescreve o
  // "Por fonte" com as fontes daquele projeto, que é a pergunta que a fase 1 não respondia.
  const provedores = $derived(listaDa('provider'));
  const fontes = $derived(listaDa('source'));
  const projetos = $derived(listaDa('project'));
  const modelos = $derived(listaDa('model'));

  // Sessões mais caras: o servidor já manda cada uma somada (subagentes dentro), então o recorte é
  // só "o campo dela está na lista marcada". O filtro de subagente não se aplica — a sessão já
  // carrega os dois lados juntos.
  const sessoesRecorte = $derived(report.sessoes.filter((s) =>
    casa(filtroAtivo.provider, s.provider) && casa(filtroAtivo.source, s.source)
    && casa(filtroAtivo.project, s.project) && casa(filtroAtivo.model, s.model)
    && casa(filtroAtivo.servidor, s.servidor)));
  let maisSessoes = $state(false);
  const sessoesVisiveis = $derived(sessoesRecorte.slice(0, maisSessoes ? 30 : 10));
  const diasDaSessao = (inicio: string, fim: string) =>
    inicio === fim ? rotuloDia(inicio) : `${rotuloDia(inicio)}–${rotuloDia(fim)}`;
  // Mesma regra do `custoDesconhecido`: volume com custo zero é "sem tarifa", não "de graça".
  const custoSessao = (s: Parameters<typeof custoDesconhecido>[0] & { model: string }) =>
    custoDesconhecido(s) && !isFree(s.model) ? '—' : m2(s.cost);

  const fatias = $derived(
    TIPOS.map((t) => ({ ...t, cost: custoDe(foco, t.id), toks: tokensDe(foco, t.id) })),
  );

  // Quanto do recorte veio de subagente — o gasto que ficava misturado com a conversa até esta
  // fase. Só faz sentido com o filtro de subagente em "tudo": ativo, o recorte JÁ é um dos lados.
  const custoSubagente = $derived(
    temCombos && filtroAtivo.subagente === undefined
      ? somar(filtrar(recorte, { subagente: true })).cost : 0);

  // Partição + régua em lib/costs.ts, com teste: a garantia é "esconder não muda total nenhum".
  const partido = $derived(partirOcultos(projetos, ocultos));
  let allProjects = $state(false);
  const shownProjects = $derived(allProjects ? partido.visiveis : partido.visiveis.slice(0, 12));
  const projetosOcultos = $derived(partido.escondidos);
  const picoProjeto = $derived(partido.pico);

  // Pico pelo MAIOR da lista, não pelo primeiro item: presumir que a lista já veio ordenada
  // acopla a barra a uma garantia que mora noutro arquivo (`ordenar`, em lib/costs.ts).
  const picoProvedor = $derived(Math.max(1, ...provedores.map((b) => b.cost)));
  const picoFonte = $derived(Math.max(1, ...fontes.map((b) => b.cost)));
  const picoModelo = $derived(Math.max(1, ...modelos.map((b) => b.cost)));
  // Pico pelo by_servidor do período inteiro, não pelo cruzamento: o painel "Por máquina" é o
  // único que não acompanha o recorte (a máquina sem detalhamento não tem combo pra cruzar).
  const picoServidor = $derived(Math.max(1, ...report.by_servidor.map((b) => b.cost)));
  // "% conta" da tabela por modelo é dentro do RECORTE, não da malha inteira: com um projeto
  // escolhido, as linhas já são só daquele projeto, e dividir pelo total global daria percentuais
  // que nunca somam 100 sem nada dizer a respeito.
  const totalModelos = $derived(modelos.reduce((t, b) => t + b.cost, 0));

  // `has` = existe preço; `get` = qual preço (null com mais de um provedor). Ver tarifasPorModelo.
  const tarifas = $derived(tarifasPorModelo(report.rates));

  // Os dois escalares do servidor (custo_sem_cache/equivalente_cobrado) valem só pro total do
  // período. Com recorte o cliente recalcula com as tarifas que viajam nos `rates` (mesma
  // aritmética do costs.py); sem detalhamento (servidor antigo) não existe recorte e os valores
  // do período inteiro continuam valendo — a ressalva do painel explica.
  const semCache = $derived(
    temCombos && temFiltro ? custoSemCacheDe(recorte, tarifas) : report.custo_sem_cache);
  const equivalenteRecorte = $derived(
    temCombos && temFiltro ? equivalenteDe(recorte, tarifas) : report.equivalente_cobrado);
  // `fonteCache` é o alvo do par "pago de verdade × se nada fosse cache": com detalhamento o
  // recorte, sem ele os totais do período (o escalar do servidor é global — comparar recorte
  // com período inteiro daria uma "economia" sem sentido, apontado na revisão).
  const fonteCache = $derived(temCombos ? foco : report.totals);
  const economia = $derived(semCache - fonteCache.cost);
  const taxaCache = $derived(brutos(fonteCache) > 0 ? fonteCache.cache_read / brutos(fonteCache) : 0);
  // Recorte sem tarifa: o `cost` que vem do servidor é 0 porque ele pulou a conta, não porque foi
  // de graça. Todo número em dinheiro deste recorte vira traço. A pergunta é feita ao BALDE, não
  // à dimensão: perguntar "é um modelo?" deixava passar o provedor, a fonte e o projeto cujos
  // modelos sejam todos desconhecidos — mesma mentira, um eixo acima.
  // Recorte inteiramente de modelo grátis (`:free`/`-free`): o custo zero NÃO é "não sei o
  // preço" — é grátis de verdade. O traço do "sem tarifa" só vale quando há volume sem preço
  // conhecido; no recorte grátis o número certo é US$ 0,00. `tudoGratis` sai dos combos, não do
  // balde, porque o balde agregado não guarda os ids dos modelos.
  const tudoGratis = $derived(
    temCombos && foco.cost === 0 && brutos(foco) > 0 && recorte.every((c) => isFree(c.model) || !custoDesconhecido(c)));
  const semTarifa = $derived(custoDesconhecido(foco) && !tudoGratis);
  // Recorte VAZIO com filtro ativo (os filtros não têm sobreposição, ex: projeto só-subagente com
  // "só conversa" ligado): o balde zerado não é custo zero — é "não há dados". O KPI mostra traço
  // em vez de US$ 0,00, que leria como gasto real.
  const recorteVazio = $derived(temCombos && temFiltro && recorte.length === 0);
  // Rodapé: os grátis saem da lista de "sem tarifa conhecida" — o rótulo ali contradiz o "grátis"
  // da linha do modelo. Cada grupo ganha a própria frase.
  const semTarifaFooter = $derived(report.sem_tarifa.filter((m) => !isFree(m)));
  const unknownInSelection = $derived(semTarifaFooter.filter((model) =>
    !temCombos || recorte.some((row) => row.model === model)));
  const freeFooter = $derived(report.sem_tarifa.filter((m) => isFree(m)));
  const mFoco = (n: number) => (semTarifa || recorteVazio ? '—' : moeda(n));
  const m2Foco = (n: number) => (semTarifa || recorteVazio ? '—' : m2(n));
  // Par do painel de cache: com detalhamento o recorte, sem ele os totais do período — o traço
  // segue o MESMO alvo do par (sem detalhamento + filtro, o painel continua período inteiro).
  const semTarifaCache = $derived(
    temCombos ? (semTarifa || recorteVazio) : custoDesconhecido(report.totals));
  const mPainel = (n: number) => (semTarifaCache ? '—' : moeda(n));
  const m2Painel = (n: number) => (semTarifaCache ? '—' : m2(n));

  // Ressalva dos painéis que NÃO obedecem ao recorte. Com detalhamento eles obedecem, e a ressalva
  // some — ela só sobra pro servidor da malha em versão antiga, onde de fato só existe o total de
  // cada dimensão. Sem ela ali, "Gasto por dia" com recorte ativo se lê como "gasto por dia DO
  // recorte": o número está certo e o rótulo engana.
  const RESSALVA = $derived(temCombos ? ''
    : ' ' + m.custos_ressalva_periodo_inteiro());
  // Sem detalhamento o painel de cache segue no período inteiro — `custo_sem_cache` é escalar do
  // servidor e não existe o cruzamento pra recalcular —, então a ressalva dele é a própria. Com
  // detalhamento o recorte recalcula e ela some. (Espaço na string: Svelte come o espaço que fica
  // colado no `{#if}`, e "cache.Sempre" saía grudado.)
  const RESSALVA_CACHE = ' ' + m.custos_ressalva_cache();

  const vazioNoPeriodo = $derived(!loading && report.totals.sessions === 0);

  // ── Comparar ────────────────────────────────────────────────────────────────
  // Sem persistência de propósito: é ferramenta de exploração, e guardar "entidade marcada" no
  // localStorage traria pra dentro dele o problema de a entidade não existir mais no período.
  const MAX_COMPARAR = 4;   // são 4 slots de cor no app.css (--chart-1..4)
  let dimComp = $state<Dim>('provider');
  let metrica = $state<Metrica>('tokens');
  let marcadas = $state<string[]>([]);

  // Semanal nos períodos longos: 90 pontos diários no celular viram ruído, e "tokens por semana"
  // é a pergunta que motivou o painel.
  const semanal = $derived(period === '90d' || period === 'all');

  // Candidatas: o recorte ativo nas OUTRAS dimensões, nunca na própria — mesma regra do
  // `opcoesDa` (:199). Sem isto, escolher um provedor no topo deixaria a comparação de
  // provedores com uma entidade só.
  const baseComp = $derived(filtrar(base, { ...filtroAtivo, [dimComp]: undefined }));
  const todasComp = $derived(temCombos ? agruparPor(baseComp, dimComp) : listaCrua(dimComp));
  // Top 8 por custo MAIS as já marcadas: projeto tem 133 valores, e uma marcada fora do top 8
  // sumiria do chip enquanto continuava contando no cartão. O resto entra pelo "adicionar…".
  const candidatas = $derived.by(() => {
    const top = todasComp.slice(0, 8);
    return [...top, ...todasComp.filter((b) => marcadas.includes(b.key) && !top.includes(b))];
  });
  const restantes = $derived(todasComp.filter((b) => !candidatas.includes(b)));

  // Sem detalhamento (alguma máquina em versão antiga): dá pra mostrar os cartões a partir dos
  // totais marginais dos `by_*`, mas não existe série no tempo — o cruzamento dia × dimensão é
  // justamente o que os `by_*` perderam ao somar.
  const cartoes = $derived(
    temCombos
      ? totaisComparados(baseComp, dimComp, marcadas)
      : marcadas.map((k) => listaCrua(dimComp).find((b) => b.key === k)
                            ?? { ...vazio(), key: k }));
  // No custo, entidade sem tarifa não tem o que desenhar: linha em 0 mentiria ("não gastou" vs
  // "não tem tarifa pra saber") — some da série, o cartão continua com '—'. Em tokens vale tudo.
  const chavesComSerie = $derived(
    metrica === 'custo'
      ? marcadas.filter((k) => {
          const b = cartoes.find((x) => x.key === k);
          return b ? !custoDesconhecido(b) : true;
        })
      : marcadas);
  const pontos = $derived(
    temCombos ? serieComparada(baseComp, dimComp, chavesComSerie, metrica, semanal) : []);
  const totalComparado = $derived(cartoes.reduce((s, b) => s + valorDe(b, metrica), 0));
  const corDe = (i: number) => `--chart-${i + 1}`;
  // Custo desconhecido mostra traço, não "US$ 0,00" — a mesma regra dos rankings: o zero afirma
  // "não gastou nada" quando a verdade é "não tem tarifa pra saber".
  const valorFmt = (b: DimBucket) =>
    metrica === 'custo' ? (custoDesconhecido(b) ? '—' : m2(b.cost)) : tok(brutos(b));
  const rotuloMetrica = (v: number) => (metrica === 'custo' ? moeda(v) : tok(v));

  // Modelos sem tarifa que estão sendo cobrados da conta Anthropic — o furo de atribuição que
  // faria a comparação entre contas mentir. Só interessa quando se compara PROVEDOR.
  const inflando = $derived(
    dimComp === 'provider' ? contaInflada(baseComp, report.sem_tarifa) : []);

  function alternarComparada(k: string) {
    if (marcadas.includes(k)) marcadas = marcadas.filter((x) => x !== k);
    else if (marcadas.length < MAX_COMPARAR) marcadas = [...marcadas, k];
  }
  // Trocar de dimensão zera a marcação: chave de provedor não existe na lista de fontes, e as
  // marcações velhas ficariam invisíveis segurando os slots de cor.
  function setDimComp(d: Dim) { dimComp = d; marcadas = []; }

  // Linha de leitura: a menor contra a maior, que é a comparação que se faz em voz alta.
  const leitura = $derived.by(() => {
    // No custo, entidade sem tarifa não entra na frase — "US$ 0,00 — 0,0%" afirmaria gasto zero
    // onde não há tarifa pra saber.
    const legiveis = metrica === 'custo' ? cartoes.filter((b) => !custoDesconhecido(b)) : cartoes;
    if (legiveis.length < 2) return '';
    const ord = [...legiveis].sort((a, b) => valorDe(b, metrica) - valorDe(a, metrica));
    const maior = ord[0], menor = ord[ord.length - 1];
    const vMaior = valorDe(maior, metrica), vMenor = valorDe(menor, metrica);
    if (vMaior <= 0) return '';
    const nm = (b: DimBucket) => nomeDa(dimComp, b.key);
    return m.custos_leitura({ menor: nm(menor), vMenor: rotuloMetrica(vMenor), pct: pct(vMenor, vMaior), maior: nm(maior), vMaior: rotuloMetrica(vMaior) });
  });

  // Geometria do gráfico de linhas — barras empilhadas não servem aqui: o ponto é comparar
  // séries, não somá-las.
  const grafComp = $derived.by(() => {
    const W = Math.max(280, larguraGrafico || 640);
    const H = 180, padT = 8, padB = 22;
    const padL = W < 480 ? 46 : 56;
    const plotH = H - padT - padB;
    const teto = Math.max(1, ...pontos.flatMap((p) => p.valores));
    const passo = pontos.length > 1 ? (W - padL - 8) / (pontos.length - 1) : 0;
    // Com um ponto só, a linha ficaria centrada — e um `path` de um ponto não desenha nada
    // (por isso os círculos no markup).
    const x = (i: number) => (pontos.length > 1 ? padL + i * passo : (padL + W - 8) / 2);
    const y = (v: number) => padT + plotH - (v / teto) * plotH;
    // Iterar `chavesComSerie`, não `marcadas`: a série exclui entidade de custo desconhecido, e
    // `valores[si]` casa com a posição dela no array de pontos. A cor usa a posição na lista ORIGINAL
    // (marcadas), pra o swatch do cartão continuar casando com a linha da mesma entidade.
    const indMarcada = new Map(marcadas.map((k, s) => [k, s]));
    const linhas = chavesComSerie.map((k, si) => ({
      chave: k, slot: corDe(indMarcada.get(k) ?? si),
      pts: pontos.map((p, i) => ({ cx: x(i), cy: y(p.valores[si] ?? 0) })),
      d: pontos.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(p.valores[si] ?? 0).toFixed(1)}`).join(' '),
    }));
    return { W, H, padL, padT, plotH, teto, x, yDe: y, linhas };
  });
</script>

<NavBar title={m.nav_custos()} showBack={true} onBack={onBack} />

<div class="costs">
 <div class="inner">
  <div class="page-intro">
    <div>
      <h1>{m.custos_consumo_estimativa()}</h1>
      <p>{m.custos_aviso_estimativa()}</p>
      <a class="link-uso" href="#/uso">{m.custos_ir_uso()}</a>
    </div>
    <button class="clear" disabled={loading || pendingServers > 0} onclick={() => load(period, servidoresAtivos, true)}>{m.custos_atualizar()}</button>
  </div>
  <div class="period-toolbar">
    <span class="seg" role="group" aria-label={m.custos_periodo()}>
      {#each PERIODOS as p (p.id)}
        <button aria-pressed={period === p.id} onclick={() => (period = p.id)}>{p.label}</button>
      {/each}
    </span>
    <span class="seg" role="group" aria-label={m.custos_moeda()}>
      <button aria-pressed={currency === 'USD'} onclick={() => setCurrency('USD')}>US$</button>
      <button aria-pressed={currency === 'BRL'} onclick={() => setCurrency('BRL')}
        disabled={!rate} title={rate ? undefined : m.custos_cotacao_indisponivel()}>R$</button>
    </span>
  </div>
  <details class="filter-details" open={window.matchMedia('(min-width: 820px)').matches}>
    <summary>{m.custos_filtros()}</summary>
    <div class="filtros">
    <span class="fgroup">
      <span class="flabel" id="lbl-prov">{m.custos_dim_provedor()}</span>
      <Select ariaLabel={m.custos_dim_provedor()} value="" onchange={() => {}} values={sel('provider')} onchangeMulti={(v) => setFiltro('provider', v)}
        rotuloMulti={(v) => rotuloMulti(v, m.custos_todos_n({ n: opcoesProvedor.length }), opcoesProvedor.length, (k) => providerName(k))}
        opcoes={[{ value: '', label: m.custos_todos_n({ n: opcoesProvedor.length }) },
                 ...opcoesProvedor.map((b) => ({ value: b.key, label: rot(b), hint: custoDesconhecido(b) ? '—' : moeda(b.cost) }))]}
        />
    </span>

    <span class="fgroup">
      <span class="flabel" id="lbl-fonte">{m.custos_dim_fonte()}</span>
      <Select ariaLabel={m.custos_dim_fonte()} value="" onchange={() => {}} values={sel('source')} onchangeMulti={(v) => setFiltro('source', v)}
        rotuloMulti={(v) => rotuloMulti(v, m.custos_todas_n({ n: opcoesFonte.length }), opcoesFonte.length, sourceName)}
        opcoes={[{ value: '', label: m.custos_todas_n({ n: opcoesFonte.length }) },
                 ...opcoesFonte.map((b) => ({ value: b.key, label: sourceName(b.key), hint: custoDesconhecido(b) ? '—' : moeda(b.cost) }))]}
        />
    </span>

    <span class="fgroup">
      <span class="flabel" id="lbl-proj">{m.custos_dim_projeto()}</span>
      <!-- title: dois projetos com o mesmo basename (raro, mas possível) ficam distinguíveis por
           hover; no celular não há hover, então o painel e o chip mostram o basename e o estado
           sempre usa a chave cheia. O filtro por digitação da lista também busca na chave. -->
      <Select ariaLabel={m.custos_dim_projeto()} value="" onchange={() => {}} values={sel('project')} onchangeMulti={(v) => setFiltro('project', v)}
        rotuloMulti={(v) => rotuloMulti(v, m.custos_todos_n({ n: opcoesProjeto.length }), opcoesProjeto.length, projectLabel)}
        opcoes={[{ value: '', label: m.custos_todos_n({ n: opcoesProjeto.length }) },
                 ...opcoesProjeto.map((b) => ({ value: b.key, label: projectLabel(b.key), title: b.key,
                                                hint: custoDesconhecido(b) ? '—' : moeda(b.cost) }))]}
        />
    </span>

    <span class="fgroup">
      <span class="flabel" id="lbl-mod">{m.custos_dim_modelo()}</span>
      <!-- Mesma regra da tabela: modelo sem tarifa não vale "US$ 0,00" nem aqui. -->
      <Select ariaLabel={m.custos_dim_modelo()} value="" onchange={() => {}} values={sel('model')} onchangeMulti={(v) => setFiltro('model', v)}
        rotuloMulti={(v) => rotuloMulti(v, m.custos_todos_n({ n: opcoesModelo.length }), opcoesModelo.length, (k) => k)}
        opcoes={[{ value: '', label: m.custos_todos_n({ n: opcoesModelo.length }) },
                 ...opcoesModelo.map((b) => ({ value: b.key, label: b.key,
                   hint: !custoDesconhecido(b) || tarifas.has(b.key) ? moeda(b.cost) : isFree(b.key) ? m.custos_gratis() : m.custos_sem_tarifa() }))]}
        />
    </span>

    <!-- Só com malha: com uma máquina só, "quais máquinas" não é escolha. -->
    {#if servidores.length > 1}
      <span class="fgroup">
        <span class="flabel">{m.custos_dim_maquina()}</span>
        <Select ariaLabel={m.custos_dim_maquina()} value="" onchange={() => {}} values={sel('servidor')} onchangeMulti={(v) => setFiltro('servidor', v)}
          rotuloMulti={(v) => rotuloMulti(v, m.custos_todas_n({ n: opcoesServidor.length }), opcoesServidor.length, nomeServidor)}
          opcoes={[{ value: '', label: m.custos_todas_n({ n: opcoesServidor.length }) },
                   ...opcoesServidor.map((b) => ({ value: b.key, label: nomeServidor(b.key),
                     hint: custoDesconhecido(b) ? '—' : moeda(b.cost) }))]}
          />
      </span>
    {/if}

    <!-- Só com malha: com uma máquina só, escolher QUAIS entram no relatório não é escolha. -->
    {#if servidores.length > 1}
      <span class="fgroup">
        <span class="flabel">{m.custos_servidores()}</span>
        <button class="chip" aria-expanded={mostrarServidores}
          onclick={() => (mostrarServidores = !mostrarServidores)}>
          {m.custos_de_servidores({ n: servidoresAtivos.length, m: servidores.length })}
        </button>
      </span>
    {/if}

    <!-- Subagente é a única dimensão que não é uma lista: é um recorte de três estados. Só existe
         com detalhamento — os `by_*` já vêm somados com o subagente dentro. -->
    {#if temCombos}
      <span class="fgroup">
        <span class="flabel">{m.custos_subagente()}</span>
        <span class="seg" role="group" aria-label={m.custos_subagente()}>
          <button aria-pressed={filtroAtivo.subagente === undefined}
            onclick={() => (filtro = { ...filtro, subagente: undefined })}>{m.custos_tudo()}</button>
          <button aria-pressed={filtroAtivo.subagente === false}
            onclick={() => (filtro = { ...filtro, subagente: false })}>{m.custos_so_conversa()}</button>
          <button aria-pressed={filtroAtivo.subagente === true}
            onclick={() => (filtro = { ...filtro, subagente: true })}>{m.custos_so_subagente()}</button>
        </span>
      </span>
    {/if}

    <button class="clear" disabled={!temFiltro && legendaNoPadrao} onclick={limpar}>{m.custos_limpar_filtros()}</button>
    </div>
  </details>

  {#if mostrarServidores && servidores.length > 1}
    <div class="chips" role="group" aria-label={m.custos_servidores_relatorio()}>
      {#each servidores as s (s.id)}
        <!-- A última marcada não desmarca: desmarcar TUDO é estado inválido (cai de volta em
             'todas'), e a tela não pode dizer "todos" com os 8 chips apagados. -->
        <button class="chip" aria-pressed={!servidoresOff.has(s.id)}
          disabled={marcados.length === 1 && !servidoresOff.has(s.id)}
          onclick={() => alternarServidor(s.id)}>{s.label}</button>
      {/each}
      {#if servidoresOff.size}
        <button class="chip todos" onclick={todosServidores}>{m.custos_todos()}</button>
      {/if}
    </div>
  {/if}

  {#if merged.partial}
    <p class="warn">
      <!-- As duas causas são independentes e podem acontecer JUNTAS: quando aconteciam, só a
           segunda era nomeada e o servidor caído sumia num "algum servidor" sem nome nem
           contagem. Cada oração sai por conta própria, com quantos e quais. -->
      ⚠ {m.custos_total_parcial()}
      {#if merged.failed.length}
        {merged.failed.length === 1
          ? m.custos_servidor_nao_respondeu_1()
          : m.custos_servidor_nao_respondeu({ n: merged.failed.length })}
        ({merged.failed.join(', ')}).
      {/if}
      {#if merged.mismatched.length}
        {merged.mismatched.length === 1
          ? m.custos_fora_periodo_1()
          : m.custos_fora_periodo({ n: merged.mismatched.length })}
        ({merged.mismatched.join(', ')}).
      {/if}
      <button class="retry" onclick={() => load(period, servidoresAtivos, true)}>{m.config_server_tentar_de_novo()}</button>
    </p>
  {/if}

  {#if temFiltro}
    <p class="recorte">
      {m.custos_recorte_inicio()}<b>{descricaoFiltro}</b>{m.custos_recorte_fim()}
      {#if temCombos}{m.custos_recorte_inteiro()}
      {:else}{m.custos_recorte_parcial()}
      {/if}
      <!-- Só o recorte: a legenda do gráfico é escolha à parte, e apagá-la aqui surpreende. -->
      <button class="retry" onclick={() => (filtro = {})}>{m.custos_tirar_recorte()}</button>
    </p>
  {/if}

  {#each Object.values(aquecendo) as a (a.label)}
    <div class="aquecendo" role="status">
      <p>
        {a.total > 0
          ? m.custos_aquecendo_progresso({ maquina: a.label, lidos: a.lidos, total: a.total })
          : m.custos_aquecendo({ maquina: a.label })}
      </p>
      <progress max={a.total || undefined} value={a.total ? a.lidos : undefined}></progress>
    </div>
  {/each}
  {#if pendingServers > 0}
    <p class="loading-status" role="status">{m.custos_carregando_maquinas({ n: pendingServers })}</p>
  {/if}
  {#if loading}
    <p class="muted">{m.comum_carregando()}</p>
  {:else if vazioNoPeriodo}
    <p class="muted">{m.custos_sem_dados_periodo()}</p>
  {:else}
    <div class="source-tabs" role="group" aria-label={m.custos_dim_fonte()}>
      <button aria-pressed={!sel('source').length} onclick={() => setFiltro('source', [])}>{m.custos_todas_fontes()}</button>
      {#each opcoesFonte as source (source.key)}
        <button aria-pressed={marcado('source', source.key)} onclick={() => alternar('source', source.key)}>
          <span class="swatch" style="background: var({corDaFonte(source.key)})"></span>
          {sourceName(source.key)} <span class="dim">{tok(freshTokens(source))}</span>
        </button>
      {/each}
    </div>
    {#if unknownInSelection.length}
      <p class="warn">{m.custos_estimativa_incompleta({ n: unknownInSelection.length })}</p>
    {/if}
    <dl class="kpis overview">
      <div class="kpi">
        <dt>{m.custos_custo_periodo()}</dt>
        <!-- Traço, nunca US$ 0,00, quando o recorte é um modelo sem tarifa ou vazio: o zero que o
             backend manda ali é "não sei o preço"/"não há dados", e como número principal da tela
             ele afirmaria "não custou nada". -->
        <dd class="hero" class:tracinho={semTarifa || recorteVazio}>{mFoco(foco.cost)}</dd>
        <div class="foot">
          {m2Foco(foco.cost)} · {sess(foco)} · {m2Foco(foco.cost / diasDoPeriodo)}{m.custos_por_dia()}
        </div>
        {#if semTarifa}<div class="foot">{m.custos_sem_tarifa_volume()}</div>
        {:else if tudoGratis}<div class="foot">{m.custos_modelo_gratis_nada()}</div>
        {:else if recorteVazio}<div class="foot">{m.custos_recorte_vazio()}</div>{/if}
        <!-- O gasto de subagente ficava misturado com o da conversa: a fase 1 não tinha como
             separá-los. Só aparece com o filtro em "tudo" — ativo, o número acima JÁ é um dos
             dois lados e a fração seria 0% ou 100%. -->
        {#if custoSubagente > 0 && foco.cost > 0}
          <div class="foot">{m.custos_veio_subagente({ pct: pct(custoSubagente, foco.cost) })}</div>
        {/if}
        {#if delta}<div class="foot">{delta}</div>{/if}
        <!-- Diferente do × do painel de projetos, que esconde sem tirar da conta: aqui desmarcar
             TIRA. A linha não é opcional — é a diferença entre "meu gasto" e "parte do meu
             gasto". -->
        {#if servidoresAtivos.length < servidores.length}
          <div class="foot">{m.custos_somando_maquinas({ n: servidoresAtivos.length, m: servidores.length })}</div>
        {/if}
      </div>
      <div class="kpi">
        <dt>{m.custos_tokens_novos()}</dt>
        <dd>{tok(freshTokens(foco))}</dd>
        <div class="foot">{m.custos_tokens_novos_pe()}</div>
      </div>
      <!-- Mesmo tamanho, peso menor: o total com cache continua à vista pra quem conhecia o número
           antigo, mas não disputa com o que de fato foi trabalho novo. -->
      <div class="kpi secundario">
        <dt>{m.custos_tokens_processados()}</dt>
        <dd>{tok(brutos(foco))}</dd>
        <div class="foot">{m.custos_tokens_processados_pe({ relidos: tok(foco.cache_read), pct: pct(foco.cache_read, brutos(foco)) })}</div>
      </div>
      <div class="kpi">
        <dt>{m.custos_cache_na_entrada()}</dt>
        <dd>{pct(foco.cache_read, foco.input + foco.cache_read + foco.cache_write)}</dd>
        {#if foco.cache_write > 0}
          <div class="foot">{m.custos_cada_gravado_lido({ x: dec(foco.cache_read / foco.cache_write, 1) })}</div>
        {/if}
      </div>
      <div class="kpi">
        <dt>{m.custos_economia_cache()}</dt>
        <dd>{temFiltro && !temCombos ? '—' : mFoco(economia)}</dd>
        <div class="foot">
          {#if temFiltro && !temCombos}{m.custos_so_total_periodo()}
          {:else if recorteVazio}{m.custos_sem_dados_recorte_short()}
          {:else}{m2Foco(economia)} · {semCache > 0
            ? m.custos_abaixo_preco_cheio({ n: dec(100 - (foco.cost / semCache) * 100, 0) })
            : m.custos_abaixo_preco_cheio({ n: 0 })}{/if}
        </div>
      </div>
      <div class="kpi">
        <dt>{m.custos_custo_por_milhao()}</dt>
        <dd>{brutos(foco) > 0 ? mFoco((foco.cost / brutos(foco)) * 1e6) : '—'}</dd>
        {#if freshTokens(foco) > 0}
          <div class="foot">{m.custos_por_milhao_novos({ valor: mFoco((foco.cost / freshTokens(foco)) * 1e6) })}</div>
        {/if}
      </div>
      <div class="kpi" title={m.custos_cache_perdido_ajuda()}>
        <dt>{m.custos_cache_perdido()}</dt>
        {#if report.cache_detalhado}
          <dd>{mFoco(foco.custo_regravado ?? 0)}</dd>
          <div class="foot">{m.custos_cache_perdido_pe({ tokens: tok(foco.regravado ?? 0) })}</div>
        {:else}
          <dd>—</dd>
          <div class="foot">{m.custos_cache_sem_dado()}</div>
        {/if}
      </div>
      <div class="kpi">
        <dt>{m.custos_cache_1h()}</dt>
        <dd>{report.cache_detalhado ? pct(foco.cache_write_1h ?? 0, foco.cache_write) : '—'}</dd>
        {#if !report.cache_detalhado}
          <div class="foot">{m.custos_cache_sem_dado()}</div>
        {:else if foco.cache_write > 0}
          <div class="foot">{m.custos_cache_1h_pe({ h1: tok(foco.cache_write_1h ?? 0), total: tok(foco.cache_write) })}</div>
        {/if}
      </div>
    </dl>

    <div class="card">
      <div class="chart-heading">
        <h2>{m.custos_uso_por_dia()}</h2>
        <span class="seg" role="group" aria-label={m.custos_metrica_diaria()}>
          <button aria-pressed={dailyMetric === 'tokens'} onclick={() => { dailyMetric = 'tokens'; diaSobHover = null; }}>{m.ctx_tokens()}</button>
          <button aria-pressed={dailyMetric === 'custo'} onclick={() => { dailyMetric = 'custo'; diaSobHover = null; }}>{m.custos_estimativa_api()}</button>
        </span>
      </div>
      <p class="hint">
        {m.custos_empilhado_por({ modo: porTipo ? m.custos_tipo_token() : m.custos_dim_fonte() })}{#if dailyMetric === 'tokens'}{' ' + m.custos_cache_lido_desligado()}{/if}{#if temFiltro}{RESSALVA}{/if}
      </p>
      <div class="legend">
        {#each camadas as c}
          <button aria-pressed={!camadasOff.has(c.id)}
            onclick={() => {
              const s = new Set(camadasOff);
              if (s.has(c.id)) s.delete(c.id); else s.add(c.id);
              if (s.size === camadas.length) s.clear();
              camadasOff = s;
            }}>
            <span class="swatch" style="background: var({c.slot})"></span>{c.label}
          </button>
        {/each}
      </div>
      <div class="chartbox" bind:clientWidth={larguraGrafico}>
        {#if serie.length}
          <svg viewBox="0 0 {grafico.W} {grafico.H}" width={grafico.W} height={grafico.H}
            role="img"
            aria-label={m.custos_grafico_diario({ metrica: dailyMetric === 'tokens' ? m.ctx_tokens() : m.custos_estimativa_api() })}>
            {#each grafico.linhas as g}
              <line class="grid-line" x1={grafico.padL} x2={grafico.W} y1={grafico.yDe(g)} y2={grafico.yDe(g)} />
              <text x={grafico.padL - 8} y={grafico.yDe(g) + 3} text-anchor="end">{dailyValue(g)}</text>
            {/each}
            {#each grafico.barras as b, i}
              {#each b.segs as s}
                <rect x={b.x} y={s.y} width={grafico.bw} height={s.h} rx="2" fill="var({s.slot})" />
              {/each}
              {#if b.total > 0}
                <rect class="hit" role="button" tabindex="0"
                  aria-label="{rotuloDia(b.dia.key)}: {dailyValue(b.total)}" x={b.x} y={grafico.padT}
                  width={grafico.bw} height={grafico.plotH}
                  onclick={() => (diaSobHover = i)}
                  onkeydown={(event) => {
                    if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); diaSobHover = i; }
                  }}
                  onfocus={() => (diaSobHover = i)} onpointerenter={() => (diaSobHover = i)} />
              {/if}
            {/each}
            {#each grafico.barras as b, i}
              {#if i % grafico.cada === 0}
                <text x={b.x + grafico.bw / 2} y={grafico.H - 6} text-anchor="middle">{rotuloDia(b.dia.key)}</text>
              {/if}
            {/each}
            <line class="axis-line" x1={grafico.padL} x2={grafico.W} y1={grafico.yDe(0)} y2={grafico.yDe(0)} />
          </svg>
        {:else}
          <p class="empty">{m.custos_sem_dados_recorte()}</p>
        {/if}
      </div>
      <!-- Linha de detalhe FIXA embaixo do gráfico, no lugar do balão flutuante: funciona no
           toque (o celular não tem hover) e não precisa de matemática de posição na viewport. -->
      <p class="caption">
        {#if diaSobHover !== null && grafico.barras[diaSobHover]}
          {@const b = grafico.barras[diaSobHover]}
          {@const bk = b.dia.bucket}
          {@const entrada = bk.input + bk.cache_read + bk.cache_write}
          <b>{rotuloDia(b.dia.key)}</b> · {dailyMetric === 'tokens' ? tok(b.total) : m2(b.total)} · {sess(bk)}
          {#if entrada > 0}<span>{m.custos_dia_reuso({ pct: pct(bk.cache_read, entrada) })}</span>{/if}
          {#each b.segs as s}<span class="cap-seg"><i class="swatch" style="background: var({s.slot})"></i>{s.label} {dailyMetric === 'tokens' ? tok(s.cost) : m2(s.cost)}</span>{/each}
        {:else}
          {m.custos_hover_detalhe()}
        {/if}
      </p>
    </div>

    <div class="cols">
      <div class="card">
        <h2>{m.custos_para_onde_dolar()}</h2>
        <p class="hint">{m.custos_tipo_token_conta()}</p>
        <!-- Sem tarifa, os quatro custos vêm zerados do servidor: a barra 100% seria uma faixa
             vazia que se lê como "nada custou". Some, e a tabela abaixo fica só com o volume. -->
        {#if semTarifa}
          <!-- Sem recorte o traço também é possível (malha inteira sem um modelo com tarifa), e aí
               não há filtro nenhum — o texto tem que continuar dizendo do que ele fala. -->
          <p class="hint">
            {m.custos_sem_tarifa_para()}
            <b>{temFiltro ? descricaoFiltro : m.custos_nenhum_modelo_periodo()}</b>
            {m.custos_sem_tarifa_aqui()}
          </p>
        {:else if tudoGratis}
          <!-- Recorte de modelo grátis: custo zero é verdade, não "não sei". A barra 100% seria uma
               faixa vazia (nada foi cobrado) — o texto explica em vez de desenhar o vazio. -->
          <p class="hint">{m.custos_modelo_gratis_nenhum_dolar()}</p>
        {:else if recorteVazio}
          <!-- Recorte vazio: sem sobreposição entre os filtros. Mesmo motivo do tudoGratis — a barra
               100% vazia + a tabela de US$ 0,00 leriam como "nada custou", logo abaixo do KPI que
               já diz "sem dados neste recorte". -->
          <p class="hint">{m.custos_recorte_vazio()}</p>
        {:else}
          <div class="stack100">
            {#each fatias as f}
              {#if f.cost > 0}
                <i style="background: var({f.slot}); flex: {f.cost}" title="{f.label}: {m2(f.cost)}"></i>
              {/if}
            {/each}
          </div>
        {/if}
        <div class="twrap"><table class="breakdown">
          <thead>
            <tr><th></th><th class="n">{m.ctx_tokens()}</th><th class="n">{m.custos_custo()}</th><th class="n">{m.custos_pct_conta()}</th></tr>
          </thead>
          <tbody>
            {#each fatias as f}
              <tr>
                <td class="name"><span class="swatch" style="background: var({f.slot})"></span>{f.label}</td>
                <td class="n">{tok(f.toks)}</td>
                <td class="n">{m2Foco(f.cost)}</td>
                <td class="n dim">{semTarifa ? '—' : pct(f.cost, foco.cost)}</td>
              </tr>
            {/each}
          </tbody>
        </table></div>
      </div>

      <div class="card">
        <h2>{m.custos_o_que_cache()}</h2>
        <p class="hint">{m.custos_mesmos_tokens()}{#if !temCombos && temFiltro}{RESSALVA_CACHE}{/if}</p>
        <div class="cmp">
          <!-- `fonteCache`: com detalhamento o recorte, sem ele os totais do período — o par
               precisa vir da MESMA fonte do `semCache`, senão compara recorte com período
               inteiro. O traço acompanha o mesmo alvo (m2Painel/mPainel). -->
          <div class="cmprow"><span class="dim">{m.custos_pago_de_verdade()}</span><b>{m2Painel(fonteCache.cost)}</b></div>
          <div class="cmptrack">
            <i style="width: {semCache > 0
              ? Math.max(2, (fonteCache.cost / semCache) * 100) : 0}%"></i>
          </div>
          <div class="cmprow"><span class="dim">{m.custos_se_nada_cache()}</span><b>{m2Painel(semCache)}</b></div>
        </div>
        <dl class="kpis compacta">
          <div class="kpi"><dt>{m.custos_economizado()}</dt><dd class="aqua">{mPainel(economia)}</dd></div>
          <div class="kpi"><dt>{m.custos_do_volume_cache_lido()}</dt><dd>{dec(taxaCache * 100, 0)}%</dd></div>
        </dl>
      </div>
    </div>

    <div class="cols">
      <div class="card">
        <h2>{m.custos_por_provedor()}</h2>
        <p class="hint">{m.custos_quem_cobra()}{#if temFiltro}{RESSALVA}{/if}</p>
        <div class="rank">
          {#each provedores as b}
            <div class="row">
              <button aria-pressed={marcado('provider', b.key)}
                onclick={() => alternar('provider', b.key)}>
                <span class="nm">{rot(b)}</span><span class="vl">{custoDesconhecido(b) ? '—' : m2(b.cost)}</span>
                <span class="track" style="width: {Math.max(1.5, (b.cost / picoProvedor) * 100)}%">
                  {#each TIPOS as t}{#if custoDe(b, t.id) > 0}<i style="background: var({t.slot}); flex: {custoDe(b, t.id)}"></i>{/if}{/each}
                </span>
              </button>
            </div>
          {:else}
            <p class="empty">{m.custos_sem_dados_no_periodo()}</p>
          {/each}
        </div>
      </div>

      <div class="card">
        <h2>{m.custos_por_fonte()}</h2>
        <p class="hint">{m.custos_qual_agente()}{#if temFiltro}{RESSALVA}{/if}</p>
        <div class="rank">
          {#each fontes as b}
            <div class="row">
              <button aria-pressed={marcado('source', b.key)}
                onclick={() => alternar('source', b.key)}>
                <span class="nm">{sourceName(b.key)}</span><span class="vl">{custoDesconhecido(b) ? '—' : m2(b.cost)}</span>
                <span class="track" style="width: {Math.max(1.5, (b.cost / picoFonte) * 100)}%">
                  {#each TIPOS as t}{#if custoDe(b, t.id) > 0}<i style="background: var({t.slot}); flex: {custoDe(b, t.id)}"></i>{/if}{/each}
                </span>
              </button>
            </div>
          {:else}
            <p class="empty">{m.custos_sem_dados_no_periodo()}</p>
          {/each}
        </div>
      </div>
    </div>

    {#if servidores.length > 1}
      <div class="card">
        <h2>{m.custos_por_maquina()}</h2>
        <p class="hint">
          {m.custos_onde_sessao()}
        </p>
        <div class="rank">
          {#each report.by_servidor as b (b.key)}
            <div class="row">
              <button aria-pressed={marcado('servidor', b.key)}
                onclick={() => alternar('servidor', b.key)}>
                <span class="nm">{nomeServidor(b.key)}</span>
                <span class="vl">{custoDesconhecido(b) ? '—' : m2(b.cost)}</span>
                <span class="track" style="width: {Math.max(1.5, (b.cost / picoServidor) * 100)}%">
                  {#each TIPOS as t}{#if custoDe(b, t.id) > 0}<i style="background: var({t.slot}); flex: {custoDe(b, t.id)}"></i>{/if}{/each}
                </span>
              </button>
            </div>
          {:else}
            <p class="empty">{m.custos_sem_dados_no_periodo()}</p>
          {/each}
        </div>
      </div>
    {/if}

    <div class="card">
      <h2>{m.uso_graf_areas()}</h2>
      <p class="hint">{m.uso_graf_areas_nota()}{#if areasForaDoRecorte} {m.custos_areas_sem_recorte()}{/if}</p>
      {#if areasUso === null}
        <p class="empty">{m.custos_areas_carregando()}</p>
      {:else if areasErro}
        <p class="empty">{m.custos_areas_erro()}</p>
      {:else if !areas.itens.length}
        <p class="empty">{m.custos_sem_dados_no_periodo()}</p>
      {:else}
        <div class="stack100">
          {#each areas.itens as a (a.key)}<i style="background: {a.cor}; flex: {a.toks}" title="{a.nome}: {tok(a.toks)}"></i>{/each}
        </div>
        <div class="twrap"><table class="breakdown">
          <thead>
            <tr><th></th><th class="n">{m.ctx_tokens()}</th><th class="n">{m.custos_custo()}</th><th class="n">{m.custos_areas_pct()}</th></tr>
          </thead>
          <tbody>
            {#each areas.itens as a (a.key)}
              <tr>
                <td class="name"><span class="swatch" style="background: {a.cor}"></span>{a.nome}</td>
                <td class="n">{tok(a.toks)}</td>
                <td class="n">{m2(a.cost)}</td>
                <td class="n dim">{pct(a.toks, areas.total)}</td>
              </tr>
            {/each}
          </tbody>
        </table></div>
      {/if}
    </div>

    <div class="card">
      <h2>{m.custos_por_projeto()}</h2>
      <p class="hint">
        {m.custos_pasta_sessao()}{#if temFiltro}{RESSALVA}{/if}
      </p>
      <div class="rank">
        {#each shownProjects as b (b.key)}
          <div class="row">
            <button aria-pressed={marcado('project', b.key)}
              title={m.custos_clique_recortar()} onclick={() => alternar('project', b.key)}>
              <span class="nm" title={b.key}>{projectLabel(b.key)}</span><span class="vl">{custoDesconhecido(b) ? '—' : m2(b.cost)}</span>
              <span class="track" style="width: {Math.max(1.5, (b.cost / picoProjeto) * 100)}%">
                {#each TIPOS as t}{#if custoDe(b, t.id) > 0}<i style="background: var({t.slot}); flex: {custoDe(b, t.id)}"></i>{/if}{/each}
              </span>
            </button>
            <button class="hidebtn" aria-label={m.custos_tirar_da_lista({ nome: b.key })}
              title={m.custos_tirar_lista_conta()}
              onclick={() => { const s = new Set(ocultos); s.add(b.key); ocultos = s; salvarOcultos(); }}>×</button>
          </div>
        {:else}
          <p class="empty">{m.custos_sem_dados_no_periodo()}</p>
        {/each}
        {#if partido.visiveis.length > 12}
          <button class="project-expand" aria-expanded={allProjects} onclick={() => (allProjects = !allProjects)}>
            {allProjects ? m.custos_mostrar_menos() : m.custos_ver_projetos({ n: partido.visiveis.length })}
          </button>
        {/if}
        {#if projetosOcultos.length}
          <div class="hiddenbar">
            <span>
              {m.custos_fora_da_lista({ n: projetosOcultos.length, valor: m2(projetosOcultos.reduce((t, b) => t + b.cost, 0)) })}
            </span>
            {#each projetosOcultos as b}
              <button title={b.key} onclick={() => { const s = new Set(ocultos); s.delete(b.key); ocultos = s; salvarOcultos(); }}>
                {projectLabel(b.key)} ✕
              </button>
            {/each}
            <button onclick={() => { ocultos = new Set(); salvarOcultos(); }}>{m.custos_mostrar_todos()}</button>
          </div>
        {/if}
      </div>
    </div>

    <div class="card">
      <h2>{m.custos_sessoes_caras()}</h2>
      <p class="hint">{m.custos_sessoes_hint()}</p>
      <!-- Lista em duas linhas, não tabela: sete colunas não cabem a 390px, e a tabela rolando de
           lado esconderia justamente o custo. -->
      {#if !report.sessoes.length && report.totals.sessions > 0}
        <p class="empty">{m.custos_sessoes_atualize()}</p>
      {:else if !sessoesRecorte.length}
        <p class="empty">{m.custos_sessoes_vazio()}</p>
      {:else}
        <ol class="sessoes">
          {#each sessoesVisiveis as s (`${s.servidor}|${s.session_id}`)}
            <li>
              <span class="nm" title={s.project}>{projectLabel(s.project)}</span>
              <span class="vl">{custoSessao(s)}</span>
              <span class="meta">
                <span>{sourceName(s.source)}</span>
                <span>{s.model}</span>
                <span>{diasDaSessao(s.inicio, s.fim)}</span>
                <span>{m.custos_sessao_tokens_novos({ tokens: tok(freshTokens(s)) })}</span>
                {#if (s.custo_regravado ?? 0) > 0}<span>{m.custos_sessao_cache_perdido({ valor: m2(s.custo_regravado) })}</span>{/if}
                {#if s.subagentes > 0}<span>+{s.subagentes} {s.subagentes === 1 ? m.custos_subagente() : m.custos_subagentes()}</span>{/if}
              </span>
            </li>
          {/each}
        </ol>
        {#if sessoesRecorte.length > 10}
          <button class="sessoes-mais" aria-expanded={maisSessoes} onclick={() => (maisSessoes = !maisSessoes)}>
            {maisSessoes ? m.custos_mostrar_menos() : m.custos_ver_sessoes({ n: Math.min(30, sessoesRecorte.length) })}
          </button>
        {/if}
      {/if}
    </div>

    <!-- Largura cheia: 8 colunas numéricas em meia tela obrigavam rolagem lateral num monitor de
         1280px, e as duas colunas que importam (% e custo) eram as cortadas. -->
    <div class="card">
      <h2>{m.custos_por_modelo()}</h2>
      <p class="hint">{m.custos_com_tarifa()}{#if temFiltro}{RESSALVA}{/if}</p>
      <div class="twrap">
        <table class="data">
          <thead>
            <tr>
              <!-- `entrada` soma os três tipos de entrada porque provedor sem cache escrito conta
                   o trecho novo de cada turno como entrada crua: comparar só o `in` dos dois
                   lados lê como se o GPT consumisse mais que o Claude. -->
              <th>{m.custos_dim_modelo()}</th><th class="n" title={m.custos_col_entrada_ajuda()}>{m.custos_col_entrada()}</th>
              <th class="n">out</th><th class="n">cache R</th>
              <th class="n">{m.custos_tarifa_in_out()}</th><th class="n">{m.custos_origem()}</th><th class="n">{m.custos_col_pct_conta()}</th>
              <th class="n">{m.custos_custo()}</th><th></th>
            </tr>
          </thead>
          <tbody>
            {#each modelos as b}
              <!-- Duas perguntas diferentes: `comPreco` é "existe tarifa?" (manda no custo e no %,
                   que o backend só calcula quando há preço); `t` é "qual tarifa mostrar?", e vem
                   null quando o mesmo modelo aparece em mais de um provedor — aí o custo da linha
                   soma os dois e exibir o preço de um deles ao lado dele seria inventar a origem
                   daquele número. -->
              {@const comPreco = !custoDesconhecido(b) || tarifas.has(b.key)}
              {@const t = tarifas.get(b.key)}
              <!-- Um servidor da malha sabe a tarifa e outro (catálogo mais velho) não: a linha
                   sai com o volume dos DOIS e o custo de UM, e sem marca isso lê como preço
                   completo. Só acontece na mescla — dentro de um servidor é impossível. -->
              {@const parcial = precoParcial(b.key, comPreco, report.sem_tarifa)}
              <tr class="click" aria-selected={marcado('model', b.key)}
                onclick={() => alternar('model', b.key)}>
                <td>{b.key}{#if !comPreco}<span class="tag">{isFree(b.key) ? m.custos_gratis() : m.custos_sem_tarifa()}</span>{:else if parcial}<span
                  class="tag" title={m.custos_servidor_malha()}>{m.custos_preco_parcial()}</span>{/if}</td>
                <!-- Marca curta, não chip: o rótulo por extenso em toda linha empurrava a coluna
                     de custo pra fora em 1280px, e no celular o `title` do chip nunca abre. A
                     nota abaixo da tabela é o que explica, e ela é legível sem hover. -->
                <td class="n">{tok(b.input + b.cache_write + b.cache_read)}<span class="dim">/{tok(b.input)}</span
                  >{#if b.cache_write === 0 && b.cache_read > 0}<span class="marca"
                    title={m.custos_sem_cache_escrito_ajuda()}
                    aria-label={m.custos_sem_cache_escrito_ajuda()}>*</span>{/if}</td>
                <td class="n">{tok(b.output)}</td>
                <td class="n">{tok(b.cache_read)}</td>
                <td class="n dim">{t ? `${dec(t.input, 2)}/${dec(t.output, 2)}` : '—'}</td>
                <td class="n dim">{t ? t.origin : '—'}{#if t?.cache_estimado}<span class="tag">{m.custos_cache_estimado()}</span>{/if}</td>
                <td class="n dim">{comPreco ? pct(b.cost, totalModelos) : '—'}</td>
                <!-- Sem tarifa mostra TRAÇO, nunca US$ 0,00: zero afirma "não custou nada", que é
                     uma mentira diferente de "não sei o preço". -->
                <td class="c">{#if comPreco}{m2(b.cost)}{:else}<span class="tracinho">—</span>{/if}</td>
                <td class="bar">
                  {#if comPreco}
                    <span class="mini"><i style="width: {Math.max(2, (b.cost / picoModelo) * 100)}%"></i></span>
                  {/if}
                </td>
              </tr>
            {:else}
              <tr><td colspan="9" class="empty">{m.custos_sem_dados_no_periodo()}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if modelos.some((b) => b.cache_write === 0 && b.cache_read > 0)}
        <p class="hint nota">{m.custos_sem_cache_escrito_ajuda()}</p>
      {/if}
    </div>

    <div class="card">
      <h2>{m.lista_comparar()}</h2>
      <p class="hint">
        {m.custos_comparar_hint({ n: MAX_COMPARAR })}
      </p>

      <div class="cmpctl">
        <span class="fgroup">
          <span class="flabel">{m.custos_comparar_por()}</span>
          <Select ariaLabel={m.custos_dim_comparacao()} value={dimComp}
            opcoes={DIMS.filter((d) => d !== 'servidor' || servidores.length > 1)
                        .map((d) => ({ value: d, label: NOME_DIM[d] }))}
            onchange={(v) => setDimComp(v as Dim)} />
        </span>
        <span class="seg" role="group" aria-label={m.custos_metrica()}>
          <button aria-pressed={metrica === 'tokens'} onclick={() => (metrica = 'tokens')}>{m.ctx_tokens()}</button>
          <button aria-pressed={metrica === 'custo'} onclick={() => (metrica = 'custo')}>{m.custos_custo()}</button>
        </span>
      </div>

      <div class="chips" role="group" aria-label={m.custos_entidades_comparadas()}>
        {#each candidatas as b (b.key)}
          <button class="chip" aria-pressed={marcadas.includes(b.key)}
            disabled={!marcadas.includes(b.key) && marcadas.length >= MAX_COMPARAR}
            onclick={() => alternarComparada(b.key)}>{nomeDa(dimComp, b.key)}</button>
        {/each}
      </div>
      <!-- Projeto tem 133 valores: sem esta lista, do 9º em diante nada é comparável e a tela nem
           diz que existe mais coisa. -->
      {#if restantes.length}
        <span class="fgroup">
          <span class="flabel">{m.custos_adicionar_fora({ n: restantes.length })}</span>
          <Select ariaLabel={m.custos_adicionar_entidade()} value=""
            disabled={marcadas.length >= MAX_COMPARAR}
            opcoes={[{ value: '', label: m.custos_adicionar() },
                     ...restantes.map((b) => ({ value: b.key, label: nomeDa(dimComp, b.key),
                       title: b.key, hint: custoDesconhecido(b) ? '—' : moeda(b.cost) }))]}
            onchange={(v) => v && alternarComparada(v)} />
        </span>
      {/if}

      {#if marcadas.length < 2}
        <p class="empty">{m.custos_marque_duas()}</p>
      {:else}
        <div class="cmpcards">
          {#each cartoes as b, i (b.key)}
            <div class="cmpcard">
              <div class="cmpnome">
                <span class="swatch" style="background: var({corDe(i)})"></span>{nomeDa(dimComp, b.key)}
              </div>
              <div class="cmpvalor">{valorFmt(b)}</div>
              <div class="foot">{metrica === 'custo' ? tok(brutos(b)) : (custoDesconhecido(b) ? '—' : m2(b.cost))}</div>
              <div class="foot">{sess(b)}</div>
              <div class="foot">{(metrica === 'custo' && custoDesconhecido(b)) ? '—' : m.custos_do_comparado({ pct: pct(valorDe(b, metrica), totalComparado) })}</div>
              <div class="foot">{(metrica === 'custo' && custoDesconhecido(b)) ? '—' : rotuloMetrica(valorDe(b, metrica) / diasDoPeriodo)}{m.custos_por_dia()}</div>
            </div>
          {/each}
        </div>

        {#if leitura}<p class="caption">{leitura}</p>{/if}

        {#if !temCombos}
          <!-- Sem o detalhamento não existe cruzamento dia × dimensão: os cartões acima saem dos
               totais marginais, e série no tempo não há. -->
          <p class="hint">
            {m.custos_sem_detalhamento()}
          </p>
        {:else if pontos.length}
          <div class="chartbox">
            <svg viewBox="0 0 {grafComp.W} {grafComp.H}" width={grafComp.W} height={grafComp.H}
              role="img"
              aria-label={m.custos_grafico_comp_aria({ metrica: metrica === 'custo' ? m.custos_custo() : m.ctx_tokens(), modo: semanal ? m.custos_semana() : m.custos_dia() })}>
              {#each [0, grafComp.teto / 2, grafComp.teto] as g}
                <line class="grid-line" x1={grafComp.padL} x2={grafComp.W}
                  y1={grafComp.yDe(g)} y2={grafComp.yDe(g)} />
                <text x={grafComp.padL - 8} y={grafComp.yDe(g) + 3} text-anchor="end">{rotuloMetrica(g)}</text>
              {/each}
              {#each grafComp.linhas as l (l.chave)}
                <path d={l.d} fill="none" stroke="var({l.slot})" stroke-width="2"
                  stroke-linejoin="round" stroke-linecap="round" />
                <!-- Círculos além da linha: com um ponto só (período de um dia ativo) o `path`
                     não desenha nada, e o gráfico ficaria em branco sem explicação. -->
                {#each l.pts as p}
                  <circle cx={p.cx} cy={p.cy} r="2.5" fill="var({l.slot})" />
                {/each}
              {/each}
              {#each pontos as p, i}
                {#if i === 0 || i === pontos.length - 1}
                  <text x={grafComp.x(i)} y={grafComp.H - 6}
                    text-anchor={i === 0 ? 'start' : 'end'}>{rotuloDia(p.x)}</text>
                {/if}
              {/each}
            </svg>
          </div>
          <p class="caption">
            {semanal ? m.custos_ponto_semana() : m.custos_ponto_dia()}
          </p>
        {/if}
      {/if}

      <!-- As duas ressalvas moram DENTRO do painel: é aqui que sai a conclusão errada, e no
           rodapé da tela elas não são lidas na hora de comparar. -->
      {#if metrica === 'custo'}
        <p class="hint">
          {m.custos_preco_tabela()}
        </p>
      {/if}
      {#if inflando.length}
        <p class="hint">
          ⚠ {inflando.length === 1
            ? m.custos_inflando_1({ nomes: inflando.join(', ') })
            : m.custos_inflando({ nomes: inflando.join(', ') })}
        </p>
      {/if}
    </div>

    <details class="card methodology">
      <summary>{m.custos_como_calculamos()}</summary>
      <p class="note">{m.custos_metodo_codex()}</p>
      <p class="note">{m.custos_metodo_standard()}</p>
      <p class="note">
        <b>{m.custos_equivalente_cobrado()}:</b>
        {temFiltro && (!temCombos || semTarifa || recorteVazio) ? '—' : tok(equivalenteRecorte)}.
        {m.custos_equivalente_metodo()}
      </p>
      <p class="note">
        <b>{m.custos_fontes()}</b> {Object.values(SOURCE_NAMES).join(' · ')}.<br />
        <b>{m.custos_tarifas()}</b>{m.custos_tarifas_models()}<br />
        {#if currency === 'BRL' && rate}<b>{m.custos_cotacao()}</b> {m.custos_usd_brl({ taxa: dec(rate, 2) })}<br />{/if}
        {m.custos_custo_tabela()}<b>{m.custos_nao_fatura()}</b>{m.custos_assinatura()}
        {#if freeFooter.length}
          <br />{freeFooter.length}
          {freeFooter.length === 1 ? m.custos_modelo_gratis() : m.custos_modelos_gratis()}
          ({freeFooter.join(', ')}).
        {/if}
        {#if semTarifaFooter.length}
          <br />{semTarifaFooter.length}
          {semTarifaFooter.length === 1 ? m.custos_modelo_sem_tarifa() : m.custos_modelos_sem_tarifa()}
          {m.custos_aparecem_traco({ lista: semTarifaFooter.join(', ') })}
        {/if}
      </p>
    </details>
  {/if}
 </div>
</div>

<style>
  /* A paleta (`--chart-1..4`) mora no app.css, nos dois temas — aqui só se referencia. */
  .costs {
    --grid-line: var(--border-subtle);
    --axis-line: var(--border-default);
  }

  /* flex+min-height+overflow: MESMO idioma do Archive. Sem isto a tela não rola — o #app é
     `overflow: hidden`. padding-top = --navbar-fade porque o ::before da navbar pinta esse tanto
     ABAIXO dela, por cima do conteúdo. */
  .costs {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    padding: var(--navbar-fade) var(--space-4) var(--space-10);
  }
  .inner { max-width: 1120px; margin-inline: auto; }
  .page-intro { display: flex; align-items: start; gap: var(--space-4); margin-bottom: var(--space-5); }
  .page-intro h1 { font-size: var(--text-xl); font-weight: 650; margin-bottom: var(--space-1); }
  .page-intro p { font-size: var(--text-sm); color: var(--text-secondary); line-height: 1.5; max-width: 70ch; }
  .page-intro .clear { flex: none; }
  .link-uso { font-size: var(--text-sm); color: var(--accent); }
  .period-toolbar { display: flex; flex-wrap: wrap; gap: var(--space-2); margin-bottom: var(--space-3); }
  .filter-details { margin-bottom: var(--space-4); }
  .filter-details > summary { cursor: pointer; color: var(--text-secondary); font-size: var(--text-sm); padding-block: var(--space-3); }
  .filter-details .filtros { margin-bottom: 0; }
  .source-tabs { display: flex; flex-wrap: wrap; gap: var(--space-2); margin-bottom: var(--space-4); }
  .source-tabs button { display: inline-flex; align-items: center; gap: var(--space-2); padding: 10px 12px; min-height: 44px; background: transparent; color: var(--text-primary); border: 1px solid var(--border-subtle); border-radius: var(--radius-sm); font: inherit; font-size: var(--text-sm); cursor: pointer; }
  .source-tabs button[aria-pressed='true'] { border-color: var(--accent); background: var(--accent-dim); }
  .source-tabs button:hover { background: var(--bg-hover); }
  .chart-heading { display: flex; justify-content: space-between; gap: var(--space-3); align-items: center; margin-bottom: var(--space-2); }
  .chart-heading h2 { font-size: var(--text-base); font-weight: 650; }
  .methodology summary { cursor: pointer; font-size: var(--text-sm); font-weight: 600; }
  .methodology .note { margin-top: var(--space-3); }
  .kpis.overview { border-block: 1px solid var(--border-subtle); padding-block: var(--space-4); }
  .overview .kpi { background: transparent; border: 0; border-radius: 0; padding: var(--space-2); }
  .overview .kpi dd { font-size: 28px; font-variant-numeric: tabular-nums; }
  .overview .kpi dd.hero { color: var(--text-primary); font-size: 30px; }
  .overview .kpi.secundario dd { color: var(--text-secondary); font-weight: 450; }
  .muted { color: var(--text-secondary); }
  .loading-status { color: var(--text-secondary); font-size: var(--text-sm); margin-bottom: var(--space-3); }
  .aquecendo { margin-bottom: var(--space-3); font-size: var(--text-sm); color: var(--text-secondary); }
  .aquecendo p { margin: 0 0 var(--space-1); }
  .aquecendo progress { width: min(100%, 420px); height: 6px; accent-color: var(--accent); }
  .dim { color: var(--text-secondary); }

  /* ── barra de filtro: uma linha, vale pra tudo abaixo ── */
  /* `--chrome-bg`, não `--surface-card`: a barra é STICKY, e o que passa por baixo dela é o
     conteúdo rolando, não o papel de parede. Com o material de card (mais translúcido) o ranking
     de provedores atravessava a barra e os dois textos viravam um borrão. --chrome-bg é o mesmo
     vidro da NavBar logo acima, e acompanha o slider de Solidez igual. */
  .filtros {
    display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: var(--space-3); align-items: end;
    background: var(--chrome-bg); border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md); padding: var(--space-2) var(--space-3);
    margin-bottom: var(--space-4);
  }
  /* Sticky SÓ no desktop. A 390px a barra ocupa 5 linhas, e vidro translúcido (o app tem papel de
     parede e slider de Solidez) deixava o ranking rolar POR BAIXO dela: dois textos sobrepostos.
     Um terço da tela grudado no topo também não é troca justa num celular. */
  @media (min-width: 820px) {
    .filtros { position: sticky; top: 0; z-index: 5; }
  }
  .seg {
    display: inline-flex; border: 1px solid var(--border-default);
    border-radius: var(--radius-sm); overflow: hidden;
  }
  .seg button {
    background: transparent; border: 0; border-right: 1px solid var(--border-default);
    color: var(--text-secondary); font: inherit; font-size: var(--text-xs);
    padding: 6px 12px; cursor: pointer; min-height: 34px;
  }
  .seg button:last-child { border-right: 0; }
  .seg button[aria-pressed='true'] { background: var(--accent); color: #fff; }
  .seg button:hover:not([aria-pressed='true']) { background: var(--bg-hover); }
  .seg button:disabled { opacity: 0.5; cursor: default; }
  .chips { display: flex; flex-wrap: wrap; gap: var(--space-1); margin-bottom: var(--space-2); }
  /* surface-raised, não bg-elevated: com papel de parede o chip tem que entrar no mesmo véu do
     painel, senão vira retângulo chapado boiando sobre a foto. */
  .chip {
    background: var(--surface-raised);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    font-family: var(--font-mono); font-size: 12px;
    padding: 5px var(--space-2);
    cursor: pointer;
  }
  .chip[aria-pressed='true'] { color: var(--text-primary); border-color: var(--accent); }
  .chip:disabled { opacity: 0.45; cursor: default; }
  .chip.todos { color: var(--accent); }
  /* :global porque o campo agora é o <button> de dentro do Select.svelte (o nativo abria a lista
     pra cima e ela era cortada pelo overflow do painel). A barra de filtros é COMPACTA — 4 controles
     na mesma linha —, então continua sobrescrevendo altura/fonte/largura do padrão do componente. */
  .fgroup :global(.sel-campo) {
    font-size: var(--text-xs); height: 34px; max-width: 190px; width: auto;
    padding: 0 10px;
  }
  /* rótulo e controle andam juntos: soltos, a quebra de linha deixava "modelo" no fim de uma
     linha e o seletor dele no começo da outra. */
  .fgroup { display: inline-flex; align-items: center; gap: var(--space-2); min-width: 0; }
  .filtros .fgroup { flex-direction: column; align-items: stretch; gap: 6px; }
  .filtros .fgroup:has(.seg) { grid-column: span 2; }
  .filtros .fgroup :global(.sel-campo) { width: 100%; max-width: none; height: 40px; font-family: var(--font-ui); font-size: var(--text-sm); }
  .filtros .seg button { flex: 1; }
  .filtros .clear { margin-left: 0; justify-self: end; grid-column: -2; }
  .flabel { font-size: var(--text-xs); color: var(--text-muted); }
  .clear {
    margin-left: auto; background: transparent; border: 1px solid var(--border-default);
    color: var(--text-secondary); border-radius: var(--radius-sm); padding: 6px 10px;
    font: inherit; font-size: var(--text-xs); cursor: pointer; min-height: 34px;
  }
  .clear:disabled { opacity: 0.45; cursor: default; }
  .clear:hover:not(:disabled) { background: var(--bg-hover); }

  .warn { color: var(--warning); font-size: var(--text-sm); margin-bottom: var(--space-3); }
  .recorte {
    font-size: var(--text-xs); color: var(--text-secondary); line-height: 1.6;
    background: var(--surface-raised); border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm); padding: var(--space-2) var(--space-3);
    margin-bottom: var(--space-3);
  }
  .recorte b { color: var(--text-primary); }
  .retry {
    background: none; border: 1px solid var(--border-default); color: var(--text-secondary);
    border-radius: var(--radius-sm); padding: 2px var(--space-2);
    font: inherit; font-size: var(--text-xs); margin-left: var(--space-2); cursor: pointer;
  }
  .retry:hover { background: var(--bg-hover); }

  /* ── KPIs ── */
  .kpis {
    display: grid; grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
    gap: var(--space-3); margin-bottom: var(--space-4);
  }
  .kpis > * { min-width: 0; }
  .kpi {
    background: var(--surface-card); border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md); padding: var(--space-4);
  }
  .kpi dt { font-size: var(--text-xs); color: var(--text-muted); margin-bottom: 6px; }
  .kpi dd { font-size: 30px; font-weight: 650; letter-spacing: -0.02em; line-height: 1.1; }
  .kpi dd.hero { color: var(--accent); font-size: 38px; }
  /* O traço do "não sei o preço" não pode herdar o tamanho e a cor de destaque do número: a 38px
     em índigo ele lê como barra de carregamento, não como texto. */
  .kpi dd.hero.tracinho { color: var(--text-muted); font-size: 30px; }
  .kpi dd.aqua { color: var(--chart-3); }
  .kpi .foot { font-size: var(--text-xs); color: var(--text-secondary); margin-top: 6px; }
  /* `compacta`, não `mini`: a barrinha da tabela por modelo já é `.mini` no mesmo escopo, e a
     colisão trocava o `display: grid` destes cards por `inline-block` — os dois viravam uma
     coluna de 54px de largura. */
  .kpis.compacta { margin: 0; grid-template-columns: 1fr 1fr; }
  .kpis.compacta .kpi { padding: var(--space-3); background: var(--surface-raised); }
  .kpis.compacta dd { font-size: var(--text-xl); }

  /* ── cartões ── */
  .card {
    background: var(--surface-card); border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md); padding: var(--space-4); margin-bottom: var(--space-4);
  }
  .card > h2 { font-size: var(--text-sm); margin-bottom: 2px; font-weight: 650; }
  .card > .hint { font-size: var(--text-xs); color: var(--text-muted); margin-bottom: var(--space-3); }
  /* min-width:0 nos filhos: filho de grid nasce com min-width:auto e se RECUSA a encolher abaixo
     do conteúdo. Um nome de projeto comprido empurrava o cartão inteiro pra fora e a página ganhava
     rolagem horizontal no celular (765px numa tela de 375). */
  .cols { display: grid; grid-template-columns: 1fr 1fr; gap: var(--space-4); }
  .cols > * { min-width: 0; }
  @media (max-width: 820px) { .cols { grid-template-columns: 1fr; } }

  /* ── legenda: identidade nunca só por cor ── */
  .legend { display: flex; flex-wrap: wrap; gap: var(--space-2) var(--space-4); margin-bottom: var(--space-3); }
  .legend button {
    display: inline-flex; align-items: center; gap: 6px; background: none; border: 0;
    padding: 2px 0; color: var(--text-secondary); font: inherit; font-size: var(--text-xs);
    cursor: pointer;
  }
  .legend button[aria-pressed='false'] { opacity: 0.4; }
  .swatch { width: 10px; height: 10px; border-radius: 3px; flex: none; display: inline-block; }

  .chartbox { width: 100%; }
  svg { display: block; max-width: 100%; overflow: visible; }
  .grid-line { stroke: var(--grid-line); stroke-width: 1; }
  .axis-line { stroke: var(--axis-line); stroke-width: 1; }
  text { fill: var(--text-muted); font-size: 10px; font-family: inherit; }
  .hit { fill: transparent; cursor: pointer; }
  .hit:focus-visible { outline: 2px solid var(--accent); }
  .caption {
    font-size: var(--text-xs); color: var(--text-secondary); margin-top: var(--space-2);
    display: flex; flex-wrap: wrap; gap: var(--space-1) var(--space-3); align-items: center;
    min-height: 2.4em;
  }
  .caption b { color: var(--text-primary); }
  .cap-seg { display: inline-flex; align-items: center; gap: 5px; }

  /* ── barra 100% + quebra ── */
  .stack100 {
    display: flex; height: 34px; border-radius: 6px; overflow: hidden; gap: 2px;
    margin-bottom: var(--space-3);
  }
  .stack100 > i { display: block; }
  .breakdown { width: 100%; border-collapse: collapse; font-size: var(--text-sm); }
  .breakdown th {
    font-size: var(--text-xs); color: var(--text-muted); font-weight: 600;
    text-align: left; padding-bottom: var(--space-1);
  }
  .breakdown td { padding: 5px 0; border-bottom: 1px solid var(--border-subtle); }
  .breakdown tr:last-child td { border-bottom: 0; }
  /* padding-left + nowrap: a 390px as três colunas se encostavam ("19,64 Bi" grudado em
     "US$ 14.257,98", dois números virando um) e, com respiro, o valor quebrava no meio. A tabela
     mora num .twrap, então quando não couber ela rola dentro do cartão — não empurra o corpo. */
  .breakdown .n {
    text-align: right; font-variant-numeric: tabular-nums;
    padding-left: var(--space-3); white-space: nowrap;
  }
  .breakdown td.name { display: flex; align-items: center; gap: 7px; }

  .cmp { display: flex; flex-direction: column; gap: 6px; margin-bottom: var(--space-4); }
  .cmprow { display: flex; justify-content: space-between; gap: var(--space-4); font-size: var(--text-sm); }
  .cmprow b { font-variant-numeric: tabular-nums; }
  .cmptrack { height: 12px; border-radius: 6px; background: var(--surface-inset); overflow: hidden; }
  .cmptrack > i { display: block; height: 100%; background: var(--chart-1); }

  /* ── ranking ── */
  .rank { display: flex; flex-direction: column; gap: 7px; }
  .rank .row { display: flex; align-items: center; gap: var(--space-1); }
  .rank .row > button:first-child { flex: 1; min-width: 0; }
  .rank button:not(.hidebtn) {
    display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 2px var(--space-3);
    align-items: baseline; background: none; border: 0; padding: 3px 6px;
    border-radius: 6px; color: inherit; font: inherit; text-align: left; cursor: pointer; width: 100%;
  }
  .rank button:not(.hidebtn) > * { min-width: 0; }
  .rank button:not(.hidebtn):hover { background: var(--bg-hover); }
  .rank button[aria-pressed='true'] { background: var(--accent-dim); }
  .rank .nm { font-size: var(--text-sm); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .rank .vl { font-size: var(--text-sm); font-weight: 600; font-variant-numeric: tabular-nums; }
  .rank .track {
    grid-column: 1 / -1; height: 8px; border-radius: 4px; background: var(--surface-inset);
    display: flex; gap: 2px; overflow: hidden;
  }
  .rank .track > i { display: block; }
  .rank .project-expand { display: block; min-height: 44px; color: var(--accent); text-align: center; }
  .hidebtn {
    flex: none; background: none; border: 0; color: var(--text-muted); cursor: pointer;
    font-size: 15px; line-height: 1; padding: 6px; border-radius: 6px; opacity: 0;
  }
  .rank .row:hover .hidebtn, .hidebtn:focus-visible { opacity: 1; }
  .hidebtn:hover { background: var(--bg-hover); color: var(--text-primary); }
  @media (hover: none) { .hidebtn { opacity: 0.6; } }
  .hiddenbar {
    display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-2);
    margin-top: var(--space-2); padding-top: var(--space-2); border-top: 1px solid var(--border-subtle);
    font-size: var(--text-xs); color: var(--text-muted);
  }
  .hiddenbar button {
    background: none; border: 1px solid var(--border-default); color: var(--text-secondary);
    border-radius: var(--radius-full); padding: 3px 9px; font: inherit; font-size: var(--text-xs);
    cursor: pointer;
  }
  .hiddenbar button:hover { background: var(--bg-hover); }

  /* ── sessões mais caras ── */
  .sessoes { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; }
  .sessoes li {
    display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 2px var(--space-3);
    align-items: baseline; padding: 6px 6px; border-top: 1px solid var(--border-subtle);
  }
  .sessoes li:first-child { border-top: 0; }
  .sessoes .nm { font-size: var(--text-sm); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sessoes .vl { font-size: var(--text-sm); font-weight: 600; font-variant-numeric: tabular-nums; }
  .sessoes .meta {
    grid-column: 1 / -1; display: flex; flex-wrap: wrap; gap: 2px var(--space-3);
    font-size: var(--text-xs); color: var(--text-secondary); font-variant-numeric: tabular-nums;
  }
  .sessoes .meta > span { min-width: 0; overflow-wrap: anywhere; }
  .sessoes-mais {
    display: block; width: 100%; min-height: 44px; background: none; border: 0; border-radius: 6px;
    color: var(--accent); font: inherit; font-size: var(--text-sm); cursor: pointer;
  }
  .sessoes-mais:hover { background: var(--bg-hover); }

  /* ── tabela por modelo ── */
  .twrap { overflow-x: auto; -webkit-overflow-scrolling: touch; }
  table.data { width: 100%; border-collapse: collapse; font-size: var(--text-sm); }
  table.data th {
    text-align: left; font-size: var(--text-xs); text-transform: uppercase; letter-spacing: 0.03em;
    color: var(--text-muted); font-weight: 600; padding: 0 var(--space-2) var(--space-2);
    white-space: nowrap;
  }
  table.data td { padding: 7px var(--space-2); border-top: 1px solid var(--border-subtle); white-space: nowrap; }
  table.data th.n, table.data td.n { text-align: right; font-variant-numeric: tabular-nums; }
  table.data td.c { font-weight: 650; color: var(--accent); text-align: right; font-variant-numeric: tabular-nums; }
  table.data td.c .tracinho { color: var(--text-muted); font-weight: 400; }
  table.data td.n .marca { color: var(--text-muted); margin-left: 2px; }
  .card > .hint.nota { margin: var(--space-2) 0 0; }
  table.data tr.click { cursor: pointer; }
  table.data tr.click:hover td { background: var(--bg-hover); }
  table.data tr[aria-selected='true'] td { background: var(--accent-dim); }
  .tag {
    display: inline-block; font-size: 10px; padding: 1px 6px; border-radius: var(--radius-full);
    border: 1px solid var(--border-default); color: var(--text-muted); margin-left: 6px;
    vertical-align: 1px;
  }
  .mini {
    display: inline-block; width: 54px; height: 6px; border-radius: 3px;
    background: var(--surface-inset); overflow: hidden; vertical-align: middle;
  }
  .mini > i { display: block; height: 100%; background: var(--accent); }
  .bar { width: 66px; }

  /* ── card Comparar ── */
  .cmpctl { display: flex; flex-wrap: wrap; gap: var(--space-3); align-items: end; margin-bottom: var(--space-2); }
  .cmpcards { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: var(--space-2); margin: var(--space-3) 0; }
  /* surface-raised: acompanha o slider de transparência quando há papel de parede. */
  .cmpcard { background: var(--surface-raised); border: 1px solid var(--border-subtle); border-radius: var(--radius-sm); padding: var(--space-2) var(--space-3); }
  .cmpnome { display: flex; align-items: center; gap: var(--space-2); color: var(--text-secondary); font-size: 12px; }
  .cmpvalor { font-family: var(--font-mono); font-size: 20px; color: var(--text-primary); margin-top: 2px; }
  /* `.foot` NÃO tem regra própria neste arquivo — só existe como `.kpi .foot` (~:1029). Sem esta
     regra os quatro rodapés do cartão sairiam sem estilo nenhum. */
  .cmpcard .foot { color: var(--text-secondary); font-size: 12px; margin-top: 2px; }

  .note { font-size: var(--text-xs); color: var(--text-muted); line-height: 1.6; }
  .note b { color: var(--text-secondary); font-weight: 600; }
  .empty { color: var(--text-muted); font-size: var(--text-sm); padding: var(--space-5) 0; text-align: center; }
  @media (max-width: 600px) {
    .filtros { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .page-intro { flex-wrap: wrap; }
    .page-intro .clear { margin-left: 0; }
    .chart-heading { align-items: start; flex-direction: column; }
    .kpis.overview { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .overview .kpi dd, .overview .kpi dd.hero { font-size: 24px; }
    .fgroup { flex-wrap: wrap; }
    .seg button, .clear { min-height: 44px; }
    .fgroup :global(.sel-campo) { min-height: 44px; }
    .source-tabs { flex-wrap: nowrap; overflow-x: auto; padding-bottom: var(--space-1); }
    .source-tabs button { flex: none; }
    .filter-details { border-block: 1px solid var(--border-subtle); }
  }
</style>
