//! A lista do OpenCode nos dois seletores de modelo. O mesmo modelo se repete em vários provedores: aqui cada um é uma linha
//! só, por família, e quem o oferece vem ao lado em "Usar por". O celular segue as mesmas regras em
//! `packages/core/src/openCodeOffers.ts`; mudou aqui, muda lá.
use super::*;
use crate::app::{mention::fold_text, model_mention::search_words};
use crate::appearance::{self, OpenCodePicker};
use hangar_api::agent_models::ModelOffer;
use std::cmp::Ordering;

pub(in crate::app) const ALL: &str = "all";
const FREE: &str = "free";
const GO: &str = "opencode-go";
const ZEN: &str = "opencode";
/// Até aqui a lista cabe sem famílias.
const FLAT_MAX: usize = 12;
const NEWEST: usize = 6;
const RECENTS: usize = 3;
const REMEMBERED: usize = 8;

/// Um modelo num provedor.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Offered { pub(in crate::app) id: String, pub(in crate::app) label: String, pub(in crate::app) offer: ModelOffer }

/// Clique que muda a lista sem escolher modelo.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Step { Family(String), Older, Filter(String) }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Block { Favorites, Recents, Families }

/// `all`: os provedores do modelo como posições nas ofertas, o preferido antes; `routes`, os que passam no filtro. Família
/// vazia é o grupo dos que não têm uma.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Row {
    Model { label: String, routes: Vec<usize>, all: Vec<usize>, nested: bool },
    Family { name: String, count: usize, sample: String, open: bool },
    Older(usize),
    SearchAll(usize),
}

impl Row {
    /// O que o clique faz na lista; `None` na linha de modelo.
    pub(in crate::app) fn step(&self) -> Option<Step> {
        match self {
            Self::Model { .. } => None,
            Self::Family { name, .. } => Some(Step::Family(name.clone())),
            Self::Older(_) => Some(Step::Older),
            Self::SearchAll(_) => Some(Step::Filter(ALL.into())),
        }
    }

    pub(in crate::app) fn nested(&self) -> bool { matches!(self, Self::Model { nested: true, .. } | Self::Older(_)) }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Line { pub(in crate::app) title: Option<Block>, pub(in crate::app) row: Row }

/// O que a pessoa deixou na lista: o filtro fica guardado; a família aberta vale até fechar.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct State { filter: String, recents: Vec<String>, family: Option<String>, older: bool }

impl State {
    /// Os recentes são os de quando a lista abriu: escolher um modelo não muda as linhas embaixo do ponteiro.
    pub(in crate::app) fn opened(current: &str) -> Self {
        let saved = saved();
        let recents = std::iter::once(current.to_owned()).chain(saved.recents).filter(|id| !id.is_empty()).collect();
        Self { filter: saved.filter, recents, family: None, older: false }
    }

    pub(in crate::app) fn apply(&mut self, step: Step, runtime: &tokio::runtime::Runtime) {
        self.older = step == Step::Older;
        match step {
            Step::Older => {}
            Step::Family(name) => self.family = (self.family.as_ref() != Some(&name)).then_some(name),
            Step::Filter(filter) => {
                self.family = None;
                self.filter.clone_from(&filter);
                update(runtime.handle(), move |saved| saved.filter = filter);
            }
        }
    }
}

/// O que está gravado, visto pelos dois seletores: quem abre logo depois não lê do disco o que ainda está sendo escrito.
static SAVED: std::sync::Mutex<Option<OpenCodePicker>> = std::sync::Mutex::new(None);

fn saved() -> OpenCodePicker {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(read).clone()
}

/// Ilegível começa vazio: a próxima escolha o regrava.
fn read() -> OpenCodePicker {
    appearance::opencode_picker_path().and_then(|path| appearance::read_json(&path).unwrap_or_else(|error| { crate::log_line(&error); None })).unwrap_or_default()
}

fn update(runtime: &tokio::runtime::Handle, change: impl FnOnce(&mut OpenCodePicker)) {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let (value, generation) = {
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        let value = saved.get_or_insert_with(read);
        change(value);
        (value.clone(), GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)
    };
    runtime.spawn_blocking(move || {
        if let Err(error) = appearance::save_json(appearance::opencode_picker_path(), generation, &WRITTEN, &value) {
            crate::log_line(&format!("filtro do OpenCode não gravou: {error}"));
        }
    });
}

/// Uma sessão abriu ou trocou para este modelo.
pub(in crate::app) fn remember(id: &str, runtime: &tokio::runtime::Handle) {
    if id.is_empty() { return; }
    let id = id.to_owned();
    update(runtime, move |saved| {
        saved.recents.retain(|known| *known != id);
        saved.recents.insert(0, id);
        saved.recents.truncate(REMEMBERED);
    });
}

/// Preço zerado de outro provedor costuma ser login por assinatura: vem antes do que é cobrado por uso.
fn rank(offer: &ModelOffer) -> f64 {
    if offer.free { return 0.; }
    if offer.provider == GO { return 1.; }
    offer.price.map_or(f64::INFINITY, |(input, output)| 2. + input + output)
}

fn by_rank(a: &ModelOffer, b: &ModelOffer) -> Ordering { rank(a).total_cmp(&rank(b)) }

/// O grátis do OpenCode tem filtro próprio: no dele ficam os pagos.
fn within(offer: &ModelOffer, filter: &str) -> bool {
    match filter { ALL => true, FREE => offer.free, id => offer.provider == id && !(id == ZEN && offer.free) }
}

struct Merged { label: String, family: String, order: u32, released: i64, routes: Vec<usize>, all: Vec<usize> }

fn merge(rows: &[Offered]) -> Vec<Merged> {
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut models: Vec<Merged> = Vec::new();
    for (n, Offered { offer, .. }) in rows.iter().enumerate() {
        let ix = *at.entry(&offer.same).or_insert_with(|| {
            models.push(Merged { label: String::new(), family: offer.family.clone().unwrap_or_default(), order: offer.family_order, released: 0, routes: Vec::new(), all: Vec::new() });
            models.len() - 1
        });
        models[ix].released = models[ix].released.max(offer.released);
        models[ix].all.push(n);
    }
    let mut sizes: HashMap<String, usize> = HashMap::new();
    for model in &mut models {
        model.all.sort_by(|&a, &b| by_rank(&rows[a].offer, &rows[b].offer));
        model.label = model.all.iter().find(|&&n| !rows[n].offer.free).map_or_else(|| {
            let label = &rows[model.all[0]].label;
            label.strip_suffix(" Free").unwrap_or(label).to_owned()
        }, |&n| rows[n].label.clone());
        *sizes.entry(model.family.clone()).or_default() += 1;
    }
    for model in &mut models {
        if sizes[&model.family] == 1 { model.family.clear(); }
        if model.family.is_empty() { model.order = u32::MAX; }
    }
    models.sort_by(|a, b| a.order.cmp(&b.order)
        .then_with(|| a.family.to_lowercase().cmp(&b.family.to_lowercase())).then_with(|| a.family.cmp(&b.family)).then_with(|| b.released.cmp(&a.released)));
    models
}

/// Todos os provedores do modelo de `id`, o preferido antes.
pub(in crate::app) fn routes(rows: &[Offered], id: &str) -> Vec<usize> {
    let Some(same) = rows.iter().find(|row| row.id == id).map(|row| &row.offer.same) else { return Vec::new() };
    let mut found: Vec<usize> = (0..rows.len()).filter(|&n| rows[n].offer.same == *same).collect();
    found.sort_by(|&a, &b| by_rank(&rows[a].offer, &rows[b].offer));
    found
}

pub(in crate::app) struct Filter { pub(in crate::app) id: String, name: String, count: usize, on: bool }

/// Todos, grátis e cada provedor, com quantos modelos cada um mostra.
pub(in crate::app) fn filters(rows: &[Offered], state: &State) -> Vec<Filter> {
    let on = known_filter(rows, &state.filter);
    let mut ids: Vec<(&str, String)> = vec![(ALL, tr_shared("model_picker_all", &[])), (FREE, tr_shared("model_picker_free", &[]))];
    for Offered { offer, .. } in rows {
        if ids.iter().any(|(id, _)| *id == offer.provider) { continue; }
        let name = offer.provider_name.strip_prefix("OpenCode ").filter(|rest| !rest.is_empty()).unwrap_or(&offer.provider_name);
        ids.push((&offer.provider, name.to_owned()));
    }
    ids.sort_by_key(|(id, _)| match *id { ALL => 0, FREE => 1, GO => 2, ZEN => 3, _ => 4 });
    ids.into_iter().map(|(id, name)| {
        let count = rows.iter().filter(|row| within(&row.offer, id)).map(|row| &row.offer.same).collect::<HashSet<_>>().len();
        Filter { id: id.to_owned(), name, count, on: id == on }
    }).filter(|filter| filter.id == ALL || filter.count > 0).collect()
}

/// O filtro guardado pode ser de um provedor que saiu.
fn known_filter<'a>(rows: &[Offered], filter: &'a str) -> &'a str { if rows.iter().any(|row| within(&row.offer, filter)) { filter } else { ALL } }

/// Há um filtro escondendo parte da lista.
pub(in crate::app) fn narrowed(rows: &[Offered], state: &State) -> bool { known_filter(rows, &state.filter) != ALL }

/// `filtered`: a lista obedece ao filtro; na busca aberta de outra aba, não. Favoritos vêm como ids do OpenCode.
/// `elsewhere`: resultados de outros agentes que o filtro esconde, contados em "Buscar em todos".
pub(in crate::app) fn lines(rows: &[Offered], state: &State, filtered: bool, query: &str, favorites: &[String], elsewhere: usize) -> Vec<Line> {
    let words = search_words(query);
    let filter = if filtered { known_filter(rows, &state.filter) } else { ALL };
    // Na lista que mistura agentes a busca também acha pelo nome deste.
    let finds = |text: &str| words.iter().all(|word| text.contains(word.as_str()) || (!filtered && word.len() > 3 && "opencode".starts_with(word.as_str())));
    let route_text = |model: &Merged, n: usize| fold_text(&format!("{} {} {} {} {}", model.label, model.family, rows[n].label, rows[n].offer.provider_name, rows[n].id));
    let hits: Vec<Merged> = merge(rows).into_iter()
        .filter(|model| words.is_empty() || finds(&model.all.iter().map(|&n| route_text(model, n)).collect::<Vec<_>>().join(" "))).collect();
    let found = hits.len() + elsewhere;
    let pool: Vec<Merged> = hits.into_iter().filter_map(|mut model| {
        model.routes = model.all.iter().copied().filter(|&n| within(&rows[n].offer, filter)).collect();
        // Quem busca pelo provedor quer o modelo por ele, e não pelo preferido.
        if !words.is_empty() { model.routes = narrow(&model.routes, |n| finds(&route_text(&model, n))); }
        (!model.routes.is_empty()).then_some(model)
    }).collect();
    let line = |model: &Merged, nested: bool| Line { title: None, row: Row::Model { label: model.label.clone(), routes: model.routes.clone(), all: model.all.clone(), nested } };
    if pool.is_empty() { return if found > 0 { vec![Line { title: None, row: Row::SearchAll(found) }] } else { Vec::new() }; }
    if !words.is_empty() || pool.len() <= FLAT_MAX { return pool.iter().map(|model| line(model, false)).collect(); }
    let mut taken: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for (block, ids, most) in [(Block::Favorites, favorites, usize::MAX), (Block::Recents, state.recents.as_slice(), RECENTS)] {
        let mut title = Some(block);
        let mut left = most;
        for id in ids {
            let Some(at) = pool.iter().position(|model| model.all.iter().any(|&n| rows[n].id == *id)).filter(|_| left > 0) else { continue };
            if !taken.insert(at) { continue; }
            left -= 1;
            // O provedor marcado ou usado vem antes do preferido; os outros ficam, para a linha achar o que está em uso.
            let mut routes = pool[at].routes.clone();
            routes.sort_by_key(|&n| if block == Block::Favorites { !favorites.contains(&rows[n].id) } else { rows[n].id != *id });
            out.push(Line { title: title.take(), row: Row::Model { label: pool[at].label.clone(), routes, all: pool[at].all.clone(), nested: false } });
        }
    }
    let mut title = Some(Block::Families);
    for list in pool.chunk_by(|a, b| a.family == b.family) {
        let name = list[0].family.clone();
        let open = state.family.as_ref() == Some(&name);
        let sample = list.iter().take(3).map(|model| sample(&model.label, &name)).collect::<Vec<_>>().join(", ");
        out.push(Line { title: title.take(), row: Row::Family { name, count: list.len(), sample, open } });
        if !open { continue; }
        let shown = if !state.older && list.len() > NEWEST + 1 { NEWEST } else { list.len() };
        out.extend(list[..shown].iter().map(|model| line(model, true)));
        if shown < list.len() { out.push(Line { title: None, row: Row::Older(list.len() - shown) }); }
    }
    out
}

/// Só os provedores que `keep` quer; sem nenhum, ficam todos.
fn narrow(routes: &[usize], keep: impl Fn(usize) -> bool) -> Vec<usize> {
    let kept: Vec<usize> = routes.iter().copied().filter(|&n| keep(n)).collect();
    if kept.is_empty() { routes.to_vec() } else { kept }
}

/// Os nomes em "Usar por", com o id do modelo quando um provedor oferece dois com o mesmo nome.
pub(in crate::app) fn route_names(routes: &[(&str, &ModelOffer)]) -> Vec<String> {
    routes.iter().map(|(id, offer)| {
        let twin = routes.iter().any(|(other, o)| other != id && o.provider == offer.provider && o.free == offer.free);
        if twin { format!("{} · {}", offer.provider_name, id.split_once('/').map_or(*id, |(_, model)| model)) } else { offer.provider_name.clone() }
    }).collect()
}

/// O nome sem a família da frente: "Opus 5.6" na de Claude.
fn sample<'a>(label: &'a str, family: &str) -> &'a str {
    label.get(..family.len()).filter(|front| front.eq_ignore_ascii_case(family))
        .map(|_| label[family.len()..].trim_start_matches([' ', '-'])).filter(|rest| !rest.is_empty()).unwrap_or(label)
}

pub(in crate::app) fn favorite_key(id: &str) -> String { format!("opencode:{id}") }

/// Os favoritos do OpenCode, só os ids.
pub(in crate::app) fn starred(favorites: &[String]) -> Vec<String> {
    favorites.iter().filter_map(|key| key.strip_prefix("opencode:")).map(str::to_owned).collect()
}

/// A estrela vale para o modelo: acende por qualquer provedor, e apagar tira de todos. Devolve se está acesa e as chaves que o
/// clique muda.
pub(in crate::app) fn star_keys(all: impl Iterator<Item = String>, shown: String, favorites: &[String]) -> (bool, Vec<String>) {
    let on: Vec<String> = all.filter(|key| favorites.contains(key)).collect();
    if on.is_empty() { (false, vec![shown]) } else { (true, on) }
}

pub(in crate::app) fn block_title(block: Block) -> String {
    match block {
        Block::Favorites => tr("picker_favorites"),
        Block::Recents => tr_shared("model_picker_recent", &[]),
        Block::Families => tr_shared("model_picker_families", &[]),
    }
}

fn usd(value: f64) -> String {
    let text = crate::app::costs::dec(value, 3);
    let mark = if tr("decimal") == "," { ',' } else { '.' };
    if text.contains(mark) { text.trim_end_matches('0').trim_end_matches(mark).to_owned() } else { text }
}

pub(in crate::app) fn priced(offer: &ModelOffer) -> bool { !offer.free && offer.provider != GO && offer.price.is_some_and(|(input, output)| input + output > 0.) }

/// O custo por este provedor. Preço zerado fora do OpenCode não é grátis nem se sabe o que é: fica sem rótulo.
fn pay(offer: &ModelOffer) -> Option<(String, Hsla)> {
    if offer.free { return Some((tr_shared("model_picker_free", &[]), theme::success_text())); }
    if offer.provider == GO { return Some((tr_shared("model_picker_go_plan", &[]), theme::accent_text())); }
    offer.price.filter(|_| priced(offer)).map(|(input, output)| (format!("US$ {} / {}", usd(input), usd(output)), theme::muted()))
}

fn pay_tag(offer: &ModelOffer) -> Option<Div> {
    pay(offer).map(|(text, color)| div().flex_none().text_size(px(12.5)).text_color(color).child(text))
}

/// A ponta da linha de um modelo: o custo e a estrela.
/// `named`: diz também o provedor, na busca que junta os agentes.
pub(in crate::app) fn model_end(offer: &ModelOffer, named: bool, star: AnyElement) -> AnyElement {
    div().flex_none().flex().items_center().gap(px(8.))
        .when(named, |el| el.child(div().max_w(px(110.)).truncate().text_size(px(12.5)).text_color(theme::faint()).child(offer.provider_name.clone())))
        .children(pay_tag(offer)).child(star).into_any_element()
}

/// O recuo dos modelos dentro da família aberta.
pub(in crate::app) fn nested_row(row: impl IntoElement, nested: bool) -> Div {
    div().flex_none().when(nested, |el| el.ml(px(13.)).pl(px(5.)).border_l_1().border_color(theme::border())).child(row)
}

/// A linha que não é de modelo.
pub(in crate::app) fn step_row(slot: &str, row: &Row, lit: bool) -> Option<Button> {
    match row {
        Row::Model { .. } => None,
        Row::Family { name, count, sample, open } => Some(family_row(slot, name, *count, sample, *open, lit)),
        Row::Older(count) => Some(older_row(slot, *count, lit)),
        Row::SearchAll(count) => Some(search_all_row(slot, *count)),
    }
}

fn family_row(slot: &str, name: &str, count: usize, sample: &str, open: bool, lit: bool) -> Button {
    let shown = if name.is_empty() { tr_shared("model_picker_other", &[]) } else { name.to_owned() };
    popup::row(SharedString::from(format!("{slot}-family-{name}")), false).py(px(8.)).accessibility_label(format!("{shown}, {count}")).aria_expanded(open)
        .when(lit, |el| el.bg(theme::text().opacity(0.09)))
        .child(div().w_full().flex().items_center().gap(px(8.))
            .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint()))
            .child(div().flex_none().text_size(px(15.)).font_weight(FontWeight::NORMAL).child(shown))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(theme::faint()).when(!open, |el| el.child(sample.to_owned())))
            .child(div().flex_none().text_size(px(12.5)).text_color(theme::faint()).child(count.to_string())))
}

fn older_row(slot: &str, count: usize, lit: bool) -> Button {
    popup::row(SharedString::from(format!("{slot}-older")), false).py(px(8.)).when(lit, |el| el.bg(theme::text().opacity(0.09)))
        .child(div().w_full().text_size(px(13.5)).text_color(theme::muted()).child(tr_shared("model_picker_older", &[("n", &count.to_string())])))
}

/// Nada neste filtro, com a saída para todos.
fn search_all_row(slot: &str, count: usize) -> Button {
    popup::row(SharedString::from(format!("{slot}-search-all")), false).py(px(16.))
        .child(div().w_full().flex().flex_col().items_center().gap(px(6.)).text_size(px(13.))
            .child(div().text_color(theme::muted()).child(tr_shared("model_picker_none_here", &[])))
            .child(div().text_color(theme::accent_text()).child(tr_shared("model_picker_search_all", &[("n", &count.to_string())]))))
}

pub(in crate::app) fn filter_button(slot: &str, filter: &Filter, cx: &App) -> Button {
    let (fill, ink, edge) = if filter.on { (theme::accent_dim(), theme::accent_text(), theme::accent()) } else { (transparent_black(), theme::muted(), theme::border()) };
    Button::new(SharedString::from(format!("{slot}-filter-{}", filter.id)))
        .custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(theme::hover()).active(theme::hover()))
        .h(px(26.)).px(px(8.)).rounded(px(7.)).border_1().border_color(edge).aria_selected(filter.on).accessibility_label(format!("{}, {}", filter.name, filter.count))
        .child(div().flex().items_center().gap(px(5.)).text_size(px(12.5)).child(div().max_w(px(170.)).truncate().child(filter.name.clone()))
            .child(div().opacity(0.7).child(filter.count.to_string())))
}

pub(in crate::app) fn filters_view(buttons: Vec<Button>) -> Div { div().flex_none().flex().flex_wrap().gap(px(4.)).px(px(4.)).pb(px(6.)).children(buttons) }

/// Um provedor do modelo em foco, na coluna ao lado.
pub(in crate::app) fn route_row(slot: &str, id: &str, name: String, offer: &ModelOffer, on: bool) -> Button {
    popup::row(SharedString::from(format!("{slot}-route-{id}")), false).py(px(7.)).aria_selected(on)
        .child(div().w_full().flex().items_center().gap(px(8.))
            .child(div().flex_none().size(px(14.)).rounded_full().map(|el| if on { el.border(px(4.5)).border_color(theme::accent()) } else { el.border(px(1.5)).border_color(theme::faint()) }))
            .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).font_weight(FontWeight::NORMAL).child(name))
            .children(pay_tag(offer)))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn row(provider: &str, name: &str, label: &str, family: &str, released: i64, price: (f64, f64)) -> Offered {
        let same = label.to_lowercase().replace([' ', '-'], "").replace("free", "");
        Offered { id: format!("{provider}/{label}"), label: label.into(), offer: ModelOffer { provider: provider.into(), provider_name: name.into(), free: label.ends_with("Free"),
            same, family: Some(family.into()), family_order: if family == "Claude" { 0 } else { 5 }, released, price: Some(price) } }
    }

    fn catalog() -> Vec<Offered> {
        let mut rows: Vec<Offered> = (0..9).map(|n| row("opencode", "OpenCode", &format!("Claude {n}"), "Claude", n, (4., 20.))).collect();
        rows.extend([row("venice", "Venice AI", "GLM 5.4", "GLM", 50, (2., 5.)), row("opencode", "OpenCode", "GLM-5.4", "GLM", 50, (4., 20.)),
            row("opencode-go", "OpenCode Go", "GLM-5.4", "GLM", 50, (4., 20.)), row("opencode", "OpenCode", "GLM-5.3", "GLM", 40, (4., 20.)),
            row("opencode", "OpenCode", "Muse 1 Free", "Muse", 30, (0., 0.)), row("venice", "Venice AI", "Arlen", "Arlen", 20, (4., 20.))]);
        rows
    }

    fn text(lines: Vec<Line>) -> Vec<String> {
        lines.into_iter().map(|line| match line.row {
            Row::Model { label, .. } => label,
            Row::Family { name, count, .. } => format!("> {name} {count}"),
            Row::Older(n) => format!("older {n}"),
            Row::SearchAll(n) => format!("all {n}"),
        }).collect()
    }

    #[test]
    fn families_start_closed_and_the_open_one_keeps_the_old_models_behind_a_row() {
        let rows = catalog();
        assert_eq!(text(lines(&rows, &State::default(), true, "", &[], 0)), ["> Claude 9", "> GLM 2", ">  2"], "família de um modelo só vai para o grupo sem nome");
        let mut state = State { family: Some("Claude".into()), ..Default::default() };
        assert_eq!(text(lines(&rows, &state, true, "", &[], 0))[..8], ["> Claude 9", "Claude 8", "Claude 7", "Claude 6", "Claude 5", "Claude 4", "Claude 3", "older 3"]);
        state.older = true;
        assert!(text(lines(&rows, &state, true, "", &[], 0)).contains(&"Claude 0".to_owned()));
    }

    #[test]
    fn a_model_of_many_providers_is_one_row_with_the_plan_before_the_cheapest() {
        let rows = catalog();
        let order: Vec<&str> = routes(&rows, "venice/GLM 5.4").into_iter().map(|n| rows[n].offer.provider.as_str()).collect();
        assert_eq!(order, ["opencode-go", "venice", "opencode"]);
        assert_eq!(text(lines(&rows, &State::default(), true, "glm 5.4", &[], 0)), ["GLM-5.4"]);
    }

    #[test]
    fn favorites_and_recents_come_first_without_repeating_a_model() {
        let state = State { recents: vec!["opencode/GLM-5.4".into(), "venice/Arlen".into()], ..Default::default() };
        let found = lines(&catalog(), &state, true, "", &["venice/GLM 5.4".into(), "saiu/da-lista".into()], 0);
        assert_eq!(found.iter().filter_map(|line| line.title).collect::<Vec<_>>(), [Block::Favorites, Block::Recents, Block::Families]);
        assert_eq!(text(found)[..2], ["GLM-5.4", "Arlen"]);
        let zen = State { filter: "opencode".into(), ..Default::default() };
        let mut many = catalog();
        many.extend((20..23).map(|n| row("opencode", "OpenCode", &format!("Claude {n}"), "Claude", n, (4., 20.))));
        assert_eq!(lines(&many, &zen, true, "", &["venice/GLM 5.4".into()], 0)[0].title, Some(Block::Favorites), "favorito por provedor fora do filtro");
        let all = || ["opencode:venice/a", "opencode:opencode/a"].map(str::to_owned).into_iter();
        assert_eq!(star_keys(all(), "opencode:opencode/a".into(), &["opencode:venice/a".into()]), (true, vec!["opencode:venice/a".to_owned()]));
        assert_eq!(star_keys(all(), "opencode:opencode/a".into(), &[]), (false, vec!["opencode:opencode/a".to_owned()]));
    }

    #[test]
    fn search_stars_and_recents_keep_the_provider_the_person_asked_for() {
        let rows = catalog();
        let lead = |lines: Vec<Line>| lines.into_iter().filter_map(|line| if let Row::Model { routes, .. } = line.row { Some(rows[routes[0]].id.clone()) } else { None }).collect::<Vec<_>>();
        let state = State::default();
        assert_eq!(lead(lines(&rows, &state, true, "venice glm", &[], 0)), ["venice/GLM 5.4"]);
        assert_eq!(lead(lines(&rows, &state, true, "", &["venice/GLM 5.4".into()], 0)), ["venice/GLM 5.4"]);
        let used = State { recents: vec!["opencode/GLM-5.4".into()], ..Default::default() };
        assert_eq!(lead(lines(&rows, &used, true, "", &[], 0)), ["opencode/GLM-5.4"]);
        assert_eq!(lead(lines(&rows, &state, false, "opencode arlen", &[], 0)), ["venice/Arlen"], "misturada, acha pelo nome do agente");
        assert!(lines(&rows, &state, true, "opencode arlen", &[], 0).is_empty());
    }

    #[test]
    fn twin_models_of_one_provider_show_their_ids() {
        let one = row("venice", "Venice AI", "GLM", "GLM", 1, (4., 20.)).offer;
        assert_eq!(route_names(&[("venice/a", &one), ("venice/b", &one)]), ["Venice AI · a", "Venice AI · b"]);
        assert_eq!(route_names(&[("venice/a", &one)]), ["Venice AI"]);
    }

    #[test]
    fn filters_count_models_and_the_search_obeys_the_chosen_one() {
        let rows = catalog();
        let counts: Vec<(String, usize)> = filters(&rows, &State::default()).into_iter().map(|filter| (filter.id, filter.count)).collect();
        let wanted = [("all", 13), ("free", 1), ("opencode-go", 1), ("opencode", 11), ("venice", 2)].map(|(id, n)| (id.to_owned(), n));
        assert_eq!(counts, wanted);
        let go = State { filter: "opencode-go".into(), ..Default::default() };
        assert_eq!(text(lines(&rows, &go, true, "arlen", &[], 0)), ["all 1"]);
        assert_eq!(text(lines(&rows, &go, false, "arlen", &[], 0)), ["Arlen"]);
        assert_eq!(text(lines(&rows, &go, true, "sol", &[], 2)), ["all 2"], "o que só outro agente tem também conta");
        let gone = State { filter: "provedor-que-saiu".into(), ..Default::default() };
        assert_eq!(text(lines(&rows, &gone, true, "", &[], 0)).len(), 3, "filtro de provedor que saiu volta a todos");
        assert_eq!(text(lines(&rows, &State { filter: "free".into(), ..Default::default() }, true, "", &[], 0)), ["Muse 1"]);
    }

    #[test]
    fn a_zero_price_outside_opencode_is_not_called_free() {
        let zero = row("openai", "OpenAI", "GPT-6", "GPT", 1, (0., 0.));
        assert!(pay(&zero.offer).is_none() && !priced(&zero.offer));
        assert_eq!(sample("Claude Opus 5.6", "Claude"), "Opus 5.6");
        assert_eq!(sample("Obliteratus Kimi", "Kimi"), "Obliteratus Kimi");
    }
}
