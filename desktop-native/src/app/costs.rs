//! Custos: página própria, fora das Configurações, com o relatório do web (`Costs.svelte`, `/api/costs`) — os mesmos
//! números, cortes e filtros, no desenho do nativo. A página irmã Estatísticas de uso (`stats.rs`) abre pelo link do topo.
//! Os textos são os do web (`tr_web`): a tela é a mesma, e copiá-los como `native_*` seria manter dois dicionários.
//! Como no web, o relatório soma as máquinas próprias e ligadas (`mergeReports`): cada uma é lida à parte, a que não
//! responde ou devolve outro período fica fora da soma e nomeada no aviso, e a escolha de quais entram é guardada.
use super::*;
use std::collections::BTreeMap;
use super::device::Remote;
use crate::appearance::{self, Currency};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::progress::ProgressCircle;
use serde::Deserialize;

mod layout;
mod ui;
mod week;
mod week_compare;
mod limit_compare;
pub(crate) use week::{renewal_button, week_news, week_overview};
pub(crate) use limit_compare::limit_news;
use layout::{Hint, Section};
pub(super) use ui::compact_choice;
use ui::{chip, fill_bar, info, list_line, multi_pills, outline_pill, panel, partial_bar, panel_head, panel_title, pills, source_tint, tabs, thin_stack, tint, titled,
    toggle_pill, track};

/// Quantas vezes a página repergunta enquanto o servidor ainda lê o histórico (202 `aquecendo`), a cada 3 s: ~5 min.
pub(super) const WARM_TRIES: u32 = 100;
const WARM_EVERY: Duration = Duration::from_secs(3);
/// Máximo de entidades no Comparar: são quatro cores de gráfico.
const COMPARE_MAX: usize = 4;

// ── Textos e números ────────────────────────────────────────────────────────

/// Texto do web pela chave dele.
pub(super) fn web(key: &str) -> String { crate::i18n::tr_web(key, &HashMap::new()).unwrap_or_else(|| key.to_owned()) }

/// Texto do web com os `{nome}` trocados.
pub(super) fn web_with(key: &str, params: &[(&str, String)]) -> String {
    let map = params.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
    crate::i18n::tr_web(key, &map).unwrap_or_else(|| key.to_owned())
}

/// Número com `places` casas, vírgula decimal e ponto de milhar no português (o `dec` do web).
pub(super) fn dec(n: f64, places: usize) -> String {
    let comma = tr("decimal") == ",";
    let raw = format!("{:.*}", places, n.abs());
    let (int, frac) = raw.split_once('.').map_or((raw.as_str(), ""), |(i, f)| (i, f));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 { grouped.push(if comma { '.' } else { ',' }); }
        grouped.push(c);
    }
    let sign = if n < 0. && raw.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    if frac.is_empty() { format!("{sign}{grouped}") } else { format!("{sign}{grouped}{}{frac}", if comma { ',' } else { '.' }) }
}

/// Tokens na escala: os cortes olham o valor já arredondado, como o `tok` do web ("999,5 mil" sobe para "1,0 Mi").
pub(super) fn tok(n: f64) -> String {
    let en = crate::i18n::english();
    if n >= 999.95e6 { format!("{} {}", dec(n / 1e9, 2), if en { "B" } else { "Bi" }) }
    else if n >= 999.5e3 { format!("{} {}", dec(n / 1e6, 1), if en { "M" } else { "Mi" }) }
    else if n >= 999.5 { format!("{}{}", dec(n / 1e3, 0), if en { "k" } else { " mil" }) }
    else { dec(n, 0) }
}

fn currency_value(usd: f64, rate: Option<f64>) -> (&'static str, f64) {
    match (appearance::get().currency, rate) { (Currency::Brl, Some(rate)) => ("R$", usd * rate), _ => ("US$", usd) }
}

/// Valor exato, com centavos: tabelas e o que se soma ou compara (o `money2` do web). Sem cotação, fica em dólar.
pub(super) fn money2(usd: f64, rate: Option<f64>) -> String {
    let (symbol, value) = currency_value(usd, rate);
    format!("{symbol} {}{}", if value < 0. { "-" } else { "" }, dec(value.abs(), 2))
}

/// Grandeza, compacta a partir de mil: só nos números grandes (o `money` do web).
pub(super) fn money(usd: f64, rate: Option<f64>) -> String {
    let (symbol, value) = currency_value(usd, rate);
    if value.abs() < 1000. { return money2(usd, rate); }
    let en = crate::i18n::english();
    // Os cortes olham o valor já arredondado a uma casa: 999.960 é "1 mi", não "1.000 mil".
    let (scaled, unit) = if value.abs() >= 999.95e6 { (value / 1e9, if en { "B" } else { " bi" }) }
        else if value.abs() >= 999.95e3 { (value / 1e6, if en { "M" } else { " mi" }) } else { (value / 1e3, if en { "K" } else { " mil" }) };
    let text = dec(scaled, 1);
    let text = text.strip_suffix(if tr("decimal") == "," { ",0" } else { ".0" }).unwrap_or(&text).to_owned();
    format!("{symbol} {text}{unit}")
}

fn pct(n: f64, total: f64) -> String { if total > 0. { format!("{}%", dec(n / total * 100., 1)) } else { "—".into() } }

/// Rótulo do dia no eixo: "26/09".
fn day_label(key: &str) -> String { if key.len() >= 10 { format!("{}/{}", &key[8..10], &key[5..7]) } else { key.to_owned() } }

/// Previsão do mês corrente, a mesma regra do `monthForecast` do Expo.
#[derive(Debug, PartialEq)]
struct Forecast { mtd: f64, projected: f64, days_in_month: u32, cumulative: Vec<f64>, last_month: Option<f64> }

/// Gasto do mês até hoje mais a média dos últimos 7 dias (dia sem dado conta zero) vezes os dias que faltam. O mês
/// passado só entra quando o período carregado o cobre inteiro: parte dele pareceria um mês barato.
fn month_forecast(days: &[(String, f64)], today: chrono::NaiveDate, last_month_covered: bool) -> Option<Forecast> {
    use chrono::Datelike;
    let key = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    let mut by_day: HashMap<String, f64> = HashMap::new();
    for (k, v) in days { *by_day.entry(k.clone()).or_default() += v; }
    let cost = |d: chrono::NaiveDate| by_day.get(&key(d)).copied().unwrap_or(0.);
    let first = today.with_day(1)?;
    let (from, to) = (key(first), key(today));
    if !days.iter().any(|(k, _)| *k >= from && *k <= to) { return None; }
    let mut acc = 0.;
    let cumulative: Vec<f64> = first.iter_days().take_while(|d| *d <= today).map(|d| { acc += cost(d); acc }).collect();
    let week = (0..7).map(|i| cost(today - chrono::Duration::days(i))).sum::<f64>() / 7.;
    let next = if today.month() == 12 { chrono::NaiveDate::from_ymd_opt(today.year() + 1, 1, 1) } else { first.with_month(today.month() + 1) }?;
    let days_in_month = (next - first).num_days() as u32;
    let previous = (first - chrono::Duration::days(1)).with_day(1)?;
    // Histórico que começa depois do dia 1 do mês passado faria parecer um mês barato (ou de custo zero).
    let since_start = days.iter().any(|(k, _)| *k <= key(previous));
    let last_month = (last_month_covered && since_start).then(|| previous.iter_days().take_while(|d| *d < first).map(cost).sum());
    Some(Forecast { mtd: acc, projected: acc + week * (days_in_month - today.day()) as f64, days_in_month, cumulative, last_month })
}

/// Dias acima da média mais dois desvios; com menos de 7 dias não há curva para fugir dela (o `outlierDays` do Expo).
fn outliers(values: &[f64]) -> Vec<bool> {
    if values.len() < 7 { return vec![false; values.len()]; }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt();
    values.iter().map(|v| sd > 0. && *v > mean + 2. * sd).collect()
}

/// A paleta de gráfico do web (`--chart-1..4` do `app.css`), no tom do tema da tela; a 1 é o destaque.
pub(super) fn chart(slot: usize) -> Hsla {
    let dark = theme::is_dark();
    match slot {
        1 => theme::accent(),
        2 => rgb(if dark { 0xd95926 } else { 0xeb6834 }).into(),
        3 => rgb(if dark { 0x199e70 } else { 0x1baf7a }).into(),
        _ => rgb(if dark { 0xc98500 } else { 0xeda100 }).into(),
    }
}

pub(super) fn source_name(key: &str) -> String {
    match key { "claude" => web("custos_claude_code"), "codex" => "Codex".into(), "pi" => "Pi".into(), "omp" => "oh-my-pi".into(),
        "kimi" => "Kimi".into(), "antigravity" => "Antigravity".into(), "opencode" => "OpenCode".into(), other => other.to_owned() }
}

/// Cor por fonte, não por posição: um dia em que o Codex passasse o Claude não troca as duas cores.
pub(super) fn source_color(key: &str) -> Hsla {
    match key { "claude" => chart(1), "codex" => chart(2), "pi" => chart(3), "kimi" => theme::muted(), _ => chart(4) }
}

/// Nome curto do projeto: a última pasta do caminho.
pub(super) fn project_label(path: &str) -> String {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if name.is_empty() { web("formato_sem_projeto") } else { name.to_owned() }
}

/// Modelo grátis pelo id (`free`, `-free`, `:free`, `free:thinking`): preço zero de verdade, não "sem tarifa".
fn is_free(model: &str) -> bool {
    let lower = model.to_lowercase();
    lower.match_indices("free").any(|(at, _)| {
        let before = lower[..at].chars().next_back();
        let after = lower[at + 4..].chars().next();
        before.is_none_or(|c| matches!(c, '/' | ':' | '-')) && after.is_none_or(|c| c == ':')
    })
}

// ── Dados do servidor ───────────────────────────────────────────────────────

/// Um corte qualquer (dia, provedor, fonte, projeto, modelo). Tokens em `f64` para a conta não virar conversão.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Bucket {
    pub(super) key: String,
    pub(super) label: Option<String>,
    pub(super) sessions: f64,
    pub(super) subagentes: f64,
    pub(super) input: f64,
    pub(super) output: f64,
    pub(super) cache_write: f64,
    pub(super) cache_read: f64,
    pub(super) cost: f64,
    pub(super) cost_input: f64,
    pub(super) cost_output: f64,
    pub(super) cost_cache_write: f64,
    pub(super) cost_cache_read: f64,
    pub(super) cache_write_1h: f64,
    pub(super) regravado: f64,
    pub(super) custo_regravado: f64,
    /// Tokens de custo conhecido e igual a zero; servidor antigo não manda.
    pub(super) free_tokens: f64,
}

impl Bucket {
    fn zero(key: &str) -> Self { Bucket { key: key.to_owned(), ..Default::default() } }
    /// Os quatro tipos somados (o `brutos` do web).
    pub(super) fn raw(&self) -> f64 { self.input + self.output + self.cache_write + self.cache_read }
    /// Tokens que o modelo viu pela primeira vez: o cache lido fica de fora.
    fn fresh(&self) -> f64 { self.input + self.cache_write + self.output }
    /// Volume com custo zero que ninguém informou ser grátis: "não sei o preço", não "de graça".
    fn unknown(&self) -> bool { self.cost == 0. && self.raw() > self.free_tokens }
    fn free(&self) -> bool { self.cost == 0. && self.raw() > 0. && !self.unknown() }
    fn tokens_of(&self, kind: Kind) -> f64 {
        match kind { Kind::Input => self.input, Kind::Output => self.output, Kind::CacheWrite => self.cache_write, Kind::CacheRead => self.cache_read }
    }
    fn cost_of(&self, kind: Kind) -> f64 {
        match kind { Kind::Input => self.cost_input, Kind::Output => self.cost_output, Kind::CacheWrite => self.cost_cache_write,
            Kind::CacheRead => self.cost_cache_read }
    }
    fn value(&self, metric: Metric) -> f64 { if metric == Metric::Cost { self.cost } else { self.raw() } }
}

/// Uma combinação que aconteceu (dia × provedor × fonte × projeto × modelo × subagente): todo recorte vira uma soma.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Combo {
    dia: String,
    provider: String,
    source: String,
    project: String,
    model: String,
    subagente: bool,
    sessions: f64,
    session_ids: Option<Vec<String>>,
    custo_sem_cache: Option<f64>,
    equivalente_cobrado: Option<f64>,
    input: f64,
    output: f64,
    cache_write: f64,
    cache_read: f64,
    cost: f64,
    cost_input: f64,
    cost_output: f64,
    cost_cache_write: f64,
    cost_cache_read: f64,
    cache_write_1h: f64,
    regravado: f64,
    custo_regravado: f64,
    free_tokens: f64,
    /// Id da máquina que mandou a linha, carimbado na soma.
    #[serde(skip)]
    machine: String,
}

impl Combo {
    fn free(&self) -> bool { is_free(&self.model) || self.cost == 0. && self.input + self.output + self.cache_write + self.cache_read <= self.free_tokens }
    fn field(&self, dim: Dim) -> &str {
        match dim { Dim::Provider => &self.provider, Dim::Source => &self.source, Dim::Project => &self.project, Dim::Model => &self.model,
            Dim::Machine => &self.machine }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Session {
    session_id: String,
    source: String,
    provider: String,
    project: String,
    model: String,
    inicio: String,
    fim: String,
    subagentes: f64,
    input: f64,
    output: f64,
    cache_write: f64,
    cache_read: f64,
    cost: f64,
    cost_input: Option<f64>,
    cost_output: Option<f64>,
    cost_cache_write: Option<f64>,
    custo_regravado: f64,
    free_tokens: f64,
    #[serde(skip)]
    machine: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Rate { provider: String, model: String, input: f64, output: f64, cache_read: f64, cache_write: f64, origin: String, cache_estimado: bool }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Report {
    pub(super) totals: Bucket,
    pub(super) by_day: Vec<Bucket>,
    by_provider: Vec<Bucket>,
    pub(super) by_source: Vec<Bucket>,
    pub(super) by_project: Vec<Bucket>,
    pub(super) by_model: Vec<Bucket>,
    rates: Vec<Rate>,
    pub(super) sem_tarifa: Vec<String>,
    custo_sem_cache: f64,
    equivalente_cobrado: f64,
    pub(super) anterior: Option<Bucket>,
    pub(super) usd_brl: Option<f64>,
    combos: Vec<Combo>,
    sessoes: Vec<Session>,
    /// Falso quando o servidor não manda cache de 1 h nem cache perdido (versão antiga).
    #[serde(skip)]
    cache_detailed: bool,
    /// Total de cada máquina somada, chave = id da máquina e rótulo = nome dela.
    #[serde(skip)]
    by_machine: Vec<Bucket>,
}

impl Report {
    fn parse(value: &Value) -> Result<Report, String> {
        let mut report: Report = serde_json::from_value(value.clone()).map_err(|_| tr("invalid_response"))?;
        report.cache_detailed = value.pointer("/totals/regravado").is_some() || report.totals.cache_write == 0.;
        Ok(report)
    }
    fn list(&self, dim: Dim) -> &[Bucket] {
        match dim { Dim::Provider => &self.by_provider, Dim::Source => &self.by_source, Dim::Project => &self.by_project, Dim::Model => &self.by_model,
            Dim::Machine => &self.by_machine }
    }
    /// Tarifa por modelo: `None` dentro do mapa quando o mesmo modelo tem preço em mais de um provedor.
    fn rates_by_model(&self) -> HashMap<String, Option<Rate>> {
        let mut out: HashMap<String, Option<Rate>> = HashMap::new();
        for rate in &self.rates {
            out.entry(rate.model.clone()).and_modify(|slot| *slot = None).or_insert_with(|| Some(rate.clone()));
        }
        out
    }
}

impl Bucket {
    fn absorb(&mut self, b: &Bucket) {
        self.sessions += b.sessions; self.subagentes += b.subagentes;
        self.input += b.input; self.output += b.output; self.cache_write += b.cache_write; self.cache_read += b.cache_read;
        self.cost += b.cost; self.cost_input += b.cost_input; self.cost_output += b.cost_output;
        self.cost_cache_write += b.cost_cache_write; self.cost_cache_read += b.cost_cache_read;
        self.cache_write_1h += b.cache_write_1h; self.regravado += b.regravado; self.custo_regravado += b.custo_regravado;
        self.free_tokens += b.free_tokens;
    }
}

/// O rótulo é do primeiro servidor que souber dizer: máquina antiga manda a linha sem ele.
fn join(dest: &mut HashMap<String, Bucket>, list: &[Bucket]) {
    for b in list {
        let target = dest.entry(b.key.clone()).or_insert_with(|| Bucket::zero(&b.key));
        if target.label.is_none() { target.label = b.label.clone(); }
        target.absorb(b);
    }
}

fn by_cost(map: HashMap<String, Bucket>) -> Vec<Bucket> {
    let mut list: Vec<Bucket> = map.into_values().collect();
    list.sort_by(|a, b| b.cost.total_cmp(&a.cost).then_with(|| a.key.cmp(&b.key)));
    list
}

/// O `mergeReports` do web: soma por chave, linhas e sessões carimbadas com a máquina, tarifas por provedor e modelo.
fn merge_costs(parts: &[MachinePart<Report>]) -> Report {
    let mut out = Report { totals: Bucket::zero("totals"), cache_detailed: true, ..Default::default() };
    let mut dims: [HashMap<String, Bucket>; 5] = Default::default();
    let mut rates: HashMap<(String, String), Rate> = HashMap::new();
    let mut unpriced = std::collections::BTreeSet::new();
    let (mut entered, mut with_previous, mut detailed) = (0, 0, true);
    let mut previous = Bucket::zero("anterior");
    for p in parts {
        let r = match &p.part {
            Part::Ok(r) => r,
            Part::Mismatched(rate) => { out.usd_brl = out.usd_brl.or(*rate); continue }
            Part::Failed(_) => continue,
        };
        out.usd_brl = out.usd_brl.or(r.usd_brl);
        entered += 1;
        out.totals.absorb(&r.totals);
        let mut own = Bucket { key: p.id.clone(), label: Some(p.label.clone()), ..Default::default() };
        own.absorb(&r.totals);
        // Máquina com volume e sem detalhamento: cruzar só as outras tiraria o consumo dela de todo recorte.
        if r.combos.is_empty() && own.raw() + own.sessions + own.cost > 0. { detailed = false; }
        out.by_machine.push(own);
        for (dim, list) in dims.iter_mut().zip([&r.by_day, &r.by_provider, &r.by_source, &r.by_project, &r.by_model]) { join(dim, list); }
        for rate in &r.rates { rates.insert((rate.provider.clone(), rate.model.clone()), rate.clone()); }
        unpriced.extend(r.sem_tarifa.iter().cloned());
        out.combos.extend(r.combos.iter().map(|c| Combo { machine: p.id.clone(), ..c.clone() }));
        out.sessoes.extend(r.sessoes.iter().map(|s| Session { machine: p.id.clone(), ..s.clone() }));
        out.cache_detailed &= r.cache_detailed;
        out.custo_sem_cache += r.custo_sem_cache;
        out.equivalente_cobrado += r.equivalente_cobrado;
        if let Some(a) = &r.anterior { previous.absorb(a); with_previous += 1; }
    }
    let [day, provider, source, project, model] = dims;
    out.by_day = day.into_values().collect();
    out.by_day.sort_by(|a, b| b.key.cmp(&a.key));
    (out.by_provider, out.by_source, out.by_project, out.by_model) = (by_cost(provider), by_cost(source), by_cost(project), by_cost(model));
    out.rates = rates.into_values().collect();
    out.rates.sort_by(|a, b| a.model.cmp(&b.model));
    out.sem_tarifa = unpriced.into_iter().collect();
    // Anterior de só parte das máquinas mostraria uma alta que não existe.
    out.anterior = (entered > 0 && with_previous == entered).then_some(previous);
    if !detailed { out.combos.clear(); }
    out.sessoes.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    out.by_machine.sort_by(|a, b| b.cost.total_cmp(&a.cost).then_with(|| a.key.cmp(&b.key)));
    out
}

// ── Várias máquinas ─────────────────────────────────────────────────────────

/// O que uma máquina devolveu. Outro período é servidor antigo que ignora `?period=`: fica fora da soma, declarado, mas a
/// cotação dele ainda vale (USD/BRL não depende de período).
pub(super) enum Part<R> { Ok(R), Mismatched(Option<f64>), Failed(String) }

pub(super) struct MachinePart<R> { pub(super) id: String, pub(super) label: String, pub(super) part: Part<R> }

impl<R> MachinePart<R> {
    fn answered(&self) -> bool { !matches!(self.part, Part::Failed(_)) }
}

/// Todas falharam: a tela mostra o erro em vez de zeros que parecem relatório. Uma só leva o motivo dela; várias, cada uma o seu.
pub(super) fn all_failed<R>(parts: &[MachinePart<R>]) -> Option<String> {
    let errors = parts.iter().map(|p| match &p.part { Part::Failed(e) => Some((p.label.as_str(), e.as_str())), _ => None }).collect::<Option<Vec<_>>>()?;
    match errors.as_slice() {
        [] => None,
        [(_, error)] => Some((*error).to_owned()),
        many => Some(many.iter().map(|(label, error)| format!("{label}: {error}")).collect::<Vec<_>>().join("\n")),
    }
}

/// Quem ficou fora da soma, cada causa com os nomes das máquinas.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Partial { failed: Vec<String>, mismatched: Vec<String> }

impl Partial {
    pub(super) fn of<R>(parts: &[MachinePart<R>]) -> Partial {
        let mut out = Partial::default();
        for p in parts {
            match p.part { Part::Failed(_) => out.failed.push(p.label.clone()), Part::Mismatched(_) => out.mismatched.push(p.label.clone()), Part::Ok(_) => {} }
        }
        out
    }
    pub(super) fn is_empty(&self) -> bool { self.failed.is_empty() && self.mismatched.is_empty() }
    pub(super) fn text(&self) -> String {
        let mut text = web("custos_total_parcial");
        for (names, one, many) in [(&self.failed, "custos_servidor_nao_respondeu_1", "custos_servidor_nao_respondeu"),
            (&self.mismatched, "custos_fora_periodo_1", "custos_fora_periodo")] {
            if names.is_empty() { continue; }
            let phrase = if names.len() == 1 { web(one) } else { web_with(many, &[("n", names.len().to_string())]) };
            text.push_str(&format!(" {phrase} ({}).", names.join(", ")));
        }
        text
    }
}

/// Uma máquina do relatório: o id é a chave do corte e da escolha; o rótulo é editável e pode repetir.
#[derive(Clone)]
pub(super) struct Machine { pub(super) id: String, pub(super) label: String, key: String }

/// Máquina na primeira leitura do histórico (202 `aquecendo`): lidos e total.
pub(super) struct Warming { id: String, label: String, read: u64, total: u64 }

pub(super) fn set_warming(list: &mut Vec<Warming>, m: &Machine, progress: Option<(u64, u64)>) {
    list.retain(|w| w.id != m.id);
    if let Some((read, total)) = progress { list.push(Warming { id: m.id.clone(), label: m.label.clone(), read, total }); }
}

pub(super) fn warming_note(w: &Warming) -> Div {
    let text = if w.total > 0 { web_with("custos_aquecendo_progresso", &[("maquina", w.label.clone()), ("lidos", w.read.to_string()), ("total", w.total.to_string())]) }
        else { web_with("custos_aquecendo", &[("maquina", w.label.clone())]) };
    let done = if w.total > 0 { (w.read as f32 / w.total as f32).clamp(0., 1.) } else { 0.1 };
    note_box(text, theme::muted()).child(div().mt(px(8.)).h(px(4.)).rounded_full().bg(theme::border_strong())
        .child(div().h_full().rounded_full().bg(theme::accent()).w(relative(done))))
}

/// A faixa do período "desde a renovação": de qual conta e desde quando, com o X que volta aos 7 dias.
pub(crate) fn renewal_strip(label: &str, start: f64, back: Button) -> Div {
    div().flex().flex_wrap().items_center().justify_between().gap(px(12.)).px(px(14.)).py(px(10.)).rounded(px(10.))
        .bg(theme::accent().alpha(0.10)).border_1().border_color(theme::accent().alpha(0.35))
        .child(div().flex_1().min_w(px(220.)).flex().flex_col().gap(px(2.))
            .child(div().flex().flex_wrap().gap(px(6.)).text_size(px(13.5))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label.to_owned()))
                .child(div().text_color(theme::muted()).child(web_with("custos_renovacao_desde", &[("quando", week::day_time(start))]))))
            .child(hint_text(web("custos_renovacao_faixa_pe"))))
        .child(back)
}

pub(super) fn partial_note(id: &'static str, partial: &Partial, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().px(px(14.)).py(px(10.)).rounded(px(10.)).border_1().border_color(theme::warning().alpha(0.35)).bg(theme::warning().alpha(0.1))
        .flex().items_center().gap(px(10.)).text_size(px(13.)).text_color(theme::warning())
        .child(chrome::small_icon(IconName::TriangleAlert, 16., theme::warning()))
        .child(div().flex_1().min_w_0().whitespace_normal().child(partial.text()))
        .child(Button::new(id).outline().xsmall().label(web("config_server_tentar_de_novo")).on_click(retry))
}

/// Ganchos de uma leitura por máquina: se o pedido ainda vale, o progresso da primeira leitura e a resposta.
#[derive(Clone, Copy)]
pub(super) struct MachineRead {
    pub(super) seq: u64,
    pub(super) alive: fn(&Hangar, u64) -> bool,
    pub(super) warm: fn(&mut Hangar, &Machine, Option<(u64, u64)>),
    pub(super) done: fn(&mut Hangar, u64, &Machine, Result<Value, String>, &mut Context<Hangar>),
}

/// Área do código do relatório de uso (`/api/uso`, `by_area`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Area { key: String, input: f64, output: f64, cache_write: f64, cache_read: f64, cost: f64 }

impl Area { fn tokens(&self) -> f64 { self.input + self.output + self.cache_write + self.cache_read } }

/// Escolhas guardadas da página: projetos tirados da lista e máquinas tiradas da soma.
fn prefs_path() -> Option<PathBuf> { Some(saved_connection_path()?.with_file_name("costs.json")) }

fn load_prefs() -> (HashSet<String>, HashSet<String>) {
    let saved = prefs_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let list = |key: &str| saved.as_ref().and_then(|v| v.get(key)).and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
    (list("hidden_projects"), list("machines_off"))
}

fn save_prefs(hidden: &HashSet<String>, off: &HashSet<String>) -> std::io::Result<()> {
    let path = prefs_path().ok_or_else(|| std::io::Error::other("sem pasta de configuração"))?;
    let sorted = |set: &HashSet<String>| { let mut list: Vec<String> = set.iter().cloned().collect(); list.sort(); list };
    std::fs::create_dir_all(path.parent().ok_or_else(|| std::io::Error::other("caminho sem pasta"))?)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json!({ "hidden_projects": sorted(hidden), "machines_off": sorted(off) }).to_string())?;
    std::fs::rename(tmp, path)
}

fn merge_areas(parts: &[Option<Vec<Area>>]) -> Vec<Area> {
    let mut out: Vec<Area> = Vec::new();
    for a in parts.iter().flatten().flatten() {
        match out.iter_mut().find(|x| x.key == a.key) {
            Some(x) => { x.input += a.input; x.output += a.output; x.cache_write += a.cache_write; x.cache_read += a.cache_read; x.cost += a.cost; }
            None => out.push(a.clone()),
        }
    }
    out
}

// ── Estado da página ────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View { #[default] Costs, Usage }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Period { Day, Week, #[default] Month, Quarter, All, Renewal }

impl Period {
    pub(super) const ALL: [Period; 5] = [Period::Day, Period::Week, Period::Month, Period::Quarter, Period::All];
    pub(super) fn key(self) -> &'static str {
        match self { Period::Day => "1d", Period::Week => "7d", Period::Month => "30d", Period::Quarter => "90d", Period::All => "all",
            Period::Renewal => "renovacao" }
    }
    pub(super) fn label(self) -> String {
        web(match self { Period::Day => "custos_periodo_1d", Period::Week => "custos_periodo_7d", Period::Month => "custos_periodo_30d",
            Period::Quarter => "custos_periodo_90d", Period::All => "custos_periodo_tudo", Period::Renewal => "custos_periodo_renovacao" })
    }
    fn days(self) -> f64 { match self { Period::Day => 1., Period::Week => 7., Period::Month => 30., Period::Quarter => 90., Period::All | Period::Renewal => 0. } }
    pub(super) fn labels() -> Vec<String> { Self::ALL.map(Period::label).to_vec() }
    pub(super) fn index(self) -> usize { if self == Period::Renewal { Self::ALL.len() } else { Self::ALL.iter().position(|p| *p == self).unwrap_or(2) } }
}

/// A conta do período "desde a renovação": a identidade do login, o nome e o instante em que a semana dela renovou.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Renewal { pub(super) identity: String, pub(super) label: String, pub(super) start: f64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Dim { Provider, Source, Project, Model, Machine }

impl Dim {
    const ALL: [Dim; 5] = [Dim::Provider, Dim::Source, Dim::Project, Dim::Model, Dim::Machine];
    fn name(self) -> String {
        web(match self { Dim::Provider => "custos_dim_provedor", Dim::Source => "custos_dim_fonte", Dim::Project => "custos_dim_projeto",
            Dim::Model => "custos_dim_modelo", Dim::Machine => "custos_dim_maquina" })
    }
    fn id(self) -> &'static str {
        match self { Dim::Provider => "provider", Dim::Source => "source", Dim::Project => "project", Dim::Model => "model", Dim::Machine => "machine" }
    }
    /// Com uma máquina só, "qual máquina" não é escolha.
    fn shown(multi: bool) -> Vec<Dim> { Dim::ALL.into_iter().filter(|d| multi || *d != Dim::Machine).collect() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Input, Output, CacheWrite, CacheRead }

impl Kind {
    const ALL: [Kind; 4] = [Kind::Output, Kind::Input, Kind::CacheWrite, Kind::CacheRead];
    fn id(self) -> &'static str { match self { Kind::Input => "input", Kind::Output => "output", Kind::CacheWrite => "cache_write", Kind::CacheRead => "cache_read" } }
    fn label(self) -> String {
        web(match self { Kind::Input => "custos_input_sem_cache", Kind::Output => "custos_output_total", Kind::CacheWrite => "custos_tipo_cache_gravado",
            Kind::CacheRead => "custos_tipo_cache_lido" })
    }
    fn hint(self) -> String {
        web(match self { Kind::Input => "custos_dia_input_pe", Kind::Output => "custos_dia_output_pe", Kind::CacheWrite => "custos_dia_cache_gravado_pe",
            Kind::CacheRead => "custos_dia_cache_lido_pe" })
    }
    fn color(self) -> Hsla { tint(match self { Kind::Output => 1, Kind::Input => 2, Kind::CacheWrite => 3, Kind::CacheRead => 4 }) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Metric { Tokens, #[default] Cost }

/// O que empilha cada barra do gasto por dia. Sem detalhamento só o tipo de token existe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Group { #[default] Kind, Source, Model, Machine }

impl Group {
    const ALL: [Group; 4] = [Group::Kind, Group::Source, Group::Model, Group::Machine];
    fn label(self) -> String {
        web(match self { Group::Kind => "custos_grupo_tipo", Group::Source => "custos_grupo_cli", Group::Model => "custos_grupo_modelo",
            Group::Machine => "custos_grupo_maquina" })
    }
    fn dim(self) -> Option<Dim> { match self { Group::Kind => None, Group::Source => Some(Dim::Source), Group::Model => Some(Dim::Model), Group::Machine => Some(Dim::Machine) } }
    fn id(self) -> &'static str { match self { Group::Kind => "kind", Group::Source => "source", Group::Model => "model", Group::Machine => "machine" } }
}

/// Um dia da série: a chave, a soma dele e o valor de cada camada.
type DaySeries = (String, Bucket, HashMap<String, f64>);

/// Uma coluna do gráfico por dia; `later` é o dia da semana que ainda não chegou.
struct DayColumn { day: String, bucket: Bucket, segs: Vec<DaySeg>, total: f64, later: bool }

/// Uma fatia da coluna; `kind` só quando ela é um tipo de token.
struct DaySeg { label: String, kind: Option<Kind>, value: f64, color: Hsla }

/// Um número de "Tokens e cache", com o detalhe no balão.
struct Tile { label: String, value: String, foot: String, tip: String, color: Option<Hsla> }

/// Camada que junta o que passou das quatro maiores de um agrupamento.
const OTHERS: &str = "__outros";

/// Recorte cruzado: cada dimensão é uma lista (vazia = todas) e o subagente tem três estados.
#[derive(Clone, Debug, Default, PartialEq)]
struct Filter { lists: HashMap<Dim, Vec<String>>, sub: Option<bool> }

impl Filter {
    fn get(&self, dim: Dim) -> &[String] { self.lists.get(&dim).map_or(&[], Vec::as_slice) }
    fn has(&self, dim: Dim, key: &str) -> bool { self.get(dim).iter().any(|k| k == key) }
    fn active(&self) -> bool { self.sub.is_some() || Dim::ALL.iter().any(|d| !self.get(*d).is_empty()) }
    fn without(&self, dim: Dim) -> Filter { let mut f = self.clone(); f.lists.remove(&dim); f }
    /// Escrita (o `aplicar` do web): sem detalhamento só vale uma dimensão e um valor, o que os `by_*` sabem somar.
    fn set(&mut self, dim: Dim, values: Vec<String>, cross: bool) {
        if !cross { self.lists.clear(); self.sub = None; }
        let values = if cross { values } else { values.into_iter().take(1).collect() };
        if values.is_empty() { self.lists.remove(&dim); } else { self.lists.insert(dim, values); }
    }
}

fn matches(values: &[String], x: &str) -> bool { values.is_empty() || values.iter().any(|v| v == x) }

fn filtered<'a>(combos: &'a [Combo], f: &Filter) -> Vec<&'a Combo> {
    combos.iter().filter(|c| Dim::ALL.iter().all(|d| matches(f.get(*d), c.field(*d))) && f.sub.is_none_or(|s| c.subagente == s)).collect()
}

/// Soma de linhas; a sessão conta uma vez pelo id (o do subagente já carrega a marca dele).
fn add(target: &mut Bucket, c: &Combo, seen: &mut HashSet<String>) {
    match &c.session_ids {
        Some(ids) => for id in ids {
            if seen.insert(id.clone()) {
                target.sessions += 1.;
                if c.subagente { target.subagentes += 1.; }
            }
        },
        None => { target.sessions += c.sessions; if c.subagente { target.subagentes += c.sessions; } }
    }
    target.input += c.input; target.output += c.output; target.cache_write += c.cache_write; target.cache_read += c.cache_read;
    target.cost += c.cost; target.cost_input += c.cost_input; target.cost_output += c.cost_output;
    target.cost_cache_write += c.cost_cache_write; target.cost_cache_read += c.cost_cache_read;
    target.cache_write_1h += c.cache_write_1h; target.regravado += c.regravado; target.custo_regravado += c.custo_regravado;
    target.free_tokens += c.free_tokens;
}

fn sum(combos: &[&Combo]) -> Bucket {
    let (mut total, mut seen) = (Bucket::zero("totals"), HashSet::new());
    for c in combos { add(&mut total, c, &mut seen); }
    total
}

fn group_by(combos: &[&Combo], key: impl Fn(&Combo) -> &str) -> Vec<Bucket> {
    let mut groups: HashMap<String, (Bucket, HashSet<String>)> = HashMap::new();
    for c in combos {
        let k = key(c);
        let (bucket, seen) = groups.entry(k.to_owned()).or_insert_with(|| (Bucket::zero(k), HashSet::new()));
        add(bucket, c, seen);
    }
    let mut out: Vec<Bucket> = groups.into_values().map(|(b, _)| b).collect();
    out.sort_by(|a, b| b.cost.total_cmp(&a.cost).then_with(|| a.key.cmp(&b.key)));
    out
}

fn group(combos: &[&Combo], dim: Dim) -> Vec<Bucket> { group_by(combos, |c| c.field(dim)) }

/// Custo "se nenhum token fosse cache" de um recorte, com a tarifa do modelo (linha sem tarifa não entra).
fn without_cache(combos: &[&Combo], rates: &HashMap<String, Option<Rate>>) -> f64 {
    combos.iter().map(|c| c.custo_sem_cache.unwrap_or_else(|| rates.get(&c.model).cloned().flatten()
        .map_or(0., |t| (c.input + c.cache_write + c.cache_read) / 1e6 * t.input + c.output / 1e6 * t.output))).sum()
}

/// Tokens em equivalente de entrada: cada tipo pesado pela própria tarifa.
fn equivalent(combos: &[&Combo], rates: &HashMap<String, Option<Rate>>) -> f64 {
    combos.iter().map(|c| c.equivalente_cobrado.unwrap_or_else(|| match rates.get(&c.model).cloned().flatten() {
        Some(t) if t.input > 0. => c.input + c.output * (t.output / t.input) + c.cache_write * (t.cache_write / t.input)
            + c.cache_read * (t.cache_read / t.input),
        _ => 0.,
    })).sum()
}

/// Dias de `from` a `to` (inclusive), para o eixo não pular dia parado.
fn days_between(from: &str, to: &str, step: i64) -> Vec<String> {
    let parse = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let (Some(mut day), Some(end)) = (parse(from), parse(to)) else { return vec![from.to_owned()] };
    let mut out = Vec::new();
    // O teto guarda contra data torta virar laço sem fim.
    while day <= end && out.len() < 800 {
        out.push(day.format("%Y-%m-%d").to_string());
        day += chrono::Duration::days(step);
    }
    out
}

/// Segunda-feira da semana do dia, para o Comparar semanal.
fn monday(day: &str) -> String {
    use chrono::Datelike;
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").map_or_else(|_| day.to_owned(),
        |d| (d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64)).format("%Y-%m-%d").to_string())
}

/// Página de custos: o relatório do período e tudo o que a pessoa escolheu nela.
#[derive(Default)]
pub(super) struct Costs {
    /// Aberta por cima da janela; `None` é a janela da conversa.
    pub(super) view: Option<View>,
    period: Period,
    /// Só com `Period::Renewal`.
    renewal: Option<Renewal>,
    /// A soma das máquinas que já responderam; `loading` enquanto falta alguma.
    report: Remote<Report>,
    parts: Vec<MachinePart<Report>>,
    pending: usize,
    /// Pedido cujos dados estão na tela: as animações tocam quando ele troca, não quando o pedido sai (o relatório
    /// velho segue visível até a resposta chegar).
    shown: u64,
    /// O total na tela soma todas as máquinas, sem falha; continua valendo durante o "Atualizar", até a primeira resposta.
    whole: bool,
    warming: Vec<Warming>,
    partial: Partial,
    /// Máquinas tiradas da soma, pelo id; lidas do disco junto dos projetos escondidos e valem também nas Estatísticas.
    pub(super) off: Option<HashSet<String>>,
    show_machines: bool,
    filter: Filter,
    daily: Metric,
    group: Group,
    layers_off: HashSet<String>,
    layers_mode: String,
    /// Coluna e sentido da tabela de modelos (`true` = crescente); `None` é a ordem por custo.
    model_sort: Option<(usize, bool)>,
    hover_day: Option<String>,
    /// Projetos tirados da lista (continuam somando); lidos do disco na primeira abertura.
    hidden: Option<HashSet<String>>,
    all_projects: bool,
    more_sessions: bool,
    areas: Remote<Vec<Area>>,
    area_parts: Vec<Option<Vec<Area>>>,
    area_pending: usize,
    /// Máquinas que falharam nas áreas enquanto outras responderam: o painel soma sem elas e diz quais.
    area_partial: Partial,
    areas_key: String,
    compare_dim: Option<Dim>,
    compare_metric: Metric,
    /// `None` = sem escolha ainda: o Comparar abre com os dois maiores.
    compared: Option<Vec<String>>,
    method_closed: bool,
    scroll: ScrollHandle,
    week: Option<Result<Value, String>>,
    week_loading: bool,
    /// Onde cada seção do menu lateral ficou no desenho anterior.
    marks: layout::Marks,
    /// A seção marcada no menu e a anterior, para o indicador deslizar de uma à outra.
    rail: std::cell::Cell<(usize, usize)>,
    filters_open: bool,
    who: layout::Who,
    /// `None` abre na % do limite, ou em tokens se a semana comparada não tem a % guardada.
    wk_unit: Option<week_compare::Unit>,
    /// Semana comparada: 0 é a passada; a seguinte às que existem é a média delas.
    wk_pick: usize,
    wk_account: Option<String>,
    /// Modo "limite das contas" no Comparar: a semana de cada conta (`None` = a anterior), as contas e a unidade.
    compare_limit: bool,
    limit_pick: Option<usize>,
    limit_ids: Option<Vec<String>>,
    limit_money: bool,
    /// Onde o mouse está no gráfico da semana, de 0 a 1.
    wk_hover: Option<f32>,
    wk_chart: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

/// Tudo o que a tela mostra, derivado do relatório e do recorte uma vez por desenho.
struct Derived {
    has_combos: bool,
    filtering: bool,
    focus: Bucket,
    sub_cost: f64,
    free_only: bool,
    unknown: bool,
    empty_cut: bool,
    without_cache: f64,
    equivalent: f64,
    cache_source: Bucket,
    rates: HashMap<String, Option<Rate>>,
}

impl Hangar {
    /// Leitura do servidor que volta à janela; resposta de outra conexão é descartada.
    pub(super) fn server_get(&mut self, path: Vec<String>, query: Vec<(String, String)>, seconds: u64, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, Failure>, &mut Context<Self>) + 'static) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let task = self.runtime.spawn(async move {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            api.server_read(&path, &query, seconds).await
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else { return };
            let _ = this.update(cx, |this, cx| if this.connection == connection { done(this, result, cx) });
        }).detach();
    }

    /// As máquinas do relatório, o `listOwnServers` do web: as ligadas e sem convite. Sem lista guardada, a conexão ativa.
    pub(super) fn report_machines(&self) -> Vec<Machine> {
        let own: Vec<Machine> = self.servers.iter().filter(|s| !s.disabled && !s.invite).map(|s| Machine {
            id: s.id.clone(), key: servers::norm(&s.address),
            label: if s.label.is_empty() { servers::default_label(&s.address) } else { s.label.clone() },
        }).collect();
        if !own.is_empty() || self.active_invite() { return own; }
        self.server.as_deref().map(|a| vec![Machine { id: servers::norm(a), label: servers::default_label(a), key: servers::norm(a) }]).unwrap_or_default()
    }

    /// As que entram na soma: as marcadas, ou todas quando nenhuma ficou (relatório vazio pareceria "sem dados").
    pub(super) fn chosen_machines(&self) -> Vec<Machine> {
        let all = self.report_machines();
        let on: Vec<Machine> = all.iter().filter(|m| !self.costs.off.as_ref().is_some_and(|off| off.contains(&m.id))).cloned().collect();
        if on.is_empty() { all } else { on }
    }

    pub(super) fn ensure_costs_prefs(&mut self) {
        if self.costs.hidden.is_some() && self.costs.off.is_some() { return; }
        let (hidden, off) = load_prefs();
        self.costs.hidden.get_or_insert(hidden);
        self.costs.off.get_or_insert(off);
    }

    fn save_costs_prefs(&mut self, failed_key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_costs_prefs();
        let (Some(hidden), Some(off)) = (&self.costs.hidden, &self.costs.off) else { return };
        if let Err(error) = save_prefs(hidden, off) {
            window.push_notification(Notification::warning(tr(failed_key).replace("{reason}", &error.to_string())), cx);
        }
    }

    /// Marca ou tira uma máquina da soma; a última marcada não sai. As duas páginas releem.
    pub(super) fn toggle_machine(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_costs_prefs();
        let off = self.costs.off.get_or_insert_default();
        match id { Some(id) => { if !off.remove(&id) { off.insert(id); } } None => off.clear() }
        self.save_costs_prefs("costs_machines_not_saved", window, cx);
        if self.costs.view == Some(View::Usage) {
            self.costs.report.reset();
            self.load_usage(false, cx);
        } else {
            self.usage_stale();
            self.load_costs(false, cx);
        }
    }

    /// O botão "N de M" que abre a escolha de máquinas; nenhum com uma máquina só.
    pub(super) fn machines_button(&self, id: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.report_machines();
        if all.len() < 2 { return None; }
        let on = self.chosen_machines().len();
        Some(Button::new(id).outline().small().selected(self.costs.show_machines)
            .label(web_with("custos_de_servidores", &[("n", on.to_string()), ("m", all.len().to_string())]))
            .on_click(cx.listener(|this, _, _, cx| { this.costs.show_machines = !this.costs.show_machines; cx.notify(); }))
            .into_any_element())
    }

    /// Uma pílula por máquina: acesa entra na soma.
    pub(super) fn machine_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        let all = self.report_machines();
        if !self.costs.show_machines || all.len() < 2 { return None; }
        // Nenhuma marcada vale como todas (`chosen_machines`): as pílulas mostram o mesmo.
        let mut off = self.costs.off.clone().unwrap_or_default();
        if all.iter().all(|m| off.contains(&m.id)) { off.clear(); }
        let on_count = all.iter().filter(|m| !off.contains(&m.id)).count();
        let chips = all.iter().map(|m| {
            let (on, id) = (!off.contains(&m.id), m.id.clone());
            toggle_pill(SharedString::from(format!("costs-machine-{id}")), m.label.clone(), on, !on || on_count > 1, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_machine(Some(id.clone()), window, cx)))
        }).collect::<Vec<_>>();
        Some(div().flex().flex_wrap().items_center().gap(px(6.)).child(div().text_size(px(12.)).text_color(theme::muted()).child(web("custos_servidores_relatorio")))
            .children(chips)
            .when(on_count < all.len(), |el| el.child(Button::new("costs-machine-all").ghost().small().label(web("custos_todos"))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_machine(None, window, cx))))))
    }

    /// Lê `path` de uma máquina, repetindo a cada 3 s enquanto ela ainda lê o histórico (até ~5 min e só com a página aberta).
    /// Resposta de outra conexão ou de pedido já trocado é descartada.
    pub(super) fn read_machine(&mut self, m: Machine, path: &'static str, query: Vec<(String, String)>, tries: u32, read: MachineRead,
        cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&m.key) else {
            let error = self.machine_error(&m.key);
            (read.done)(self, read.seq, &m, Err(error), cx);
            return;
        };
        let (connection, sent) = (self.connection, query.clone());
        let task = self.runtime.spawn(async move {
            let sent: Vec<(&str, &str)> = sent.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            api.server_read(&[path], &sent, 120).await
        });
        cx.spawn(async move |this, cx| {
            // Tarefa que morreu ainda conta como resposta: sem ela a página ficaria carregando para sempre.
            let result = match task.await { Ok(result) => result.map_err(|e| Self::failure(&e)), Err(_) => Err(tr("connection_failed")) };
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || !(read.alive)(this, read.seq) { return; }
                match result {
                    Ok(v) if v.get("aquecendo") == Some(&Value::Bool(true)) => {
                        if tries >= WARM_TRIES || this.costs.view.is_none() {
                            (read.warm)(this, &m, None);
                            let error = web_with("custos_aquecendo", &[("maquina", m.label.clone())]);
                            (read.done)(this, read.seq, &m, Err(error), cx);
                        } else {
                            let count = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
                            (read.warm)(this, &m, Some((count("lidos"), count("total"))));
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(WARM_EVERY).await;
                                // A troca de servidor zera os números de pedido: só o `connection` separa esta espera da leitura nova.
                                let _ = this.update(cx, |this, cx| if this.connection == connection && (read.alive)(this, read.seq) {
                                    this.read_machine(m, path, query, tries + 1, read, cx)
                                });
                            }).detach();
                        }
                    }
                    Ok(v) => { (read.warm)(this, &m, None); (read.done)(this, read.seq, &m, Ok(v), cx); }
                    Err(error) => { (read.warm)(this, &m, None); (read.done)(this, read.seq, &m, Err(error), cx); }
                }
                cx.notify();
            });
        }).detach();
    }

    /// Abre a página de custos (atalho ou botão); chamada de novo com ela aberta, fecha.
    pub(super) fn toggle_costs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.costs.view.is_some() { self.close_costs(window, cx) } else { self.open_costs(window, cx) }
    }

    pub(super) fn open_costs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog { return; }
        self.close_pages(window, cx);
        self.close_popups();
        self.command_panel = false;
        self.show_costs_view(View::Costs, window, cx);
    }

    /// Troca entre Custos e Estatísticas de uso sem sair da página.
    pub(super) fn show_costs_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.costs.view = Some(view);
        self.costs.scroll.set_offset(point(px(0.), px(0.)));
        self.root_focus.focus(window, cx);
        match view {
            View::Costs => if self.costs.report.value.is_none() && !self.costs.report.loading { self.load_costs(false, cx) },
            View::Usage => self.usage_stats_opened(cx),
        }
        cx.notify();
    }

    pub(super) fn close_costs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.costs.view.take().is_some() {
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Esc: das Estatísticas volta a Custos; de Custos, à conversa.
    pub(super) fn costs_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.costs.view {
            Some(View::Costs) if self.costs.filters_open => { self.costs.filters_open = false; cx.notify(); true }
            Some(View::Usage) => { self.show_costs_view(View::Costs, window, cx); true }
            Some(View::Costs) => { self.close_costs(window, cx); true }
            None => false,
        }
    }

    /// Page Up/Down, Home e End rolam a página aberta sem o ponteiro, como numa página de documento.
    pub(super) fn costs_page_key(&mut self, event: &KeyDownEvent, window: &mut Window) -> bool {
        let Some(view) = self.costs.view else { return false };
        let m = &event.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift || self.search.open { return false; }
        let scroll = match view { View::Costs => &self.costs.scroll, View::Usage => &self.usage_stats.scroll };
        let (offset, max) = (scroll.offset(), scroll.max_offset());
        let page = (window.viewport_size().height - px(140.)).max(px(120.));
        let y = match event.keystroke.key.as_str() {
            "pagedown" => offset.y - page, "pageup" => offset.y + page, "home" => px(0.), "end" => -max.y,
            _ => return false,
        };
        scroll.set_offset(point(offset.x, y.clamp(-max.y, px(0.))));
        window.refresh();
        true
    }

    /// Limpa o estado de custos da conexão anterior sem disparar rede ainda (preserva qual aba está aberta).
    pub(super) fn reset_costs_connection(&mut self) {
        let (view, hidden, off) = (self.costs.view, self.costs.hidden.take(), self.costs.off.take());
        self.costs = Costs { view, hidden, off, ..Default::default() };
        self.usage_stats = Default::default();
    }

    /// Outra conexão: recarrega custos/uso apenas se a página estiver aberta e ainda não tiver iniciado carga nesta conexão.
    pub(super) fn costs_reconnected(&mut self, cx: &mut Context<Self>) {
        // Só para ver e fotografar no build de debug: HANGAR_NATIVE_OPEN=costs abre a página assim que o servidor conecta;
        // costs-renewal abre já desde a renovação da primeira conta do limite semanal.
        #[cfg(debug_assertions)]
        if self.costs.view.is_none() && matches!(std::env::var("HANGAR_NATIVE_OPEN").as_deref(), Ok("costs" | "costs-renewal")) {
            self.costs.view = Some(View::Costs);
        }
        match self.costs.view {
            Some(View::Costs) if !self.costs.report.loading && self.costs.report.value.is_none() => self.load_costs(false, cx),
            Some(View::Usage) => self.usage_stats_opened(cx),
            _ => {}
        }
    }

    fn load_costs(&mut self, fresh: bool, cx: &mut Context<Self>) {
        self.ensure_costs_prefs();
        let seq = self.costs.report.start();
        let machines = self.chosen_machines();
        (self.costs.parts, self.costs.pending, self.costs.warming, self.costs.partial) = (Vec::new(), machines.len(), Vec::new(), Partial::default());
        if machines.is_empty() { self.costs.report.finish(seq, Err(tr("connection_failed"))); }
        let mut query = self.period_query();
        if fresh { query.push(("fresco".into(), "true".into())); }
        let read = MachineRead { seq, alive: |this, seq| this.costs.report.seq == seq,
            warm: |this, m, progress| set_warming(&mut this.costs.warming, m, progress), done: Self::costs_part };
        for m in machines { self.read_machine(m, "costs", query.clone(), 0, read, cx); }
        // "Atualizar" e "Tentar de novo" releem as áreas também: a chave delas não muda numa nova tentativa.
        if fresh { self.costs.areas_key.clear(); }
        self.refresh_areas(cx);
        cx.notify();
    }

    /// Uma máquina respondeu: a tela passa a mostrar a soma de quem já respondeu, sem esperar a mais lenta.
    fn costs_part(&mut self, seq: u64, m: &Machine, result: Result<Value, String>, cx: &mut Context<Self>) {
        if seq != self.costs.report.seq { return; }
        let part = match result.and_then(|v| Report::parse(&v).map(|r| (self.applied_matches(&v), r))) {
            Ok((true, r)) => Part::Ok(r),
            Ok((false, r)) => Part::Mismatched(r.usd_brl),
            Err(error) => Part::Failed(error),
        };
        let every = self.report_machines().len();
        let c = &mut self.costs;
        c.parts.push(MachinePart { id: m.id.clone(), label: m.label.clone(), part });
        c.pending = c.pending.saturating_sub(1);
        c.partial = Partial::of(&c.parts);
        let done = c.pending == 0;
        if done || c.parts.iter().any(MachinePart::answered) {
            c.report.value = Some(all_failed(&c.parts).map_or_else(|| Ok(merge_costs(&c.parts)), Err));
            c.shown = seq;
            c.whole = done && c.partial.is_empty() && c.parts.len() == every;
        }
        c.report.loading = !done;
        // Com máquina fora do ar, o recorte dela não some: os projetos dela só não chegaram.
        if done && c.partial.failed.is_empty() { self.prune_filter(); }
        if done { self.refresh_areas(cx); self.load_week(cx); }
        cx.notify();
    }

    /// O recorte só vale para chaves que ainda existem no período carregado: trocar de 30 para 7 dias pode apagar o projeto.
    fn prune_filter(&mut self) {
        let Some(report) = self.costs.report.ok() else { return };
        let has_combos = !report.combos.is_empty();
        let exists = |dim: Dim, key: &str| if has_combos { report.combos.iter().any(|c| c.field(dim) == key) }
            else { report.list(dim).iter().any(|b| b.key == key) };
        let mut filter = self.costs.filter.clone();
        for dim in Dim::ALL {
            let kept: Vec<String> = filter.get(dim).iter().filter(|k| exists(dim, k)).cloned().collect();
            if kept.is_empty() { filter.lists.remove(&dim); } else { filter.lists.insert(dim, kept); }
        }
        if !has_combos { filter.sub = None; }
        self.costs.filter = filter;
        let dim = self.compare_dim(report);
        if let Some(list) = &mut self.costs.compared { list.retain(|k| exists(dim, k)); }
    }

    fn compare_dim(&self, _report: &Report) -> Dim {
        match self.costs.compare_dim {
            Some(Dim::Machine) if self.report_machines().len() < 2 => Dim::Provider,
            dim => dim.unwrap_or(Dim::Project),
        }
    }

    /// Áreas do código: o relatório de uso só recorta por projeto e modelo, e é pedido de novo quando esses mudam.
    fn refresh_areas(&mut self, cx: &mut Context<Self>) {
        let machines = self.chosen_machines();
        let (projects, models) = (self.costs.filter.get(Dim::Project).to_vec(), self.costs.filter.get(Dim::Model).to_vec());
        let ids: Vec<&str> = machines.iter().map(|m| m.id.as_str()).collect();
        let key = format!("{:?}|{}|{}|{}", self.period_query(), projects.join("\n"), models.join("\n"), ids.join("\n"));
        if key == self.costs.areas_key && (self.costs.areas.loading || self.costs.areas.value.is_some()) { return; }
        self.costs.areas_key = key;
        let seq = self.costs.areas.start();
        (self.costs.area_parts, self.costs.area_pending, self.costs.area_partial) = (Vec::new(), machines.len(), Partial::default());
        if machines.is_empty() { self.costs.areas.finish(seq, Err(web("custos_areas_erro"))); }
        let mut query = self.period_query();
        query.extend(projects.into_iter().map(|p| ("projeto".to_owned(), p)));
        query.extend(models.into_iter().map(|m| ("modelo".to_owned(), m)));
        let read = MachineRead { seq, alive: |this, seq| this.costs.areas.seq == seq, warm: |_, _, _| {}, done: Self::areas_part };
        for m in machines { self.read_machine(m, "uso", query.clone(), 0, read, cx); }
    }

    /// Áreas só saem quando todas as máquinas responderam; erro só se nenhuma respondeu.
    fn areas_part(&mut self, seq: u64, m: &Machine, result: Result<Value, String>, cx: &mut Context<Self>) {
        if seq != self.costs.areas.seq { return; }
        let in_period = result.as_ref().is_ok_and(|v| self.applied_matches(v));
        let part = result.ok().and_then(|v| match in_period {
            // Fora do período: respondeu, mas não soma.
            false => Some(Vec::new()),
            true => v.get("by_area").map_or(Some(Vec::new()), |list| serde_json::from_value::<Vec<Area>>(list.clone()).ok()),
        });
        let c = &mut self.costs;
        match &part {
            None => c.area_partial.failed.push(m.label.clone()),
            Some(_) if !in_period => c.area_partial.mismatched.push(m.label.clone()),
            Some(_) => {}
        }
        c.area_parts.push(part);
        c.area_pending = c.area_pending.saturating_sub(1);
        if c.area_pending == 0 {
            let value = if c.area_parts.iter().all(Option::is_none) { Err(web("custos_areas_erro")) } else { Ok(merge_areas(&c.area_parts)) };
            c.areas.finish(seq, value);
        }
        cx.notify();
    }

    /// O período no pedido; o da renovação leva o instante e a conta, traduzida em cada máquina.
    fn period_query(&self) -> Vec<(String, String)> {
        let mut query = vec![("period".to_owned(), self.costs.period.key().to_owned())];
        if let (Period::Renewal, Some(r)) = (self.costs.period, &self.costs.renewal) {
            query.extend([("inicio".to_owned(), r.start.to_string()), ("identidade".to_owned(), r.identity.clone())]);
        }
        query
    }

    /// A resposta é deste pedido: o servidor ecoa o período e, na renovação, o instante e a conta. Servidor antigo
    /// responde outro período e fica fora da soma.
    fn applied_matches(&self, v: &Value) -> bool {
        let applied = &v["applied"];
        if applied["period"].as_str() != Some(self.costs.period.key()) { return false; }
        match (self.costs.period, &self.costs.renewal) {
            (Period::Renewal, Some(r)) => applied["inicio"].as_f64() == Some(r.start) && applied["identidade"].as_str() == Some(r.identity.as_str()),
            _ => true,
        }
    }

    /// O botão de uma conta no limite semanal: a página inteira passa a contar dela a partir da renovação.
    pub(super) fn show_renewal(&mut self, renewal: Renewal, cx: &mut Context<Self>) {
        // O que está na tela é de outro recorte: não pode aparecer sob a faixa desta conta enquanto carrega.
        if self.costs.renewal.as_ref().is_none_or(|r| r.identity != renewal.identity || r.start != renewal.start) {
            self.costs.report.reset();
            self.costs.areas.reset();
        }
        self.costs.renewal = Some(renewal);
        self.costs.period = Period::Renewal;
        self.costs.hover_day = None;
        self.costs.scroll.set_offset(point(px(0.), px(0.)));
        self.load_costs(false, cx);
    }

    fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.costs.period == period && self.costs.report.value.is_some() { return; }
        if period != Period::Renewal { self.costs.renewal = None; }
        self.costs.period = period;
        self.costs.hover_day = None;
        self.load_costs(false, cx);
    }

    fn set_cut(&mut self, dim: Dim, values: Vec<String>, cx: &mut Context<Self>) {
        let cross = self.costs.report.ok().is_some_and(|r| !r.combos.is_empty());
        self.costs.filter.set(dim, values, cross);
        self.refresh_areas(cx);
        cx.notify();
    }

    /// Clique numa linha, aba ou item: marca ou desmarca a chave na lista da dimensão.
    fn toggle_cut(&mut self, dim: Dim, key: String, cx: &mut Context<Self>) {
        let mut values = self.costs.filter.get(dim).to_vec();
        if let Some(at) = values.iter().position(|k| *k == key) { values.remove(at); } else { values.push(key); }
        self.set_cut(dim, values, cx);
    }

    fn clear_cut(&mut self, layers_too: bool, cx: &mut Context<Self>) {
        self.costs.filter = Filter::default();
        if layers_too { self.costs.layers_mode.clear(); }
        self.refresh_areas(cx);
        cx.notify();
    }

    fn hidden_projects(&mut self) -> &mut HashSet<String> {
        self.ensure_costs_prefs();
        self.costs.hidden.get_or_insert_default()
    }

    fn set_hidden(&mut self, key: Option<String>, hide: bool, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.hidden_projects();
        match key { Some(key) => { if hide { hidden.insert(key); } else { hidden.remove(&key); } } None => hidden.clear() }
        self.save_costs_prefs("costs_hidden_not_saved", window, cx);
        cx.notify();
    }

    // ── Desenho ─────────────────────────────────────────────────────────────

    pub(super) fn render_costs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.costs.view {
            Some(View::Usage) => self.render_usage_stats(window, cx),
            _ => self.render_costs_page(window, cx),
        }
    }

    /// Cabeçalho das duas páginas: voltar, título e as ações dele à direita.
    pub(super) fn costs_header(&self, title: String, back: impl Fn(&mut Hangar, &mut Window, &mut Context<Hangar>) + 'static,
        actions: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        div().h(px(52.)).flex_shrink_0().px(px(16.)).flex().items_center().gap(px(10.)).border_b_1().border_color(theme::border())
            .child(Button::new("costs-back").ghost().small().icon(IconName::ArrowLeft).accessibility_label(tr("costs_back"))
                .tooltip(tr("costs_back"))
                .on_click(cx.listener(move |this, _, window, cx| back(this, window, cx))))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().flex_1())
            .children(actions)
            .child(chrome::kbd("Esc"))
    }

    fn render_costs_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let loading = self.costs.report.loading;
        let header = self.costs_header(web("nav_custos"), |this, window, cx| this.close_costs(window, cx), vec![
            Button::new("costs-usage").ghost().small().label(web("custos_ir_uso")).icon(IconName::ChartPie)
                .on_click(cx.listener(|this, _, window, cx| this.show_costs_view(View::Usage, window, cx))).into_any_element(),
            outline_pill("costs-refresh", Some(IconName::RefreshCw), web("custos_atualizar"), cx).loading(loading).disabled(loading)
                .on_click(cx.listener(|this, _, _, cx| this.load_costs(true, cx))).into_any_element(),
        ], cx);
        let width = window.viewport_size().width;
        // A seção à vista sai do desenho anterior; as marcas se refazem neste, só das seções que existem.
        let active = self.costs_section_active();
        for m in self.costs.marks.iter() { m.set(None); }
        let controls = self.render_controls(window, cx);
        let body = self.render_costs_body(width >= px(layout::TWO_COLUMNS), window, cx);
        // Só para fotografar no build de debug: HANGAR_NATIVE_COSTS_SCROLL=<px> rola a página uma vez, quando ela já for alta o bastante; =fim prende no fim, que cresce enquanto os cartões carregam.
        #[cfg(debug_assertions)]
        {
            static SCROLLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if let Ok(asked) = std::env::var("HANGAR_NATIVE_COSTS_SCROLL") {
                let max = f32::from(self.costs.scroll.max_offset().y);
                if asked == "fim" {
                    self.costs.scroll.set_offset(point(px(0.), px(-max)));
                    window.request_animation_frame();
                }
                let y = asked.parse::<f32>().ok().filter(|y| max >= *y);
                if let Some(y) = y.filter(|_| !SCROLLED.load(std::sync::atomic::Ordering::Relaxed) && !self.costs.report.loading) {
                    SCROLLED.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.costs.scroll.set_offset(point(px(0.), px(-y)));
                } else if !SCROLLED.load(std::sync::atomic::Ordering::Relaxed) { window.request_animation_frame(); }
            }
        }
        let rail = (width >= px(layout::WITH_RAIL)).then(|| { let (hints, foot) = self.rail_hints(); self.render_costs_rail(active, hints, foot, cx) });
        // O menu lateral marca a seção pela rolagem: cada giro da roda redesenha a página.
        let scroll = div().id("costs-scroll").flex_1().min_w_0().min_h_0().overflow_y_scroll().track_scroll(&self.costs.scroll)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(div().w_full().pl(px(16.)).pr(px(24.)).pt(px(20.)).pb(px(48.)).flex().flex_col().gap(px(16.)).child(body));
        page_frame(div().size_full().flex().flex_col().child(header).child(controls)
            .child(div().flex_1().min_h_0().flex().justify_center()
                .child(div().w_full().max_w(px(layout::PAGE)).h_full().min_h_0().flex().children(rail).child(scroll))))
    }

    /// A chave das animações da leitura atual, ou nada com movimento reduzido.
    pub(super) fn costs_motion(&self, cx: &App) -> Option<u64> { (!cx.reduce_motion()).then_some(self.costs.shown) }

    /// O que cada item do menu lateral mostra à direita e a linha de baixo dele.
    fn rail_hints(&self) -> (Vec<Hint>, [String; 3]) {
        let report = self.costs.report.ok();
        let rate = report.and_then(|r| r.usd_brl);
        let d = report.map(|r| self.derive(r));
        let muted = theme::muted();
        let text = |s: String| Hint::Text(s, muted);
        let renewal = self.costs.renewal.as_ref();
        let account = renewal.and_then(|r| self.week_account(&r.identity))
            .or_else(|| self.costs.week.as_ref().and_then(|w| w.as_ref().ok()).and_then(|v| v["contas"].get(0)));
        let hints = match (report, &d) {
            (Some(report), Some(d)) if report.totals.sessions > 0. => {
                let f = &d.focus;
                let entry = f.input + f.cache_read + f.cache_write;
                let spent_days = report.by_day.iter().filter(|b| b.cost > 0. || b.raw() > 0.).count();
                vec![
                    if d.unknown || d.empty_cut { Hint::None } else { text(money(f.cost, rate)) },
                    self.week_compare_hint().map_or(Hint::None, |(t, c)| Hint::Text(t, c)),
                    text(if renewal.is_some() { web_with("custos_menu_dias_de", &[("n", spent_days.min(7).to_string()), ("m", "7".into())]) }
                        else { web_with("custos_menu_dias_n", &[("n", spent_days.to_string())]) }),
                    if entry > 0. { text(web_with("custos_menu_cache_n", &[("pct", format!("{}%", dec(f.cache_read / entry * 100., 0)))])) } else { Hint::None },
                    text(web_with("custos_menu_projetos_n", &[("n", self.list_of(report, Dim::Project).len().to_string())])),
                    account.and_then(|a| a["pct"].as_f64()).map_or(Hint::None, |p| Hint::Bar((p / 100.) as f32)),
                    text(self.costs.compared.as_ref().map_or_else(|| self.list_of(report, self.compare_dim(report)).len().min(2), Vec::len).to_string()),
                    Hint::None,
                ]
            }
            _ => (0..8).map(|_| Hint::None).collect(),
        };
        let (chosen, all) = (self.chosen_machines().len(), self.report_machines().len());
        let machines = (all > 1).then(|| web_with("custos_menu_maquinas", &[("n", chosen.to_string()), ("m", all.to_string())]));
        let foot = match renewal {
            Some(r) => [web("custos_menu_vendo_rotulo"), r.label.clone(), web_with("custos_menu_desde", &[("quando", week::day_time(r.start))])],
            None => [web("custos_menu_vendo_rotulo"), self.costs.period.label(), String::new()],
        };
        let foot = match machines { Some(m) if foot[2].is_empty() => [foot[0].clone(), foot[1].clone(), m], Some(m) => [foot[0].clone(), foot[1].clone(), format!("{} · {m}", foot[2])], None => foot };
        (hints, foot)
    }

    fn render_costs_body(&mut self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rate = self.costs.report.ok().and_then(|r| r.usd_brl);
        let mut page = div().flex().flex_col().gap(px(16.));
        let warming: Vec<Div> = self.costs.warming.iter().map(warming_note).collect();
        let report = match &self.costs.report.value {
            None => return page.children(warming).child(loading_state()),
            Some(Err(error)) => return page.children(warming).child(error_state(error.clone(), cx.listener(|this, _, _, cx| this.load_costs(true, cx)))),
            Some(Ok(report)) => report.clone(),
        };
        let multi = self.report_machines().len() > 1;
        let d = self.derive(&report);
        page = page.children(warming);
        if self.costs.pending > 0 && multi {
            page = page.child(hint_text(web_with("custos_carregando_maquinas", &[("n", self.costs.pending.to_string())])));
        }
        page = page.children(self.unknown_note(&report, &d));
        // Com dados, o aviso fica no resumo; sem eles, aqui: a máquina que falhou pode ser a que tem o uso todo.
        if !self.costs.partial.is_empty() && report.totals.sessions == 0. {
            page = page.child(partial_bar("costs-partial-retry", &self.costs.partial, cx.listener(|this, _, _, cx| this.load_costs(true, cx)), cx));
        }
        let marks = self.costs.marks.clone();
        let (seq, animate) = (self.costs.shown, !cx.reduce_motion());
        let motion = self.costs_motion(cx);
        let week = layout::mark(self.render_week_compare(rate, cx), &marks, Section::Week);
        let limit = layout::mark(self.render_week(cx), &marks, Section::Limit);
        if report.totals.sessions == 0. {
            return page.child(empty_state(web("custos_sem_dados_periodo"))).child(week).child(limit);
        }
        let summary = layout::mark(self.render_summary(&report, &d, rate, cx), &marks, Section::Summary);
        let tokens = self.render_tokens(&report, &d, rate, cx);
        let daily = layout::mark(self.render_daily(&report, &d, rate, window, cx), &marks, Section::Daily);
        let spend = layout::mark(layout::column(vec![self.render_dollar(&d, rate, motion), self.render_cache(&report, &d, rate, cx)]), &marks, Section::Where);
        let who = layout::mark(self.render_who(&report, &d, rate, multi, cx), &marks, Section::Who);
        let areas = self.render_areas(rate, motion, cx);
        let compare = layout::mark(self.render_compare(&report, &d, rate, multi, cx), &marks, Section::Compare);
        let method = layout::mark(self.render_method(&report, &d, rate, cx), &marks, Section::Method);
        let rows = [
            layout::grid_row(wide, layout::column(vec![summary]), layout::column(vec![tokens])),
            week,
            layout::grid_row(wide, layout::column(vec![daily]), spend),
            layout::grid_row(wide, layout::column(vec![who]), layout::column(vec![limit, areas])),
            layout::grid_row(wide, layout::column(vec![compare]), layout::column(vec![method])),
        ];
        page.children(rows.into_iter().enumerate().map(|(i, row)| layout::enter(row, seq, i, animate)))
    }

    fn derive(&self, report: &Report) -> Derived {
        let filter = &self.costs.filter;
        let has_combos = !report.combos.is_empty();
        let filtering = filter.active();
        let cut = filtered(&report.combos, filter);
        let focus = if has_combos { sum(&cut) } else {
            Dim::ALL.iter().find(|d| !filter.get(**d).is_empty())
                .and_then(|d| report.list(*d).iter().find(|b| b.key == filter.get(*d)[0]).cloned())
                .unwrap_or_else(|| report.totals.clone())
        };
        let sub_cost = if has_combos && filter.sub.is_none() { sum(&cut.iter().copied().filter(|c| c.subagente).collect::<Vec<_>>()).cost } else { 0. };
        let free_only = has_combos && !cut.is_empty() && focus.cost == 0. && focus.raw() > 0. && cut.iter().all(|c| c.free());
        let rates = report.rates_by_model();
        let (without_cache, equivalent) = if has_combos && filtering { (without_cache(&cut, &rates), equivalent(&cut, &rates)) }
            else { (report.custo_sem_cache, report.equivalente_cobrado) };
        Derived {
            unknown: focus.unknown() && !free_only,
            empty_cut: has_combos && filtering && cut.is_empty(),
            cache_source: if has_combos { focus.clone() } else { report.totals.clone() },
            has_combos, filtering, focus, sub_cost, free_only, without_cache, equivalent, rates,
        }
    }

    /// A lista de uma dimensão já no recorte completo (com o filtro dela): é o que os painéis mostram.
    fn list_of(&self, report: &Report, dim: Dim) -> Vec<Bucket> {
        if report.combos.is_empty() { report.list(dim).to_vec() } else { group(&filtered(&report.combos, &self.costs.filter), dim) }
    }

    /// O que o seletor de uma dimensão oferece: cruzado com os outros filtros, nunca com o próprio, e o que está
    /// marcado continua na lista mesmo sem sobrar nada dele.
    fn options_of(&self, report: &Report, dim: Dim) -> Vec<Bucket> {
        // Máquina sai do total de cada uma, não do cruzamento: a que respondeu sem detalhamento ficaria impossível de escolher.
        if report.combos.is_empty() || dim == Dim::Machine { return report.list(dim).to_vec(); }
        let mut list = group(&filtered(&report.combos, &self.costs.filter.without(dim)), dim);
        for key in self.costs.filter.get(dim) {
            if !list.iter().any(|b| &b.key == key) { list.push(Bucket::zero(key)); }
        }
        list
    }

    fn provider_name(report: &Report, key: &str) -> String {
        let name = report.by_provider.iter().find(|b| b.key == key).and_then(|b| b.label.clone()).unwrap_or_else(|| key.to_owned());
        let cli = if key.starts_with("anthropic:") { source_name("claude") } else if key.starts_with("codex:") { source_name("codex") } else { String::new() };
        if !cli.is_empty() && !name.starts_with(&format!("{cli} · ")) { format!("{cli} · {name}") } else { name }
    }

    fn name_of(report: &Report, dim: Dim, key: &str) -> String {
        match dim { Dim::Provider => Self::provider_name(report, key), Dim::Project => project_label(key), Dim::Source => source_name(key),
            Dim::Model => key.to_owned(),
            Dim::Machine => report.by_machine.iter().find(|b| b.key == key).and_then(|b| b.label.clone()).unwrap_or_else(|| key.to_owned()) }
    }

    /// "N sessões · M subagentes", seguindo os três estados do filtro de subagente.
    fn sessions_text(&self, has_combos: bool, b: &Bucket) -> String {
        let (n, word) = (b.sessions, |n: f64, one: &str, many: &str| format!("{} {}", dec(n, 0), web(if n == 1. { one } else { many })));
        match (has_combos, self.costs.filter.sub) {
            (true, Some(false)) => word(n, "sessao_singular", "lista_sessoes_plural"),
            (true, Some(true)) => word(n, "custos_subagente", "custos_subagentes"),
            (true, None) if b.subagentes > 0. => format!("{} · {}", word(n - b.subagentes, "sessao_singular", "lista_sessoes_plural"),
                word(b.subagentes, "custos_subagente", "custos_subagentes")),
            _ => word(n, "custos_sessao_ou_subagente", "custos_sessoes_e_subagentes"),
        }
    }

    /// Os filtros finos, no painel que abre do botão Filtrar.
    fn render_filters(&self, report: &Report, multi: bool, cx: &mut Context<Self>) -> Div {
        let has_combos = !report.combos.is_empty();
        let rate = report.usd_brl;
        const FIELD: f32 = 257.;
        let mut row = div().flex().flex_wrap().gap_x(px(12.)).gap_y(px(10.));
        for dim in Dim::shown(multi) {
            let options = self.options_of(report, dim);
            let selected = self.costs.filter.get(dim).to_vec();
            let all = web_with(if matches!(dim, Dim::Source | Dim::Machine) { "custos_todas_n" } else { "custos_todos_n" }, &[("n", options.len().to_string())]);
            let shown = match selected.len() {
                0 => all.clone(),
                1 => Self::name_of(report, dim, &selected[0]),
                n => web_with("uso_n_de_m", &[("n", n.to_string()), ("m", options.len().to_string())]),
            };
            let items: Vec<(String, String, String, bool)> = options.iter().map(|b| {
                let free = dim == Dim::Model && b.cost == 0. && (is_free(&b.key) || b.free());
                let hint = if free { web("custos_gratis") } else if dim == Dim::Model && b.cost == 0. && !report.rates.iter().any(|r| r.model == b.key) {
                    web("custos_sem_tarifa")
                } else if b.unknown() { "—".into() } else { money(b.cost, rate) };
                (b.key.clone(), Self::name_of(report, dim, &b.key), hint, selected.contains(&b.key))
            }).collect();
            let this = cx.entity().downgrade();
            let button = self.filter_field(format!("costs-filter-{}", dim.id()), shown, cx).w(px(FIELD))
                .accessibility_label(dim.name())
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let pick = |values: Option<String>| {
                        let this = this.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |this, cx| match values.clone() {
                                Some(key) => this.toggle_cut(dim, key, cx),
                                None => this.set_cut(dim, Vec::new(), cx),
                            });
                        }
                    };
                    let mut menu = sidebar::menu_style(menu).min_w(px(300.)).max_w(px(460.)).max_h(px(420.)).scrollable(true)
                        .item(PopupMenuItem::new(all.clone()).checked(items.iter().all(|i| !i.3)).on_click(pick(None)))
                        .separator();
                    for (key, name, hint, on) in items.clone() {
                        menu = menu.item(PopupMenuItem::element(move |_, _| div().w_full().flex().items_center().gap(px(12.))
                                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                .child(div().flex_shrink_0().text_color(theme::muted()).child(hint.clone())))
                            .checked(on).on_click(pick(Some(key))));
                    }
                    menu
                });
            row = row.child(field(dim.name(), button.into_any_element()));
        }
        let (chosen, all) = (self.chosen_machines().len(), self.report_machines().len());
        if all > 1 {
            let machines = self.filter_field("costs-machines".into(), web_with("uso_n_de_m", &[("n", chosen.to_string()), ("m", all.to_string())]), cx).w(px(FIELD))
                .accessibility_label(web("custos_servidores_relatorio"))
                .on_click(cx.listener(|this, _, _, cx| { this.costs.show_machines = !this.costs.show_machines; cx.notify(); }));
            row = row.child(field(web("custos_servidores_relatorio"), machines.into_any_element()));
        }
        let default_layers = self.costs.layers_off == default_layers(&self.costs.layers_mode);
        div().w(px(560.)).p(px(16.)).flex().flex_col().gap(px(12.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(web("custos_recortar_pagina")))
            .child(row).children(self.machine_chips(cx))
            .when(has_combos, |el| {
                let sub = pills("costs-sub", &[web("custos_tudo"), web("custos_so_conversa"), web("custos_so_subagente")],
                    match self.costs.filter.sub { None => 0, Some(false) => 1, Some(true) => 2 }, 3, String::new(),
                    |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.filter.sub = [None, Some(false), Some(true)][n]; cx.notify(); }, cx);
                el.child(field(web("custos_subagente"), div().flex().child(sub).into_any_element()))
            })
            .child(div().flex().items_center().justify_between().pt(px(12.)).border_t_1().border_color(theme::border())
                .child(Button::new("costs-clear").ghost().small().rounded(px(16.)).label(web("custos_limpar_filtros"))
                    .disabled(!self.costs.filter.active() && default_layers)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_cut(true, cx))))
                .child(Button::new("costs-filters-apply").primary().small().h(px(32.)).px(px(14.)).rounded(px(16.)).label(web("custos_ver_resultado"))
                    .on_click(cx.listener(|this, _, _, cx| { this.costs.filters_open = false; cx.notify(); }))))
    }

    fn filter_field(&self, id: String, shown: String, cx: &App) -> Button {
        Button::new(SharedString::from(id)).custom(ButtonCustomVariant::new(cx).color(theme::raised()).foreground(theme::body_text())
                .hover(theme::hover()).active(theme::hover()))
            .small().h(px(34.)).px(px(10.)).rounded(px(8.)).border_1().border_color(theme::border())
            .child(div().w_full().flex().items_center().gap(px(6.)).text_size(px(13.))
                .child(div().flex_1().min_w_0().truncate().text_left().child(shown))
                .child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
    }

    fn cut_description(&self, report: &Report) -> String {
        let filter = &self.costs.filter;
        Dim::ALL.iter().filter(|d| !filter.get(**d).is_empty())
            .map(|d| format!("{} {}", d.name(), filter.get(*d).iter().map(|k| Self::name_of(report, *d, k)).collect::<Vec<_>>().join(", ")))
            .chain(filter.sub.map(|s| web(if s { "custos_so_subagente" } else { "custos_so_conversa" })))
            .collect::<Vec<_>>().join(" · ")
    }

    /// O recorte ativo, uma marca por escolha com o X que a tira.
    fn render_cut_line(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let mut chips: Vec<Div> = Vec::new();
        for dim in Dim::ALL {
            for key in self.costs.filter.get(dim) {
                let label = format!("{}: {}", dim.name(), Self::name_of(report, dim, key));
                let key = key.clone();
                chips.push(chip(format!("costs-cut-{}-{key}", dim.id()), label, cx.listener(move |this, _, _, cx| this.toggle_cut(dim, key.clone(), cx)), cx));
            }
        }
        if let Some(sub) = self.costs.filter.sub {
            chips.push(chip("costs-cut-sub".into(), web(if sub { "custos_so_subagente" } else { "custos_so_conversa" }),
                cx.listener(|this, _, _, cx| { this.costs.filter.sub = None; cx.notify(); }), cx));
        }
        div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
            .child(web("custos_recorte_inicio")).children(chips)
            .child(Button::new("costs-cut-clear").ghost().xsmall().label(web("custos_tirar_recorte"))
                .on_click(cx.listener(|this, _, _, cx| this.clear_cut(false, cx))))
            .when(report.combos.is_empty(), |el| el.child(hint_text(web("custos_recorte_parcial"))))
    }

    fn render_source_tabs(&self, report: &Report, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.costs.filter.get(Dim::Source).to_vec();
        let keys: Vec<Bucket> = self.options_of(report, Dim::Source);
        let options = std::iter::once((web("custos_todas_fontes"), selected.is_empty(), String::new())).chain(keys.iter().map(|b| (source_name(&b.key), selected.contains(&b.key),
            format!("{}: {} / {}", web("custos_entrada_saida"), tok(b.input + b.cache_write), tok(b.output))))).collect();
        multi_pills("costs-src", options, move |this: &mut Hangar, n, _: &mut Window, cx| match n.checked_sub(1).and_then(|i| keys.get(i)) {
            Some(b) => this.toggle_cut(Dim::Source, b.key.clone(), cx),
            None => this.set_cut(Dim::Source, Vec::new(), cx),
        }, cx)
    }

    fn unknown_models(&self, report: &Report) -> Vec<String> {
        let cut = filtered(&report.combos, &self.costs.filter);
        report.sem_tarifa.iter().filter(|m| !is_free(m)).filter(|m| report.combos.is_empty() || cut.iter().any(|c| &c.model == *m)).cloned().collect()
    }

    fn unknown_note(&self, report: &Report, _d: &Derived) -> Option<Div> {
        let unknown = self.unknown_models(report);
        (!unknown.is_empty()).then(|| note_box(web_with("custos_estimativa_incompleta", &[("n", unknown.len().to_string())]), theme::warning()))
    }

    /// Gasto diário (em dinheiro) do recorte atual: a fonte da previsão do mês. Sem detalhamento, o `by_day` é do
    /// período inteiro e não serve a um recorte.
    fn daily_cost(&self, report: &Report, d: &Derived) -> Option<Vec<(String, f64)>> {
        if d.has_combos {
            Some(filtered(&report.combos, &self.costs.filter).into_iter().map(|c| (c.dia.clone(), c.cost)).collect())
        } else if self.costs.filter.active() { None } else { Some(report.by_day.iter().map(|b| (b.key.clone(), b.cost)).collect()) }
    }

    fn forecast(&self, report: &Report, d: &Derived) -> Option<Forecast> {
        use chrono::Datelike;
        let today = chrono::Local::now().date_naive();
        let previous = (today.with_day(1)? - chrono::Duration::days(1)).with_day(1)?;
        let all = self.costs.period == Period::All;
        // A média é de 7 dias e o "até hoje" soma o mês desde o dia 1: o período carregado precisa cobrir os dois.
        let days = self.costs.period.days();
        if !all && (days < 7. || today.day() as f64 > days) { return None; }
        let covered = all || today - chrono::Duration::days(days as i64 - 1) <= previous;
        let f = month_forecast(&self.daily_cost(report, d)?, today, covered)?;
        (f.projected > 0.).then_some(f)
    }

    /// O acumulado do mês e a projeção tracejada até o fim dele; a linha pontilhada é o mês passado inteiro.
    fn forecast_chart(&self, f: &Forecast, cx: &mut Context<Self>) -> AnyElement {
        let (cumulative, dim, projected, last) = (f.cumulative.clone(), f.days_in_month, f.projected, f.last_month);
        let top = projected.max(last.unwrap_or(0.)) * 1.08;
        let animate = !cx.reduce_motion();
        let plot = move |t: f32| {
            let (cumulative, last) = (cumulative.clone(), last);
            canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let x = |day: usize| (day as f32 - 1.) / (dim.max(2) - 1) as f32 * w;
                let y = |v: f64| h - (v / top) as f32 * (h - 4.);
                let at = |day: usize, v: f64| bounds.origin + point(px(x(day)), px(y(v)));
                if let Some(last) = last {
                    let mut line = PathBuilder::stroke(px(1.)).dash_array(&[px(2.), px(4.)]);
                    line.move_to(at(1, last));
                    line.line_to(at(dim as usize, last));
                    if let Ok(path) = line.build() { window.paint_path(path, theme::muted()); }
                }
                let shown = ((cumulative.len() as f32 * t).ceil() as usize).clamp(1, cumulative.len());
                let mut area = PathBuilder::fill();
                area.move_to(at(1, 0.));
                for (i, v) in cumulative.iter().take(shown).enumerate() { area.line_to(at(i + 1, *v)); }
                area.line_to(at(shown, 0.));
                area.close();
                if let Ok(path) = area.build() { window.paint_path(path, theme::accent().alpha(0.14 * t)); }
                let mut path = PathBuilder::stroke(px(2.));
                path.move_to(at(1, cumulative[0]));
                for (i, v) in cumulative.iter().take(shown).enumerate().skip(1) { path.line_to(at(i + 1, *v)); }
                if let Ok(path) = path.build() { window.paint_path(path, theme::accent()); }
                if t >= 1. {
                    let today = cumulative.len();
                    let mut dashed = PathBuilder::stroke(px(2.)).dash_array(&[px(4.), px(4.)]);
                    dashed.move_to(at(today, cumulative[today - 1]));
                    dashed.line_to(at(dim as usize, projected));
                    if let Ok(path) = dashed.build() { window.paint_path(path, theme::accent()); }
                    window.paint_quad(fill(Bounds::centered_at(at(dim as usize, projected), size(px(7.), px(7.))), theme::accent()).corner_radii(px(3.5)));
                }
            }).size_full()
        };
        let chart = div().relative().h(px(56.)).w_full();
        let chart = if animate {
            chart.with_animation(SharedString::from(format!("costs-forecast-{}", self.costs.shown)),
                Animation::new(Duration::from_millis(1100)).with_easing(crate::motion::ease_out), move |el, t| el.child(plot(t))).into_any_element()
        } else { chart.child(plot(1.)).into_any_element() };
        chart
    }

    /// O limite semanal sai da máquina ativa, que soma as outras do `peers.json` dela.
    fn load_week(&mut self, cx: &mut Context<Self>) {
        if self.costs.week_loading { return; }
        self.costs.week_loading = true;
        self.server_get(vec!["costs".into(), "week".into()], Vec::new(), 60, cx, |this, result, cx| {
            this.costs.week_loading = false;
            this.costs.week = Some(match result {
                Ok(v) => Ok(v),
                Err(error) => Err(Self::failure(&error)),
            });
            // Só para fotografar no build de debug: HANGAR_NATIVE_COSTS_WEEK=tokens|media|limite abre a comparação assim.
            #[cfg(debug_assertions)]
            match std::env::var("HANGAR_NATIVE_COSTS_WEEK").as_deref() {
                Ok("tokens") => this.costs.wk_unit = Some(week_compare::Unit::Tokens),
                Ok("media") => this.costs.wk_pick = usize::MAX,
                Ok("limite") => this.costs.compare_limit = true,
                _ => {}
            }
            #[cfg(debug_assertions)]
            if this.costs.renewal.is_none() && std::env::var("HANGAR_NATIVE_OPEN").as_deref() == Ok("costs-renewal") {
                let first = this.costs.week.as_ref().and_then(|w| w.as_ref().ok()).and_then(|v| v["contas"].get(0).cloned());
                if let Some(a) = first { this.show_renewal(week::renewal_of(&a), cx); }
            }
            cx.notify();
        });
    }

    fn kpi_tiles(&self, report: &Report, d: &Derived, rate: Option<f64>) -> Vec<Tile> {
        let f = &d.focus;
        let dash = d.unknown || d.empty_cut;
        let m1 = |v: f64| if dash { "—".to_owned() } else { money(v, rate) };
        let m2 = |v: f64| if dash { "—".to_owned() } else { money2(v, rate) };
        let raw = f.raw();
        let entry = f.input + f.cache_read + f.cache_write;
        let saved = d.without_cache - f.cost;
        let economy = if d.filtering && !d.has_combos { ("—".to_owned(), web("custos_so_total_periodo"), String::new()) }
            else if d.empty_cut { ("—".to_owned(), web("custos_sem_dados_recorte_short"), String::new()) }
            else { (m1(saved), web_with("custos_abaixo_preco_cheio", &[("n",
                if d.without_cache > 0. { dec(100. - f.cost / d.without_cache * 100., 0) } else { "0".into() })]), m2(saved)) };
        let exact = |n: f64| format!("{} {}", dec(n, 0), web("ctx_tokens"));
        let tile = |label: &str, value: String, foot: String, tip: String, color: Option<Hsla>| Tile { label: web(label), value, foot, tip, color };
        vec![
            tile("custos_ladrilho_entrou", format!("{} / {}", tok(f.input + f.cache_write), tok(f.output)),
                format!("{} / {}", m1(f.cost_input + f.cost_cache_write), m1(f.cost_output)),
                format!("{}\n{} / {}\n{} / {}", web("custos_entrada_saida_pe"), exact(f.input + f.cache_write), exact(f.output),
                    m2(f.cost_input + f.cost_cache_write), m2(f.cost_output)), None),
            tile("custos_ladrilho_passou", tok(raw), web_with("custos_ladrilho_passou_pe", &[("pct", pct(f.cache_read, raw))]),
                format!("{}\n{}", web_with("custos_tokens_processados_pe", &[("relidos", tok(f.cache_read)), ("pct", pct(f.cache_read, raw))]), exact(raw)), None),
            tile("custos_ladrilho_reuso", pct(f.cache_read, entry),
                if f.cache_write > 0. { web_with("custos_ladrilho_reuso_pe", &[("x", dec(f.cache_read / f.cache_write, 0))]) } else { String::new() },
                exact(f.cache_read), None),
            tile("custos_economia_cache", economy.0, economy.1, economy.2, Some(theme::success())),
            tile("custos_custo_por_milhao", if raw > 0. { m1(f.cost / raw * 1e6) } else { "—".into() },
                if f.fresh() > 0. { web_with("custos_ladrilho_milhao_pe", &[("valor", m1(f.cost / f.fresh() * 1e6))]) } else { String::new() }, String::new(), None),
            if report.cache_detailed {
                tile("custos_cache_perdido", m1(f.custo_regravado), web_with("custos_ladrilho_perdido_pe", &[("tokens", tok(f.regravado))]),
                    format!("{}\n{} · {}", web("custos_cache_perdido_ajuda"), m2(f.custo_regravado), exact(f.regravado)), Some(theme::danger()))
            } else { tile("custos_cache_perdido", "—".into(), web("custos_cache_sem_dado"), String::new(), None) },
        ]
    }

    /// O agrupamento valendo: sem detalhamento só o tipo de token, e máquina só com mais de uma.
    fn daily_group(&self, d: &Derived) -> Group {
        match self.costs.group {
            _ if !d.has_combos => Group::Kind,
            Group::Machine if self.report_machines().len() < 2 => Group::Kind,
            g => g,
        }
    }

    /// Camadas do gráfico diário: os tipos de token, ou as quatro maiores do agrupamento e o resto junto.
    fn daily_layers(&self, report: &Report, by: Group) -> Vec<(String, String, Hsla)> {
        let Some(dim) = by.dim() else { return Kind::ALL.iter().map(|k| (k.id().to_owned(), k.label(), k.color())).collect() };
        let list = group(&filtered(&report.combos, &self.costs.filter), dim);
        let metric = self.costs.daily;
        let mut ranked: Vec<&Bucket> = list.iter().collect();
        ranked.sort_by(|a, b| b.value(metric).total_cmp(&a.value(metric)));
        let mut layers: Vec<(String, String, Hsla)> = ranked.iter().take(4).enumerate().map(|(i, b)| {
            let color = if dim == Dim::Source { source_tint(&b.key) } else { tint(i + 1) };
            (b.key.clone(), Self::name_of(report, dim, &b.key), color)
        }).collect();
        if ranked.len() > 4 { layers.push((OTHERS.to_owned(), web("uso_area_outros"), theme::border_strong())); }
        layers
    }

    /// Série diária: um balde por dia, com o valor de cada camada; dia parado entra zerado.
    fn daily_series(&self, report: &Report, d: &Derived, by: Group, layers: &[(String, String, Hsla)]) -> Vec<DaySeries> {
        let metric = self.costs.daily;
        let per_kind = |b: &Bucket| Kind::ALL.iter().map(|k| (k.id().to_owned(), if metric == Metric::Tokens { b.tokens_of(*k) } else { b.cost_of(*k) })).collect();
        let mut days: BTreeMap<String, (Bucket, HashMap<String, f64>)> = BTreeMap::new();
        if d.has_combos {
            let cut = filtered(&report.combos, &self.costs.filter);
            let mut by_day: BTreeMap<&str, Vec<&Combo>> = BTreeMap::new();
            for c in cut { by_day.entry(c.dia.as_str()).or_default().push(c); }
            for (day, rows) in by_day {
                let bucket = Bucket { key: day.to_owned(), ..sum(&rows) };
                let values = match by.dim() {
                    None => per_kind(&bucket),
                    Some(dim) => {
                        let mut values: HashMap<String, f64> = HashMap::new();
                        for b in group(&rows, dim) {
                            let key = if layers.iter().any(|l| l.0 == b.key) { b.key.clone() } else { OTHERS.to_owned() };
                            *values.entry(key).or_default() += b.value(metric);
                        }
                        values
                    }
                };
                days.insert(day.to_owned(), (bucket, values));
            }
        } else {
            for b in &report.by_day { days.insert(b.key.clone(), (b.clone(), per_kind(b))); }
        }
        let (Some(first), Some(last)) = (days.keys().next().cloned(), days.keys().next_back().cloned()) else { return Vec::new() };
        days_between(&first, &last, 1).into_iter().map(|day| {
            let (bucket, values) = days.remove(&day).unwrap_or_else(|| (Bucket::zero(&day), HashMap::new()));
            (day, bucket, values)
        }).collect()
    }

    fn render_daily(&mut self, report: &Report, d: &Derived, rate: Option<f64>, window: &Window, cx: &mut Context<Self>) -> Div {
        let by = self.daily_group(d);
        let layers = self.daily_layers(report, by);
        let by_kind = by == Group::Kind;
        let mode = format!("{}-{}", by.id(), if self.costs.daily == Metric::Tokens { "tokens" } else { "cost" });
        // Trocou o que a legenda lista: volta ao padrão do modo (o cache lido nasce desligado em tokens).
        if self.costs.layers_mode != mode { self.costs.layers_off = default_layers(&mode); self.costs.layers_mode = mode.clone(); }
        let metric = self.costs.daily;
        let fmt = move |v: f64| if metric == Metric::Tokens { tok(v) } else { money(v, rate) };
        let fmt2 = move |v: f64| if metric == Metric::Tokens { tok(v) } else { money2(v, rate) };
        let visible: Vec<(String, String, Hsla)> = layers.iter().filter(|l| !self.costs.layers_off.contains(&l.0)).cloned().collect();
        let series = self.daily_series(report, d, by, &layers);
        let days = self.with_renewal_days(series);
        let columns: Vec<DayColumn> = days.into_iter().map(|(day, bucket, values, later)| {
            let segs: Vec<DaySeg> = visible.iter().map(|(id, label, color)| DaySeg { label: label.clone(), value: values.get(id).copied().unwrap_or(0.), color: *color,
                kind: Kind::ALL.into_iter().find(|k| by_kind && k.id() == id.as_str()) }).filter(|s| s.value > 0.).collect();
            let total = segs.iter().map(|s| s.value).sum();
            DayColumn { day, bucket, segs, total, later }
        }).collect();
        let renewal = self.costs.renewal.as_ref().map(|r| r.start);
        // A % é da conta inteira: ao lado do valor de um recorte ela diria outra coisa.
        let whole = !d.filtering && self.costs.whole && self.costs.layers_off.is_subset(&default_layers(&mode));
        // Conta que renovou com a página aberta já fala de outra semana; o reset do Codex varia alguns segundos entre leituras.
        let shares = self.costs.renewal.as_ref().filter(|_| whole).and_then(|r| self.week_account(&r.identity)
                .filter(|a| a["inicio_ts"].as_f64().is_some_and(|start| (start - r.start).abs() < 3600.)))
            .map(|a| week_compare::day_shares(a, chrono::Utc::now().timestamp() as f64)).unwrap_or_default();

        let symbol = currency_value(1., rate).0.to_owned();
        let metric_seg = pills("costs-daily-metric", &[web("ctx_tokens"), symbol], (metric == Metric::Cost) as usize, 2, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| {
                this.costs.daily = if n == 1 { Metric::Cost } else { Metric::Tokens };
                this.costs.hover_day = None;
                cx.notify();
            }, cx);
        let mut hint = renewal.map_or_else(|| web("custos_dia_dica"), |start| web_with("custos_dia_dica_renovacao", &[("dia", week::weekday_long(start))]));
        if metric == Metric::Tokens && by_kind { hint.push(' '); hint.push_str(&web("custos_cache_lido_desligado")); }
        if d.filtering && !d.has_combos { hint.push(' '); hint.push_str(&web("custos_ressalva_periodo_inteiro")); }
        let groups: Vec<Group> = Group::ALL.into_iter().filter(|g| *g != Group::Machine || self.report_machines().len() > 1).collect();
        let names: Vec<String> = groups.iter().map(|g| if *g == Group::Source { g.label() } else { g.label().to_lowercase() }).collect();
        let group_seg = pills("costs-daily-group", &names, groups.iter().position(|g| *g == by).unwrap_or(0), if d.has_combos { groups.len() } else { 1 },
            web("custos_sem_detalhamento"),
            move |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.group = groups[n]; this.costs.hover_day = None; cx.notify(); }, cx);
        let layer_count = layers.len();
        let legend = div().flex().flex_wrap().gap(px(6.)).children(layers.iter().map(|(id, label, color)| {
            let (id, on) = (id.clone(), !self.costs.layers_off.contains(id));
            Button::new(SharedString::from(format!("costs-layer-{id}"))).ghost().xsmall().rounded(px(12.)).aria_selected(on)
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::body_text()).when(!on, |el| el.opacity(0.4))
                    .child(swatch(*color)).child(label.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let off = &mut this.costs.layers_off;
                    if !off.remove(&id) { off.insert(id.clone()); }
                    if off.len() == layer_count { off.clear(); }
                    cx.notify();
                }))
        }));

        let head = div().flex().flex_wrap().items_start().justify_between().gap(px(12.))
            .child(panel_head(web("custos_menu_dia"), Some(hint)).min_w(px(240.)))
            .child(div().flex().flex_wrap().gap(px(8.)).child(group_seg).child(metric_seg));
        let body = panel().gap(px(12.)).child(head);
        if columns.is_empty() { return body.child(empty_state(web("custos_sem_dados_recorte"))); }

        let n = columns.len();
        // Poucos dias leem-se pela coluna e pelo rótulo de cada uma; muitos precisam da régua ao lado.
        let few = n <= 14;
        let max = columns.iter().map(|c| c.total).fold(0., f64::max);
        let max = if max > 0. { max } else { 1. };
        let nice = 10f64.powf(max.log10().floor());
        let step = if max / nice > 5. { nice * 2. } else if max / nice > 2. { nice } else { nice / 2. };
        let top = if few { max } else { (max / step).ceil() * step };
        let lines: Vec<f64> = if few { Vec::new() } else { (0..).map(|i| i as f64 * step).take_while(|g| *g <= top + 1e-9).collect() };
        let plot_w = (layout::main_card_width(f32::from(window.viewport_size().width)) - if few { 0. } else { 56. }).max(280.);
        let every = (n as f32 / (plot_w / 52.).floor().max(3.)).ceil().max(1.) as usize;
        // Sem largura para o valor em cima da coluna, ele fica só no balão.
        let tagged = few && plot_w / n as f32 >= 76.;
        // Dia de modelo sem tarifa não custou zero: não se sabe quanto foi.
        let unpriced = |b: &Bucket| metric == Metric::Cost && b.unknown() && !d.free_only;
        let headroom = if tagged { 46. } else { 10. };
        let gap = if few { 10. } else if n <= 31 { 4. } else if n <= 180 { 1. } else { 0. };
        let hover = self.costs.hover_day.clone();
        let at = |g: f64| relative((1. - g / top) as f32);
        let grid = div().absolute().inset_0().children(lines.iter().map(|g| div().absolute().left_0().right_0().top(at(*g)).h(px(1.)).bg(theme::border())));
        let axis = (!few).then(|| div().relative().w(px(56.)).flex_shrink_0().children(lines.iter().map(|g| div().absolute().right(px(8.)).top(at(*g)).mt(px(-7.))
            .text_size(px(10.5)).text_color(theme::faint()).child(fmt(*g)))));
        let past: Vec<&DayColumn> = columns.iter().filter(|c| !c.later).collect();
        // O dia é atípico pelo total dele, não pelas camadas que a legenda deixou ligadas.
        let mut spikes = outliers(&past.iter().map(|c| c.bucket.value(metric)).collect::<Vec<_>>());
        spikes.resize(n, false);
        let animate = !cx.reduce_motion();
        let seq = self.costs.shown;
        let bars = div().relative().flex_1().min_w_0().child(grid).child(div().absolute().inset_0().flex().items_end().gap(px(gap))
            .children(columns.iter().enumerate().map(|(i, c)| {
                if c.later {
                    return div().flex_1().min_w_0().h_full().flex().flex_col().justify_end().items_center()
                        .child(div().w_full().max_w(px(72.)).h(relative(0.3)).border_1().border_b_0().border_dashed().border_color(theme::border_strong())
                            .rounded_t(px(6.))).into_any_element();
                }
                let key = c.day.clone();
                let lit = hover.as_deref() == Some(c.day.as_str());
                let segs: Vec<(f64, Hsla)> = c.segs.iter().map(|s| (s.value, s.color)).collect();
                let (total, spike, faded) = (c.total, spikes[i], hover.is_some() && !lit);
                let tag = tagged.then(|| (if unpriced(&c.bucket) { "—".to_owned() } else if metric == Metric::Tokens { tok(total) } else { week::cash(total, rate) },
                    shares.get(&c.day).map(|p| web_with("custos_dia_limite", &[("pct", dec(*p, 0))]))));
                let stack = move |t: f32| div().relative().w_full().max_w(px(72.)).h_full().flex().flex_col_reverse().gap(px(if few { 2. } else { 1. }))
                    .when(faded, |el| el.opacity(0.35))
                    .children(segs.iter().map(|(v, color)| div().w_full().min_h(px(1.)).rounded(px(if few { 4. } else { 2. })).bg(*color)
                        .h(relative((*v / top) as f32 * t))))
                    .children(tag.clone().map(|(value, share)| div().absolute().left(px(-30.)).right(px(-30.)).bottom(relative((total / top) as f32 * t)).pb(px(6.))
                        .flex().flex_col().items_center().whitespace_nowrap().line_height(px(17.))
                        .child(div().flex().items_center().gap(px(5.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                            .when(spike, |el| el.child(div().size(px(7.)).rounded_full().bg(theme::danger()))).child(value))
                        .children(share.map(|s| div().text_size(px(12.5)).text_color(theme::accent_text()).child(s)))))
                    .when(spike && tag.is_none(), |el| el.child(div().absolute().left_0().right_0().bottom(relative((total / top) as f32)).mb(px(4.)).flex().justify_center()
                        .child(div().size(px(7.)).rounded_full().bg(theme::danger()))));
                let column = div().w_full().h_full().flex().justify_center();
                let column = if animate {
                    // Uma barra depois da outra, da esquerda para a direita, na mesma curva.
                    let lag = (i as f32 / n.max(1) as f32) * 0.45;
                    column.with_animation(SharedString::from(format!("costs-col-{seq}-{}-{}", by.id(), c.day)),
                        Animation::new(Duration::from_millis(900)).with_easing(move |x| crate::motion::ease_out(((x - lag) / (1. - lag)).clamp(0., 1.))),
                        move |el, t| el.child(stack(t))).into_any_element()
                } else { column.child(stack(1.)).into_any_element() };
                div().id(SharedString::from(format!("costs-day-{}", c.day))).flex_1().min_w_0().h_full()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered { this.costs.hover_day = Some(key.clone()); cx.notify(); }
                    }))
                    .child(column).into_any_element()
            })));
        let labels = div().flex().gap(px(gap)).when(!few, |el| el.pl(px(56.))).children(columns.iter().enumerate().map(|(i, c)| {
            div().flex_1().min_w_0().flex().justify_center().text_size(px(if few { 12. } else { 10.5 })).whitespace_nowrap()
                .text_color(if c.later || !few { theme::faint() } else { theme::muted() })
                .child(if few { week::day_tick(&c.day) } else if i % every == 0 { day_label(&c.day) } else { String::new() })
        }));
        let balloon = hover.as_ref().and_then(|h| columns.iter().position(|c| &c.day == h)).map(|i| {
            let c = &columns[i];
            // Do meio da coluna para o lado de dentro do gráfico; por cima da legenda e sem sair da janela.
            let right = i * 2 < n;
            let away = if few { 44. } else { 12. };
            let card = div().w(px(286.)).px(px(14.)).py(px(12.)).rounded(px(10.)).border_1().border_color(theme::border_strong()).bg(theme::raised()).shadow_lg()
                    .flex().flex_col().text_size(px(13.)).text_color(theme::body_text())
                    .child(div().flex().justify_between().gap(px(12.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                        .child(week::day_long(&c.day)).child(if unpriced(&c.bucket) { "—".to_owned() } else { fmt2(c.total) }))
                    .child(div().pt(px(2.)).pb(px(8.)).text_size(px(12.5)).text_color(theme::muted())
                        .children(shares.get(&c.day).map(|p| div().child(web_with("custos_dia_limite_semana", &[("pct", dec(*p, 0))]))))
                        .child(self.sessions_text(d.has_combos, &c.bucket)))
                    // Na ordem em que se veem na coluna, de cima para baixo.
                    .children(c.segs.iter().rev().map(|s| div().flex().items_start().gap(px(8.)).py(px(5.)).border_t_1().border_color(theme::border())
                        .child(div().pt(px(5.)).child(swatch(s.color)))
                        .child(div().flex_1().min_w_0().child(div().truncate().child(s.label.clone()))
                            .children(s.kind.map(|k| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(k.hint()))))
                        .child(div().whitespace_nowrap().child(fmt2(s.value)))));
            div().absolute().top(px(headroom)).bottom_0().right_0().left(px(if few { 0. } else { 56. }))
                .child(div().absolute().top_0().size_0().left(relative((i as f32 + 0.5) / n as f32)).ml(px(if right { away } else { -away }))
                    .child(deferred(anchored().anchor(if right { Anchor::TopLeft } else { Anchor::TopRight }).snap_to_window_with_margin(px(8.)).child(card)).with_priority(1)))
        });
        let spiky = spikes.iter().any(|s| *s).then(|| div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::muted())
            .child(div().size(px(7.)).rounded_full().bg(theme::danger())).child(web("custos_legenda_fora_curva")));
        body.child(div().id("costs-daily").relative().flex_1().min_h(px(266. + headroom)).flex().flex_col().gap(px(6.))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| if !*hovered && this.costs.hover_day.take().is_some() { cx.notify() }))
                .child(div().flex_1().min_h(px(230. + headroom)).pt(px(headroom)).flex().border_b_1().border_color(theme::border()).children(axis).child(bars))
                .child(labels).children(balloon))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(px(12.)).child(legend).children(spiky))
    }

    /// Na semana da renovação, os sete dias dela: o parado entra zerado e o que ainda não chegou vem marcado.
    fn with_renewal_days(&self, series: Vec<DaySeries>) -> Vec<(String, Bucket, HashMap<String, f64>, bool)> {
        let start = self.costs.renewal.as_ref().map(|r| week::local_date(r.start));
        let mut days: BTreeMap<String, (Bucket, HashMap<String, f64>, bool)> = series.into_iter().map(|(day, b, v)| (day, (b, v, false))).collect();
        if days.is_empty() { return Vec::new(); }
        if let Some(start) = start {
            let today = chrono::Local::now().date_naive();
            for date in start.iter_days().take(7) {
                let key = date.format("%Y-%m-%d").to_string();
                days.entry(key.clone()).or_insert_with(|| (Bucket::zero(&key), HashMap::new(), date > today));
            }
        }
        days.into_iter().map(|(day, (b, v, later))| (day, b, v, later)).collect()
    }

    fn render_dollar(&self, d: &Derived, rate: Option<f64>, motion: Option<u64>) -> Div {
        let f = &d.focus;
        let m2f = |v: f64| if d.unknown || d.empty_cut { "—".to_owned() } else { money2(v, rate) };
        const ORDER: [Kind; 4] = [Kind::Input, Kind::Output, Kind::CacheWrite, Kind::CacheRead];
        let body = titled(web("custos_para_onde_dolar"), Some(web("custos_tipo_token_conta")));
        let body = if d.unknown {
            let what = if d.filtering { self.cut_description(self.costs.report.ok().unwrap_or(&Report::default())) } else { web("custos_nenhum_modelo_periodo") };
            body.child(hint_text(format!("{}{} {}", web("custos_sem_tarifa_para"), what, web("custos_sem_tarifa_aqui"))))
        } else if d.free_only { body.child(hint_text(web("custos_modelo_gratis_nenhum_dolar"))) }
        else if d.empty_cut { body.child(hint_text(web("custos_recorte_vazio"))) }
        else { body.child(thin_stack("costs-dollar", ORDER.iter().map(|k| (f.cost_of(*k), k.color())).collect(), motion)) };
        body.child(div().flex().flex_col().children(ORDER.iter().enumerate().map(|(i, k)|
            list_line(i == 0, Some(k.color()), k.label(), Some(tok(f.tokens_of(*k))), m2f(f.cost_of(*k)), None))))
    }

    fn render_cache(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let source = &d.cache_source;
        let dash = if d.has_combos { d.unknown || d.empty_cut } else { source.unknown() };
        let m1 = |v: f64| if dash { "—".to_owned() } else { money(v, rate) };
        let m2 = |v: f64| if dash { "—".to_owned() } else { money2(v, rate) };
        let volume = if source.raw() > 0. { source.cache_read / source.raw() } else { 0. };
        let entry = source.input + source.cache_write + source.cache_read;
        let reuse = if entry > 0. { (source.cache_read / entry * 100.) as f32 } else { 0. };
        let mut hint = web("custos_mesmos_tokens");
        if !d.has_combos && d.filtering { hint.push(' '); hint.push_str(&web("custos_ressalva_cache")); }
        let ring = move |t: f32| div().relative().size(px(120.)).flex_shrink_0()
            .child(ProgressCircle::new("costs-cache-ring").color(theme::accent()).value(reuse * t).size(px(120.)))
            .child(div().absolute().inset_0().flex().flex_col().items_center().justify_center()
                .child(div().text_size(px(20.)).child(format!("{}%", dec(reuse as f64 * t as f64, 1))))
                .child(div().text_size(px(10.5)).text_color(theme::muted()).child(web("custos_reuso_curto"))));
        let ring = if cx.reduce_motion() { ring(1.).into_any_element() } else {
            div().with_animation(SharedString::from(format!("costs-ring-{}", self.costs.shown)),
                Animation::new(Duration::from_millis(900)).with_easing(crate::motion::ease_out), move |el, t| el.child(ring(t))).into_any_element()
        };
        let tip = |id: &'static str, el: AnyElement, text: String| div().id(id).child(el)
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx));
        // O detalhe da conta mora no balão: de onde sai o reuso e quanto custaria sem cache.
        let ring = tip("costs-cache-ring-tip", ring, format!("{} · {} · {}\n{}% {}", web_with("custos_cache_lida_n", &[("n", tok(source.cache_read))]),
            web_with("custos_cache_gravada_n", &[("n", tok(source.cache_write))]), web_with("custos_cache_nova_n", &[("n", tok(source.input))]),
            dec(volume * 100., 0), web("custos_do_volume_cache_lido")));
        let saved = tip("costs-cache-saved", list_line(true, None, web("custos_economizou").to_lowercase(), None, m1(d.without_cache - source.cost), Some(theme::success())).into_any_element(),
            format!("{}: {}\n{}: {}", web("custos_pago_de_verdade"), m2(source.cost), web("custos_se_nada_cache"), m2(d.without_cache)));
        let mut lines = div().flex_1().min_w_0().flex().flex_col().child(saved);
        if report.cache_detailed {
            let hour = list_line(false, None, web("custos_gravado_1h_curto").to_lowercase(), None, pct(source.cache_write_1h, source.cache_write), None).into_any_element();
            lines = lines.child(list_line(false, None, web("custos_cache_perdido"), None, m1(source.custo_regravado), Some(theme::danger())))
                .child(if source.cache_write > 0. {
                    tip("costs-cache-1h", hour, web_with("custos_cache_1h_pe", &[("h1", tok(source.cache_write_1h)), ("total", tok(source.cache_write))])).into_any_element()
                } else { hour });
        } else { lines = lines.child(list_line(false, None, web("custos_cache_1h"), None, "—".into(), None)).child(hint_text(web("custos_cache_sem_dado"))); }
        titled(web("custos_o_que_cache"), Some(hint)).child(div().flex().items_center().gap(px(20.)).child(ring).child(lines))
    }

    /// Ranking de uma dimensão: posição, nome, a forma do gasto (os quatro tipos) e o custo, clicável para recortar a página.
    /// `hide`: a linha ganha o X que a tira da lista.
    fn rank_rows(&self, report: &Report, dim: Dim, list: &[Bucket], rate: Option<f64>, hide: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let peak = list.iter().map(|b| b.cost).fold(1e-9, f64::max);
        let motion = self.costs_motion(cx);
        let has_combos = !report.combos.is_empty();
        list.iter().enumerate().map(|(i, b)| {
            let key = b.key.clone();
            let on = self.costs.filter.has(dim, &key);
            let sub = matches!(dim, Dim::Project | Dim::Machine).then(|| self.sessions_text(has_combos, b));
            let parts = Kind::ALL.iter().map(|k| (b.cost_of(*k), k.color())).collect();
            let cost = if b.unknown() { "—".into() } else { money2(b.cost, rate) };
            let group = SharedString::from(format!("costs-rk-{}-{key}", dim.id()));
            let row = Button::new(SharedString::from(format!("costs-rank-{}-{key}", dim.id())))
                .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                    .foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                .when(on, |el| el.bg(theme::accent_dim())).aria_selected(on)
                .w_full().h_auto().px(px(8.)).py(px(10.)).rounded(px(10.))
                .when(dim == Dim::Project, |el| el.tooltip(format!("{key}\n{}", web("custos_clique_recortar"))))
                .child(rank_cells(i + 1, Self::name_of(report, dim, &b.key), sub, rank_bar(format!("costs-rank-in-{}-{key}", dim.id()), parts, b.cost / peak, motion), cost))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Marcar recorta a página inteira: volta ao topo, onde o total muda. Desmarcar fica onde está.
                    if !this.costs.filter.has(dim, &key) { this.costs.scroll.set_offset(point(px(0.), px(0.))); }
                    this.toggle_cut(dim, key.clone(), cx);
                }));
            let hide_key = b.key.clone();
            div().relative().group(group.clone()).child(row)
                .when(hide, |el| el.child(div().absolute().right(px(8.)).top_0().bottom_0().flex().items_center().opacity(0.).group_hover(group, |s| s.opacity(1.))
                    // Por cima da linha clicável: sem isto o X também recortaria a página pelo projeto que está saindo.
                    .occlude().child(Button::new(SharedString::from(format!("costs-hide-{hide_key}"))).ghost().xsmall().icon(IconName::Close)
                        .accessibility_label(web_with("custos_tirar_da_lista", &[("nome", hide_key.clone())])).tooltip(web("custos_tirar_lista_conta"))
                        .on_click(cx.listener(move |this, _, window, cx| this.set_hidden(Some(hide_key.clone()), true, window, cx))))))
                .into_any_element()
        }).collect()
    }

    fn render_rank(&self, report: &Report, dim: Dim, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        // Máquina mostra o total de cada uma no período inteiro, não o cruzamento.
        let list = if dim == Dim::Machine { report.by_machine.clone() } else { self.list_of(report, dim) };
        let rows = self.rank_rows(report, dim, &list, rate, false, cx);
        if rows.is_empty() { empty_state(web("custos_sem_dados_no_periodo")) } else { div().flex().flex_col().children(rows) }
    }

    fn render_areas(&self, rate: Option<f64>, motion: Option<u64>, cx: &mut Context<Self>) -> Div {
        let filter = &self.costs.filter;
        let cut = [Dim::Provider, Dim::Source, Dim::Machine].iter().any(|d| !filter.get(*d).is_empty());
        let body = panel().gap(px(12.)).child(div().flex().flex_col().gap(px(1.))
            .child(div().flex().items_center().gap(px(8.)).child(panel_title(web("uso_graf_areas"))).child(info("costs-areas-info", web("uso_graf_areas_nota"))))
            .child(div().text_size(px(12.5)).text_color(if cut { theme::warning() } else { theme::muted() }).whitespace_normal().child(web("custos_areas_sem_recorte"))));
        match &self.costs.areas.value {
            None => body.child(empty_state(web("custos_areas_carregando"))),
            Some(Err(error)) => body.child(empty_state(error.clone())),
            Some(Ok(list)) => {
                let body = if self.costs.area_partial.is_empty() { body } else {
                    body.child(partial_bar("costs-areas-retry", &self.costs.area_partial, cx.listener(|this, _, _, cx| {
                        this.costs.areas_key.clear();
                        this.refresh_areas(cx);
                        cx.notify();
                    }), cx))
                };
                let mut items: Vec<&Area> = list.iter().filter(|a| a.tokens() > 0.).collect();
                // "Outros" fecha a lista mesmo quando é o maior.
                items.sort_by(|a, b| (a.key == "outros").cmp(&(b.key == "outros")).then(b.tokens().total_cmp(&a.tokens())));
                if items.is_empty() { return body.child(empty_state(web("custos_sem_dados_no_periodo"))); }
                let total: f64 = items.iter().map(|a| a.tokens()).sum();
                let color = |k: &str| match k { "back" => tint(1), "front" => tint(2), "conversa" => tint(3), "infra" => tint(4), "docs" => tint(5),
                    "banco" => theme::warning(), _ => tint(6) };
                let name = |k: &str| match k { "front" | "back" | "banco" | "infra" | "docs" | "outros" | "conversa" => web(&format!("uso_area_{k}")), other => other.to_owned() };
                body.child(thin_stack("costs-areas", items.iter().map(|a| (a.tokens(), color(&a.key))).collect(), motion))
                    .child(div().flex().flex_col().children(items.iter().enumerate().map(|(i, a)|
                        list_line(i == 0, Some(color(&a.key)), name(&a.key), Some(pct(a.tokens(), total)), money2(a.cost, rate), None))))
            }
        }
    }

    fn render_projects(&mut self, report: &Report, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        const TOP: usize = 9;
        let hidden = self.hidden_projects().clone();
        let list = self.list_of(report, Dim::Project);
        let (visible, gone): (Vec<Bucket>, Vec<Bucket>) = list.into_iter().partition(|b| !hidden.contains(&b.key));
        let (long, all) = (visible.len() > TOP + 1, self.costs.all_projects);
        let shown = if long && !all { &visible[..TOP] } else { &visible[..] };
        let rows = self.rank_rows(report, Dim::Project, shown, rate, true, cx);
        let mut body = div().flex().flex_col();
        // Com todos escondidos, a lista de baixo é o único caminho para trazê-los de volta.
        body = if rows.is_empty() && gone.is_empty() { body.child(empty_state(web("custos_sem_dados_no_periodo"))) } else { body.children(rows) };
        if long && !all {
            let rest = &visible[TOP..];
            let peak = visible.iter().map(|b| b.cost).fold(1e-9, f64::max);
            let cost: f64 = rest.iter().map(|b| b.cost).sum();
            let parts = Kind::ALL.iter().map(|k| (rest.iter().map(|b| b.cost_of(*k)).sum(), k.color())).collect();
            let motion = self.costs_motion(cx);
            body = body.child(div().px(px(8.)).py(px(10.)).child(rank_cells(TOP + 1, web_with("custos_quem_outros", &[("n", rest.len().to_string())]), None,
                rank_bar("costs-rank-in-rest".into(), parts, (cost / peak).min(1.), motion),
                if rest.iter().all(Bucket::unknown) { "—".into() } else { money2(cost, rate) })));
        }
        if long {
            body = body.child(div().flex().pt(px(8.)).child(Button::new("costs-projects-more").ghost().small().rounded(px(16.))
                .label(if all { web("custos_mostrar_menos") } else { web_with("custos_ver_projetos", &[("n", visible.len().to_string())]) })
                .on_click(cx.listener(|this, _, _, cx| { this.costs.all_projects = !this.costs.all_projects; cx.notify(); }))));
        }
        if !gone.is_empty() {
            let total: f64 = gone.iter().map(|b| b.cost).sum();
            body = body.child(div().flex().flex_wrap().items_center().gap(px(6.)).mt(px(8.)).pt(px(10.)).px(px(8.)).border_t_1().border_color(theme::border())
                .text_size(px(12.5)).text_color(theme::muted())
                .child(web_with("custos_fora_da_lista", &[("n", gone.len().to_string()), ("valor", money2(total, rate))]))
                .children(gone.iter().map(|b| {
                    let key = b.key.clone();
                    chip(format!("costs-unhide-{key}"), project_label(&key),
                        cx.listener(move |this, _, window, cx| this.set_hidden(Some(key.clone()), false, window, cx)), cx)
                }))
                .child(Button::new("costs-unhide-all").ghost().xsmall().label(web("custos_mostrar_todos"))
                    .on_click(cx.listener(|this, _, window, cx| this.set_hidden(None, false, window, cx)))));
        }
        body
    }

    fn render_sessions(&self, report: &Report, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let f = &self.costs.filter;
        let cut: Vec<&Session> = report.sessoes.iter().filter(|s| matches(f.get(Dim::Provider), &s.provider) && matches(f.get(Dim::Source), &s.source)
            && matches(f.get(Dim::Project), &s.project) && matches(f.get(Dim::Model), &s.model) && matches(f.get(Dim::Machine), &s.machine)).collect();
        let body = div().flex().flex_col();
        if report.sessoes.is_empty() && report.totals.sessions > 0. { return body.child(empty_state(web("custos_sessoes_atualize"))); }
        if cut.is_empty() { return body.child(empty_state(web("custos_sessoes_vazio"))); }
        let days = |s: &Session| if s.inicio == s.fim { day_label(&s.inicio) } else { format!("{}–{}", day_label(&s.inicio), day_label(&s.fim)) };
        let more = self.costs.more_sessions;
        let peak = cut.iter().map(|s| s.cost).fold(1e-9, f64::max);
        let motion = self.costs_motion(cx);
        let rows = cut.iter().take(if more { 30 } else { 10 }).enumerate().map(|(i, s)| {
            let raw = s.input + s.output + s.cache_write + s.cache_read;
            let cost = if s.cost == 0. && raw > s.free_tokens && !is_free(&s.model) { "—".into() } else { money2(s.cost, rate) };
            let mut meta = vec![source_name(&s.source), s.model.clone(), days(s)];
            if s.subagentes > 0. { meta.push(format!("+{} {}", dec(s.subagentes, 0), web(if s.subagentes == 1. { "custos_subagente" } else { "custos_subagentes" }))); }
            let mut tip = vec![s.project.clone(), with_cost(web_with("custos_sessao_entrada", &[("tokens", tok(s.input + s.cache_write))]),
                    s.cost_input.zip(s.cost_cache_write).map(|(a, b)| a + b), rate),
                with_cost(web_with("custos_sessao_saida", &[("tokens", tok(s.output))]), s.cost_output, rate)];
            if s.custo_regravado > 0. { tip.push(web_with("custos_sessao_cache_perdido", &[("valor", money2(s.custo_regravado, rate))])); }
            let tip = tip.join("\n");
            let id = format!("costs-session-{}-{}", s.machine, s.session_id);
            div().id(SharedString::from(id.clone())).px(px(8.)).py(px(10.)).rounded(px(10.)).hover(|s| s.bg(theme::hover()))
                .child(rank_cells(i + 1, project_label(&s.project), Some(meta.join(" · ")),
                    rank_bar(format!("{id}-bar"), vec![(1., tint(1))], s.cost / peak, motion), cost))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        });
        let mut body = body.children(rows);
        if cut.len() > 10 {
            body = body.child(div().flex().pt(px(8.)).child(Button::new("costs-sessions-more").ghost().small().rounded(px(16.))
                .label(if more { web("custos_mostrar_menos") } else { web_with("custos_ver_sessoes", &[("n", cut.len().min(30).to_string())]) })
                .on_click(cx.listener(|this, _, _, cx| { this.costs.more_sessions = !this.costs.more_sessions; cx.notify(); }))));
        }
        body
    }

    fn render_models(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let mut list = self.list_of(report, Dim::Model);
        let total: f64 = list.iter().map(|b| b.cost).sum();
        let peak = list.iter().map(|b| b.cost).fold(1., f64::max);
        // A cor de cada modelo é a da posição por custo, e fica com ele quando a tabela é reordenada.
        let colors: HashMap<String, Hsla> = list.iter().enumerate().map(|(i, b)| (b.key.clone(), tint(i % 5 + 1))).collect();
        let sort = self.costs.model_sort;
        if let Some((col, asc)) = sort {
            list.sort_by(|a, b| {
                let order = match col {
                    0 => a.key.cmp(&b.key),
                    1 => (a.input + a.cache_write + a.cache_read).total_cmp(&(b.input + b.cache_write + b.cache_read)),
                    2 => a.output.total_cmp(&b.output),
                    3 => a.cache_read.total_cmp(&b.cache_read),
                    _ => a.cost.total_cmp(&b.cost),
                };
                if asc { order } else { order.reverse() }
            });
        }
        let hint = format!("{} {}", web("custos_com_tarifa"), web("custos_clique_ordenar"));
        // Tarifa e origem descem para baixo do nome: com elas em coluna, o nome do modelo não cabia numa janela de 950 px.
        const COLS: [f32; 5] = [130., 72., 80., 96., 100.];
        let heads: [(String, Option<f32>, Option<usize>); 7] = [(web("custos_dim_modelo"), None, Some(0)), (web("custos_col_entrada"), Some(COLS[0]), Some(1)),
            ("out".into(), Some(COLS[1]), Some(2)), ("cache R".into(), Some(COLS[2]), Some(3)), (web("custos_col_pct_conta"), Some(COLS[3]), Some(7)),
            (web("custos_custo"), Some(COLS[4]), Some(7)), (String::new(), Some(56.), None)];
        let head = div().flex().items_center().px(px(8.)).py(px(4.)).border_b_1().border_color(theme::border())
            .children(heads.into_iter().enumerate().map(|(i, (label, width, col))| {
                let cell = match width { None => div().flex_1().min_w_0().flex(), Some(w) => div().w(px(w)).flex_shrink_0().flex().justify_end() };
                // Custo e % são a mesma ordem; o clique na coluna ligada inverte o sentido.
                let Some(col) = col else { return cell.text_size(px(11.5)).text_color(theme::faint()).child(label) };
                let on = sort.map(|s| s.0) == Some(col);
                let arrow = sort.filter(|_| on).map(|(_, asc)| if asc { IconName::ChevronUp } else { IconName::ChevronDown });
                cell.child(Button::new(SharedString::from(format!("costs-model-sort-{i}"))).ghost().xsmall()
                    .child(div().flex().items_center().gap(px(3.)).text_size(px(11.5)).text_color(if on { theme::text() } else { theme::faint() })
                        .child(label).children(arrow.map(|a| chrome::small_icon(a, 12., theme::text()))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.costs.model_sort { Some((c, asc)) if c == col => Some((col, !asc)), _ => Some((col, col == 0)) };
                        this.costs.model_sort = next;
                        cx.notify();
                    })))
            }));
        let mut body = div().flex().flex_col().gap(px(2.)).pt(px(6.)).child(head);
        if list.is_empty() { return body.child(empty_state(web("custos_sem_dados_no_periodo"))); }
        for b in &list {
            let dot = colors.get(&b.key).copied().unwrap_or_else(theme::muted);
            // Modelo fora da tabela, com o valor que o próprio agente informou, tem custo e não tem tarifa.
            let priced = b.cost > 0. || b.free() || d.rates.contains_key(&b.key);
            let shown_rate = d.rates.get(&b.key).cloned().flatten();
            let partial = priced && report.sem_tarifa.contains(&b.key);
            let key = b.key.clone();
            let on = self.costs.filter.has(Dim::Model, &key);
            let tag = |text: String| div().px(px(6.)).py(px(1.)).rounded(px(4.)).bg(theme::inset()).text_size(px(11.)).text_color(theme::muted()).child(text);
            let detail = shown_rate.as_ref().map_or_else(|| "—".to_owned(),
                |r| format!("{} {}/{} · {}", web("custos_tarifa_in_out"), dec(r.input, 2), dec(r.output, 2), r.origin));
            let name = div().flex().flex_col().gap(px(2.))
                .child(div().flex().items_center().gap(px(6.)).child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(dot))
                    .child(div().min_w_0().truncate().child(b.key.clone()))
                    .when(!priced || b.free(), |el| el.child(tag(web(if is_free(&b.key) || b.free() { "custos_gratis" } else { "custos_sem_tarifa" }))))
                    .when(partial, |el| el.child(tag(web("custos_preco_parcial")))))
                .child(div().pl(px(14.)).flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(theme::faint())
                    .child(div().min_w_0().truncate().child(detail))
                    .when(shown_rate.as_ref().is_some_and(|r| r.cache_estimado), |el| el.child(tag(web("custos_cache_estimado")))));
            let entry = div().flex().justify_end().child(tok(b.input + b.cache_write + b.cache_read))
                .child(div().text_color(theme::faint()).child(format!("/{}", tok(b.input))))
                .when(b.cache_write == 0. && b.cache_read > 0., |el| el.child(div().text_color(theme::faint()).child("*")));
            let cells: Vec<(AnyElement, f32)> = vec![
                (entry.into_any_element(), COLS[0]),
                (div().child(tok(b.output)).into_any_element(), COLS[1]),
                (div().child(tok(b.cache_read)).into_any_element(), COLS[2]),
                (div().text_color(theme::muted()).child(if priced { pct(b.cost, total) } else { "—".into() }).into_any_element(), COLS[3]),
                (div().text_color(if priced { theme::text() } else { theme::faint() })
                    .child(if priced { money2(b.cost, rate) } else { "—".into() }).into_any_element(), COLS[4]),
            ];
            let bar = div().w(px(56.)).flex_shrink_0().pl(px(10.)).child(div().h(px(6.)).rounded_full().bg(track())
                .when(priced, |el| el.child(div().h_full().rounded_full().bg(dot).w(relative(((b.cost / peak) as f32).max(0.03))))));
            body = body.child(Button::new(SharedString::from(format!("costs-model-{key}")))
                .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() }).foreground(theme::text())
                    .hover(theme::hover()).active(theme::hover()))
                .when(on, |el| el.bg(theme::accent_dim())).w_full().h_auto().py(px(6.)).px(px(8.)).rounded(px(6.)).tooltip(key.clone())
                .child(div().w_full().flex().items_center().text_size(px(13.))
                    .child(div().flex_1().min_w_0().pr(px(8.)).child(name))
                    .children(cells.into_iter().map(|(el, w)| div().w(px(w)).flex_shrink_0().flex().justify_end().child(el)))
                    .child(bar))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_cut(Dim::Model, key.clone(), cx))));
        }
        body = body.child(hint_text(hint).pt(px(8.)).px(px(8.)));
        if list.iter().any(|b| b.cache_write == 0. && b.cache_read > 0.) { body = body.child(hint_text(web("custos_sem_cache_escrito_ajuda")).px(px(8.))); }
        body
    }

    /// As chaves comparadas: as escolhidas ou, sem escolha ainda, as duas maiores.
    fn compared_keys(&self, all: &[Bucket]) -> Vec<String> {
        self.costs.compared.clone().unwrap_or_else(|| all.iter().take(2).map(|b| b.key.clone()).collect())
    }

    fn render_compare(&self, report: &Report, d: &Derived, rate: Option<f64>, multi: bool, cx: &mut Context<Self>) -> Div {
        let mode = pills("costs-compare-mode", &[web("custos_contas_modo_lado"), web("custos_contas_modo")], self.costs.compare_limit as usize, 2, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.compare_limit = n == 1; cx.notify(); }, cx);
        let mode = popup::anchor(div().flex(), crate::tour::anchors::COSTS_LIMIT_COMPARE).child(mode);
        if self.costs.compare_limit {
            return panel().gap(px(14.)).child(div().flex().flex_wrap().items_start().justify_between().gap(px(12.))
                    .child(panel_head(web("lista_comparar"), Some(web("custos_contas_hint"))).min_w(px(240.))).child(mode))
                .child(self.render_limit_compare(rate, cx));
        }
        let dim = self.compare_dim(report);
        let metric = self.costs.compare_metric;
        let base = filtered(&report.combos, &self.costs.filter.without(dim));
        let all = if d.has_combos { group(&base, dim) } else { report.list(dim).to_vec() };
        let marked = self.compared_keys(&all);
        let rest: Vec<Bucket> = all.iter().filter(|b| !marked.contains(&b.key)).cloned().collect();
        let fmt = move |v: f64| if metric == Metric::Cost { money(v, rate) } else { tok(v) };

        let shown = Dim::shown(multi);
        let labels: Vec<String> = shown.iter().map(|d| d.name()).collect();
        let dims = pills("costs-compare-dim", &labels, shown.iter().position(|x| *x == dim).unwrap_or(0), shown.len(), String::new(),
            move |this: &mut Hangar, n, _: &mut Window, cx| {
                this.costs.compare_dim = Some(shown[n]);
                this.costs.compared = None;
                cx.notify();
            }, cx);
        let symbol = currency_value(1., rate).0.to_owned();
        let metrics = pills("costs-compare-metric", &[web("ctx_tokens"), symbol], (metric == Metric::Cost) as usize, 2, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.compare_metric = if n == 1 { Metric::Cost } else { Metric::Tokens }; cx.notify(); }, cx);
        let full = marked.len() >= COMPARE_MAX;
        let chips = marked.iter().map(|key| {
            let (id, name, key, marked) = (format!("costs-cmp-{key}"), Self::name_of(report, dim, key), key.clone(), marked.clone());
            chip(id, name, cx.listener(move |this, _, _, cx| this.toggle_compared(marked.clone(), key.clone(), cx)), cx)
        }).collect::<Vec<_>>();
        let add = (!rest.is_empty()).then(|| {
            let this = cx.entity().downgrade();
            let items: Vec<(String, String, String)> = rest.iter().map(|b| (b.key.clone(), Self::name_of(report, dim, &b.key),
                if b.unknown() { "—".into() } else { money(b.cost, rate) })).collect();
            let marked = marked.clone();
            outline_pill("costs-cmp-add", None, web("custos_comparar_mais"), cx).disabled(full)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let mut menu = sidebar::menu_style(menu).min_w(px(320.)).max_w(px(480.)).max_h(px(420.)).scrollable(true);
                    for (key, name, hint) in items.clone() {
                        let (this, marked) = (this.clone(), marked.clone());
                        menu = menu.item(PopupMenuItem::element(move |_, _| div().w_full().flex().items_center().gap(px(12.))
                                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                .child(div().flex_shrink_0().text_color(theme::muted()).child(hint.clone())))
                            .on_click(move |_, _, cx| { let _ = this.update(cx, |this, cx| this.toggle_compared(marked.clone(), key.clone(), cx)); }));
                    }
                    menu
                })
        });
        let hint = web_with("custos_comparar_dica", &[("n", COMPARE_MAX.to_string())]);
        let mut body = panel().gap(px(12.))
            .child(div().flex().flex_wrap().items_start().justify_between().gap(px(12.))
                .child(panel_head(web("lista_comparar"), Some(hint)).min_w(px(200.)))
                .child(div().flex().flex_wrap().items_center().gap(px(8.)).child(dims).children(chips).children(add)))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(px(8.)).child(mode).child(metrics));
        if marked.len() < 2 {
            body = body.child(empty_state(web("custos_marque_duas")));
        } else {
            let cards: Vec<Bucket> = marked.iter().map(|k| all.iter().find(|b| &b.key == k).cloned().unwrap_or_else(|| Bucket::zero(k))).collect();
            let days = if self.costs.period.days() > 0. { self.costs.period.days() } else { report.by_day.len().max(1) as f64 };
            let unknown_cost = |b: &Bucket| metric == Metric::Cost && b.unknown();
            let big = cards.iter().filter(|b| !unknown_cost(b)).max_by(|a, b| a.value(metric).total_cmp(&b.value(metric))).cloned();
            let motion = self.costs_motion(cx);
            body = body.child(div().flex().flex_wrap().gap(px(12.)).children(cards.iter().enumerate().map(|(i, b)| {
                let share = big.as_ref().filter(|g| g.value(metric) > 0. && !unknown_cost(b)).map(|g| b.value(metric) / g.value(metric));
                let mut sub = vec![self.sessions_text(d.has_combos, b)];
                if !unknown_cost(b) { sub.push(format!("{}{}", fmt(b.value(metric) / days), web("custos_por_dia"))); }
                sub.push(if metric == Metric::Cost { format!("{} {}", tok(b.raw()), web("ctx_tokens")) } else if b.unknown() { "—".into() } else { money2(b.cost, rate) });
                if let (Some(share), Some(g)) = (share, big.as_ref().filter(|g| g.key != b.key)) {
                    sub.push(web_with("custos_comparar_do", &[("pct", format!("{}%", dec(share * 100., 0))), ("nome", Self::name_of(report, dim, &g.key))]));
                }
                div().flex_1().min_w(px(220.)).p(px(16.)).rounded(px(8.)).bg(theme::raised()).flex().flex_col()
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
                        .child(swatch(tint(i + 1))).child(div().truncate().child(Self::name_of(report, dim, &b.key))))
                    .child(div().my(px(4.)).text_size(px(24.)).line_height(px(34.))
                        .child(if metric == Metric::Cost { if b.unknown() { "—".into() } else { money2(b.cost, rate) } } else { tok(b.raw()) }))
                    .child(hint_text(sub.join(" · ")))
                    .child(div().pt(px(10.)).child(fill_bar(format!("costs-cmp-bar-{}-{}", dim.id(), b.key), 8., share.unwrap_or(0.) as f32, tint(i + 1), motion)))
            })));
            if !d.has_combos { body = body.child(hint_text(web("custos_sem_detalhamento"))); }
            else {
                let weekly = matches!(self.costs.period, Period::Quarter | Period::All);
                let keys: Vec<String> = marked.iter().filter(|k| metric == Metric::Tokens || !cards.iter().find(|b| &b.key == *k).is_some_and(|b| b.unknown())).cloned().collect();
                let points = compare_series(&base, dim, &keys, metric, weekly);
                if !points.is_empty() {
                    let colors: Vec<Hsla> = keys.iter().map(|k| tint(marked.iter().position(|m| m == k).unwrap_or(0) + 1)).collect();
                    body = body.child(line_chart(points, colors, fmt)).child(hint_text(web(if weekly { "custos_ponto_semana" } else { "custos_ponto_dia" })));
                }
            }
        }
        if metric == Metric::Cost { body = body.child(hint_text(web("custos_preco_tabela"))); }
        if dim == Dim::Provider {
            let mut inflating: Vec<String> = base.iter().filter(|c| c.source == "claude" && c.provider.starts_with("anthropic:") && report.sem_tarifa.contains(&c.model))
                .map(|c| c.model.clone()).collect::<HashSet<_>>().into_iter().collect();
            inflating.sort();
            if !inflating.is_empty() {
                body = body.child(hint_text(format!("⚠ {}", web_with(if inflating.len() == 1 { "custos_inflando_1" } else { "custos_inflando" }, &[("nomes", inflating.join(", "))]))));
            }
        }
        body
    }

    /// `shown` é o que a tela mostrava: a primeira mexida parte dos dois que ela abriu sozinha.
    fn toggle_compared(&mut self, shown: Vec<String>, key: String, cx: &mut Context<Self>) {
        let mut list = shown;
        if let Some(at) = list.iter().position(|k| *k == key) { list.remove(at); } else if list.len() < COMPARE_MAX { list.push(key); }
        self.costs.compared = Some(list);
        cx.notify();
    }

    fn render_method(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let open = !self.costs.method_closed;
        let toggle = Button::new("costs-method").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                .hover(transparent_black()).active(transparent_black()))
            .w_full().h_auto().p(px(0.)).accessibility_label(web("custos_como_calculamos"))
            .child(div().w_full().flex().items_center().justify_between().child(panel_title(web("custos_como_calculamos")))
                .child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 16., theme::muted())))
            .on_click(cx.listener(|this, _, _, cx| { this.costs.method_closed = !this.costs.method_closed; cx.notify(); }));
        let mut body = panel().gap(px(6.)).child(toggle);
        if !open { return body; }
        let equivalent = if d.filtering && (!d.has_combos || d.unknown || d.empty_cut) { "—".into() } else { tok(d.equivalent) };
        let mut notes = vec![web("custos_metodo_codex"), web("custos_metodo_opencode"), web("custos_metodo_standard"),
            format!("{}: {}. {}", web("custos_equivalente_cobrado"), equivalent, web("custos_equivalente_metodo")),
            format!("{} {}.", web("custos_fontes"), ["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"].map(source_name).join(" · ")),
            format!("{}{}", web("custos_tarifas"), web("custos_tarifas_models"))];
        if let Some(rate) = rate.filter(|_| appearance::get().currency == Currency::Brl) {
            notes.push(format!("{} {}", web("custos_cotacao"), web_with("custos_usd_brl", &[("taxa", dec(rate, 2))])));
        }
        notes.push(format!("{}{}{}", web("custos_custo_tabela"), web("custos_nao_fatura"), web("custos_assinatura")));
        let free: Vec<&String> = report.sem_tarifa.iter().filter(|m| is_free(m)).collect();
        if !free.is_empty() {
            notes.push(format!("{} {} ({}).", free.len(), web(if free.len() == 1 { "custos_modelo_gratis" } else { "custos_modelos_gratis" }),
                free.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        let unknown: Vec<&String> = report.sem_tarifa.iter().filter(|m| !is_free(m)).collect();
        if !unknown.is_empty() {
            notes.push(format!("{} {} {}", unknown.len(), web(if unknown.len() == 1 { "custos_modelo_sem_tarifa" } else { "custos_modelos_sem_tarifa" }),
                web_with("custos_aparecem_traco", &[("lista", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))])));
        }
        for note in notes {
            body = body.child(div().flex().gap(px(8.)).text_size(px(13.)).text_color(theme::body_text())
                .child(div().flex_shrink_0().text_color(theme::muted()).child("•")).child(div().flex_1().min_w_0().whitespace_normal().child(note)));
        }
        body
    }
}

fn default_layers(mode: &str) -> HashSet<String> {
    if mode == "kind-tokens" { HashSet::from(["cache_read".to_owned()]) } else { HashSet::new() }
}

/// Série do Comparar: um ponto por dia (ou semana) com o valor de cada entidade; dia sem ninguém entra zerado.
fn compare_series(combos: &[&Combo], dim: Dim, keys: &[String], metric: Metric, weekly: bool) -> Vec<(String, Vec<f64>)> {
    if keys.is_empty() { return Vec::new(); }
    let mut acc: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for c in combos {
        let Some(i) = keys.iter().position(|k| k == c.field(dim)) else { continue };
        let x = if weekly { monday(&c.dia) } else { c.dia.clone() };
        acc.entry(x).or_insert_with(|| vec![0.; keys.len()])[i] += if metric == Metric::Cost { c.cost } else { c.input + c.output + c.cache_write + c.cache_read };
    }
    let (Some(first), Some(last)) = (acc.keys().next().cloned(), acc.keys().next_back().cloned()) else { return Vec::new() };
    days_between(&first, &last, if weekly { 7 } else { 1 }).into_iter().map(|x| { let v = acc.remove(&x).unwrap_or_else(|| vec![0.; keys.len()]); (x, v) }).collect()
}

/// Linhas do Comparar: o `PathBuilder` desenha cada série e um ponto em cada valor (com um ponto só, a linha não aparece).
fn line_chart(points: Vec<(String, Vec<f64>)>, colors: Vec<Hsla>, fmt: impl Fn(f64) -> String) -> Div {
    const H: f32 = 170.;
    let top = points.iter().flat_map(|p| p.1.iter().copied()).fold(1., f64::max);
    let first = points.first().map(|p| day_label(&p.0)).unwrap_or_default();
    let last = points.last().map(|p| day_label(&p.0)).unwrap_or_default();
    let n = points.len();
    let grid = [0., 0.5, 1.].map(|f| (f, fmt(top * f)));
    let plot = canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let x = |i: usize| if n > 1 { i as f32 * w / (n - 1) as f32 } else { w / 2. };
        let y = |v: f64| h - (v / top) as f32 * h;
        for (s, color) in colors.iter().enumerate() {
            let at = |i: usize| bounds.origin + point(px(x(i)), px(y(points[i].1[s])));
            if n > 1 {
                let mut path = PathBuilder::stroke(px(2.));
                path.move_to(at(0));
                for i in 1..n { path.line_to(at(i)); }
                if let Ok(path) = path.build() { window.paint_path(path, *color); }
            }
            for i in 0..n { window.paint_quad(fill(Bounds::centered_at(at(i), size(px(5.), px(5.))), *color).corner_radii(px(2.5))); }
        }
    }).size_full();
    div().flex().flex_col().gap(px(4.))
        .child(div().flex().child(div().relative().w(px(56.)).h(px(H)).flex_shrink_0().children(grid.iter().map(|(f, label)| {
                div().absolute().right(px(8.)).top(px(H * (1. - *f as f32) - 7.)).text_size(px(10.5)).text_color(theme::faint()).child(label.clone())
            })))
            .child(div().relative().flex_1().h(px(H))
                .children(grid.iter().map(|(f, _)| div().absolute().left_0().right_0().top(px(H * (1. - *f as f32))).h(px(1.)).bg(theme::border())))
                .child(div().absolute().inset_0().child(plot))))
        .child(div().pl(px(56.)).flex().justify_between().text_size(px(10.5)).text_color(theme::faint()).child(first).child(last))
}

// ── Peças de desenho ────────────────────────────────────────────────────────

/// Fundo da página inteira no padrão das páginas soltas (a de Configurações): na caixa solta vira painel.
pub(super) fn page_frame(content: Div) -> AnyElement {
    if theme::is_floating() {
        div().size_full().p(px(10.)).child(content.rounded(px(theme::panel_radius())).border_1().border_color(theme::border()).bg(theme::chrome())
            .shadow(theme::panel_shadow()).overflow_hidden()).into_any_element()
    } else { content.bg(theme::chrome()).into_any_element() }
}

/// Cartão com título e explicação, na superfície das caixas das Configurações.
pub(super) fn card(title: String, hint: Option<String>) -> Div {
    card_plain().child(div().flex().flex_col().gap(px(3.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(hint.map(|h| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(h))))
}

pub(super) fn card_plain() -> Div {
    div().w_full().min_w_0().p(px(16.)).rounded(px(14.)).border_1().border_color(theme::border()).bg(theme::boxed()).flex().flex_col().gap(px(12.))
}

pub(super) fn field(label: String, control: AnyElement) -> Div {
    div().flex().flex_col().gap(px(5.)).child(div().text_size(px(12.)).text_color(theme::muted()).child(label)).child(control)
}

pub(super) fn swatch(color: Hsla) -> Div { div().size(px(9.)).flex_shrink_0().rounded(px(2.)).bg(color) }

pub(super) fn hint_text(text: String) -> Div { div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text) }

pub(super) fn note_box(text: String, color: Hsla) -> Div {
    div().px(px(14.)).py(px(10.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::inset())
        .text_size(px(13.)).text_color(color).whitespace_normal().child(text)
}

pub(super) fn loading_state() -> Div {
    div().py(px(40.)).flex().items_center().justify_center().gap(px(10.)).text_color(theme::muted())
        .child(chrome::Spinner::new("costs-loading", IconName::LoaderCircle, px(16.), theme::muted())).child(web("comum_carregando"))
}

pub(super) fn empty_state(text: String) -> Div {
    div().py(px(18.)).flex().justify_center().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text)
}

pub(super) fn error_state(error: String, retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().py(px(32.)).flex().flex_col().items_center().gap(px(10.))
        .child(div().text_size(px(13.5)).text_color(theme::warning()).whitespace_normal().child(error))
        .child(Button::new("costs-retry").outline().small().label(web("config_server_tentar_de_novo")).on_click(retry))
}

/// Servidor antigo não manda o custo por tipo da sessão: fica só o volume.
fn with_cost(text: String, cost: Option<f64>, rate: Option<f64>) -> String {
    match cost { Some(cost) => format!("{text} · {}", money2(cost, rate)), None => text }
}

/// O `card` com ícone ao lado do título.
pub(crate) fn icon_card(icon: IconName, title: String, hint: Option<String>) -> Div { card_plain().child(card_head(icon, title, hint)) }

fn card_head(icon: IconName, title: String, hint: Option<String>) -> Div {
    div().flex().flex_col().gap(px(3.))
        .child(div().flex().items_center().gap(px(8.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD)
            .child(chrome::small_icon(icon, 16., theme::accent())).child(title))
        .children(hint.map(|h| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(h)))
}

/// Barra de 100% com uma fatia por valor positivo.
pub(super) fn stack_bar(parts: Vec<(f64, Hsla)>) -> Div {
    let total: f64 = parts.iter().map(|p| p.0.max(0.)).sum();
    div().h(px(28.)).w_full().flex().gap(px(2.)).rounded(px(8.)).overflow_hidden()
        .children(parts.into_iter().filter(|p| p.0 > 0. && total > 0.).map(|(v, c)| div().h_full().bg(c).flex_basis(px(0.)).flex_grow(v as f32)))
}

/// As colunas de uma linha de "Quem gastou": posição, nome com o apoio embaixo, a barra e o valor; o fim fica livre para o X.
fn rank_cells(n: usize, name: String, sub: Option<String>, bar: AnyElement, value: String) -> Div {
    div().w_full().flex().items_center().gap(px(12.))
        .child(div().w(px(28.)).flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(n.to_string()))
        .child(div().flex_1().min_w_0().flex().flex_col().items_start()
            .child(div().w_full().truncate().text_left().text_size(px(14.)).child(name))
            .children(sub.map(|s| div().w_full().truncate().text_left().text_size(px(12.)).text_color(theme::muted()).child(s))))
        .child(bar)
        .child(div().w(px(110.)).flex_shrink_0().flex().justify_end().text_size(px(14.)).whitespace_nowrap().child(value))
        .child(div().w(px(28.)).flex_shrink_0())
}

/// A barra fina do ranking: o tamanho é a fatia do maior e as cores, os tipos de token.
fn rank_bar(id: String, parts: Vec<(f64, Hsla)>, share: f64, motion: Option<u64>) -> AnyElement {
    let share = share.clamp(0.015, 1.) as f32;
    week::animated(div().w(px(160.)).h(px(6.)).flex_shrink_0().rounded_full().bg(track()), id, motion, 600, move |t| {
        div().h_full().w(relative(share * t)).flex().rounded_full().overflow_hidden()
            .children(parts.iter().filter(|p| p.0 > 0.).map(|(v, c)| div().h_full().bg(*c).flex_basis(px(0.)).flex_grow(*v as f32)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn combo(dia: &str, source: &str, model: &str, sub: bool, id: &str, cost: f64) -> Combo {
        Combo { dia: dia.into(), provider: "p".into(), source: source.into(), project: "/x/proj".into(), model: model.into(), subagente: sub,
            session_ids: Some(vec![id.into()]), input: 10., output: 5., cost, ..Default::default() }
    }

    #[test]
    fn cut_sums_sessions_once_and_separates_subagents() {
        let rows = [combo("2026-09-01", "claude", "m", false, "a", 1.), combo("2026-09-02", "claude", "m", false, "a", 2.),
            combo("2026-09-02", "codex", "m", true, "b", 4.)];
        let all: Vec<&Combo> = rows.iter().collect();
        let total = sum(&all);
        assert_eq!((total.sessions, total.subagentes, total.cost), (2., 1., 7.));
        let mut f = Filter::default();
        f.set(Dim::Source, vec!["codex".into()], true);
        assert_eq!(sum(&filtered(&rows, &f)).cost, 4.);
        // Sem detalhamento o recorte volta a uma dimensão e um valor.
        f.set(Dim::Model, vec!["m".into(), "n".into()], false);
        assert!(f.get(Dim::Source).is_empty() && f.get(Dim::Model) == ["m".to_owned()]);
        assert_eq!(group(&all, Dim::Source)[0].key, "codex");
    }

    #[test]
    fn a_reported_zero_is_free_and_a_missing_price_is_unknown() {
        let gift = Combo { free_tokens: 15., ..combo("2026-09-01", "opencode", "gift", false, "a", 0.) };
        let missing = combo("2026-09-01", "opencode", "gift", false, "b", 0.);
        let free = sum(&[&gift]);
        assert!(free.free() && !free.unknown() && gift.free());
        let mixed = sum(&[&gift, &missing]);
        assert!(mixed.unknown() && !mixed.free() && !missing.free());
        let paid = sum(&[&gift, &combo("2026-09-01", "opencode", "gift", false, "c", 1.)]);
        assert!(!paid.free() && !paid.unknown());
    }

    #[test]
    fn merge_sums_machines_and_names_who_stayed_out() {
        let report = |cost: f64, id: &str| Report { totals: Bucket { sessions: 1., cost, ..Default::default() },
            by_model: vec![Bucket { key: "m".into(), cost, ..Default::default() }], combos: vec![combo("2026-09-01", "claude", "m", false, id, cost)],
            anterior: Some(Bucket { cost: 1., ..Default::default() }), cache_detailed: true, ..Default::default() };
        let part = |id: &str, label: &str, part| MachinePart { id: id.into(), label: label.into(), part };
        let parts = vec![part("a", "casa", Part::Ok(report(2., "s1"))), part("b", "notebook", Part::Ok(report(3., "s2"))),
            part("c", "vps", Part::Failed("x".into())), part("d", "velho", Part::Mismatched(Some(5.)))];
        let merged = merge_costs(&parts);
        assert_eq!((merged.totals.cost, merged.by_model.len(), merged.by_model[0].cost, merged.usd_brl), (5., 1, 5., Some(5.)));
        assert_eq!(merged.by_machine.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        let mut f = Filter::default();
        f.set(Dim::Machine, vec!["a".into()], true);
        assert_eq!(sum(&filtered(&merged.combos, &f)).cost, 2.);
        assert_eq!(merged.anterior.map(|a| a.cost), Some(2.));
        let partial = Partial::of(&parts);
        assert_eq!((partial.failed, partial.mismatched), (vec!["vps".to_owned()], vec!["velho".to_owned()]));
        // Uma máquina sem detalhamento derruba o cruzamento de todas, e uma sem anterior derruba a comparação.
        let bare = Report { combos: Vec::new(), anterior: None, ..report(1., "s3") };
        let merged = merge_costs(&[part("a", "casa", Part::Ok(report(2., "s1"))), part("e", "antiga", Part::Ok(bare))]);
        assert!(merged.combos.is_empty() && merged.anterior.is_none());
    }

    #[test]
    fn forecast_and_outliers_follow_the_expo() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        let mut days = vec![("2026-10-31".to_owned(), 50.)];
        days.extend((1..=10).map(|d| (format!("2026-11-{d:02}"), 10.)));
        let f = month_forecast(&days, today, false).unwrap();
        assert_eq!((f.mtd, f.projected, f.days_in_month, f.cumulative.len(), f.last_month), (100., 300., 30, 10, None));
        assert_eq!(month_forecast(&days, today, true).unwrap().last_month, None);
        days.push(("2026-10-01".to_owned(), 5.));
        assert_eq!(month_forecast(&days, today, true).unwrap().last_month, Some(55.));
        assert_eq!(month_forecast(&[("2026-11-10".into(), 70.)], today, false).unwrap().projected, 70. + 10. * 20.);
        assert!(month_forecast(&[("2026-10-31".into(), 5.)], today, false).is_none());
        let mut values = vec![10.; 10];
        values.push(100.);
        assert_eq!(outliers(&values).iter().filter(|o| **o).count(), 1);
        assert!(outliers(&values)[10]);
        assert_eq!(outliers(&[1., 100.]), vec![false, false]);
    }

    #[test]
    fn formats_and_free_models_follow_the_web() {
        assert!(is_free("kimi-k3-free:high") && is_free("x/free") && is_free("m:free") && !is_free("freedom") && !is_free("carefree"));
        assert_eq!(days_between("2026-09-28", "2026-10-02", 1).len(), 5);
        assert_eq!(monday("2026-09-27"), "2026-09-21");
        assert_eq!(compare_series(&[&combo("2026-09-01", "c", "m", false, "a", 1.), &combo("2026-09-03", "c", "m", false, "a", 1.)],
            Dim::Source, &["c".into()], Metric::Cost, false).len(), 3);
    }
}
