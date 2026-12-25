//! Seletor de modelos no estilo do T3 Code, no lugar do menu simples de modelo: trilho com os favoritos, o agente
//! da sessão e o Codex que pode receber a conversa; busca sempre à vista; estrela de favorito e Ctrl+1…9 por linha;
//! "Mostrar mais" quando a lista é longa, menos no OpenCode, que agrupa por família (`offers.rs`); ao lado, o raciocínio do
//! modelo em foco; embaixo, a velocidade.
//! Escolher um modelo do Codex numa sessão Claude pede a troca de agente (`POST /conta` com `when_idle`): com a
//! sessão trabalhando, o servidor espera o turno acabar, e o que for enviado no meio vai ao modelo novo.
use super::*;
use hangar_api::session::HandoffState;

pub(super) const FAVORITES: &str = "favorites";
/// Linhas da aba antes do "Mostrar mais".
const SHORT: usize = 6;
/// Largura do trilho e da coluna de raciocínio.
const RAIL: f32 = 50.;
const REASONING: f32 = 240.;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Pick { Apply, Handoff { credential: String, model: String, effort: Option<String> }, More, List(offers::Step) }

impl Pick {
    fn is_model(&self) -> bool { !matches!(self, Self::More | Self::List(_)) }
}

/// Uma linha da lista agrupada do OpenCode. `routes` são todos os provedores do modelo, vazio nas linhas que não são modelo.
#[derive(Clone)]
pub(super) struct OfferLine { title: Option<offers::Block>, row: offers::Row, routes: Vec<Choice> }

pub(super) fn offer_of(model: &Value) -> Option<hangar_api::agent_models::ModelOffer> {
    <hangar_api::agent_models::ModelOffer as serde::Deserialize>::deserialize(model.get("offer")?).ok()
}

/// As ofertas das linhas do OpenCode; `None` com servidor antigo, que não as manda: ali a lista segue por provedor.
fn offered<'a>(rows: impl IntoIterator<Item = &'a Choice>) -> Option<Vec<offers::Offered>> {
    let found: Option<Vec<_>> = rows.into_iter()
        .map(|c| Some(offers::Offered { id: c.key.strip_prefix("opencode:")?.to_owned(), label: c.label.clone(), offer: c.offer.clone()? })).collect();
    found.filter(|list| !list.is_empty())
}

/// A lista agrupada como linhas do seletor: a de um modelo é a do provedor em uso ou a do preferido.
fn offer_choices(rows: &[Choice], found: &[offers::Offered], state: &offers::State, filtered: bool, query: &str, favorites: &[String], elsewhere: usize) -> Vec<Choice> {
    offers::lines(found, state, filtered, query, &offers::starred(favorites), elsewhere).into_iter().filter_map(|offers::Line { title, row }| {
        let (mut choice, routes) = if let offers::Row::Model { label, routes, all, .. } = &row {
            let at = routes.iter().copied().find(|&n| rows[n].current).unwrap_or(routes[0]);
            (Choice { label: label.clone(), ..rows[at].clone() }, all.iter().map(|&n| rows[n].clone()).collect())
        } else {
            let step = row.step()?;
            (Choice { label: String::new(), detail: String::new(), path: Vec::new(), body: Value::Null, current: false, enabled: true,
                provider: "opencode".into(), key: format!("list:{step:?}"), origin: None, offer: None, line: None, pick: Pick::List(step) }, Vec::new())
        };
        choice.line = Some(Box::new(OfferLine { title, row, routes }));
        Some(choice)
    }).collect()
}

/// Conta que recebe a conversa na troca: `credential` vai no pedido, `account`/`config_dir` leem o catálogo.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct HandoffAccount {
    pub(in crate::app) provider: String,
    pub(in crate::app) credential: String,
    pub(in crate::app) account: String,
    pub(in crate::app) config_dir: Option<String>,
    pub(in crate::app) label: String,
}

pub(super) const HANDOFF_PROVIDERS: [&str; 5] = ["claude", "antigravity", "codex", "kimi", "opencode"];

impl HandoffAccount {
    /// O OpenCode não tem conta: o login é de cada provedor dele, e o modelo escolhido já diz qual.
    pub(in crate::app) fn opencode() -> Self {
        Self { provider: "opencode".into(), credential: "opencode:default".into(), account: String::new(), config_dir: None, label: String::new() }
    }
}

pub(super) fn handoff_query(account: &HandoffAccount) -> Vec<(&'static str, String)> {
    match account.provider.as_str() {
        "claude" => {
            let mut q = vec![("provider", "claude".into())];
            if let Some(dir) = account.config_dir.as_deref().filter(|d| !d.is_empty()) {
                q.push(("config_dir", dir.to_owned()));
            }
            q
        }
        "codex" => {
            let mut q = vec![("provider", "codex".into())];
            if !account.account.is_empty() {
                q.push(("codex_account", account.account.clone()));
            }
            q
        }
        "antigravity" => {
            let mut q = vec![("provider", "antigravity".into())];
            if !account.account.is_empty() {
                q.push(("conta", account.account.clone()));
            }
            q
        }
        "kimi" => vec![("provider", "kimi".into())],
        other => vec![("provider", other.to_owned())],
    }
}

fn parse_handoff_models(provider: &str, credential: &str, catalog: &Value) -> Vec<Choice> {
    catalog.get("models").and_then(Value::as_array).into_iter().flatten()
        .filter(|m| m.get("hidden").and_then(Value::as_bool) != Some(true))
        .filter_map(|m| {
            let id = if provider == "kimi" {
                Some(text(m, "alias")).filter(|s| !s.is_empty()).unwrap_or_else(|| text(m, "id"))
            } else {
                Some(text(m, "id")).filter(|s| !s.is_empty())
                    .or_else(|| Some(text(m, "model")).filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| text(m, "alias"))
            };
            if id.is_empty() { return None; }
            let label = Some(text(m, "name")).filter(|n| !n.is_empty())
                .or_else(|| Some(text(m, "label")).filter(|n| !n.is_empty()))
                .unwrap_or_else(|| id.clone());
            let detail = Some(text(m, "desc")).filter(|d| !d.is_empty())
                .unwrap_or_else(|| if provider == "kimi" { text(m, "provider") } else { String::new() });
            let effort = if provider == "kimi" {
                None
            } else {
                Some(text(m, "default_effort")).filter(|e| !e.is_empty() && !e.eq_ignore_ascii_case("off"))
            };
            Some(Choice {
                label,
                detail,
                path: Vec::new(),
                body: json!({"handoff": id}),
                current: false,
                enabled: true,
                provider: provider.to_owned(),
                key: format!("{provider}:{id}"),
                origin: (provider == "opencode").then(|| Origin::of(&id, &text(m, "provider_name"), m.get("free").and_then(Value::as_bool) == Some(true))),
                offer: offer_of(m),
                line: None,
                pick: Pick::Handoff { credential: credential.to_owned(), model: id, effort },
            })
        }).collect()
}

fn picker_providers_for(own: &str, can_handoff: bool, accounts: Option<&[HandoffAccount]>, has_accounts_notice: bool) -> Vec<(String, bool)> {
    let mut tabs = vec![(own.to_owned(), true)];
    if !can_handoff { return tabs; }
    let mut added = 0;
    if let Some(list) = accounts {
        for provider in HANDOFF_PROVIDERS {
            if provider == own { continue; }
            if list.iter().any(|a| a.provider == provider) {
                tabs.push((provider.to_owned(), true));
                // O OpenCode não vem das contas: só com ele, a falha da leitura delas ainda precisa de uma aba.
                if provider != "opencode" { added += 1; }
            }
        }
    }
    if added == 0 && has_accounts_notice {
        if let Some(fallback) = HANDOFF_PROVIDERS.into_iter().find(|&p| p != own) {
            tabs.push((fallback.to_owned(), true));
        }
    }
    tabs
}

/// A falha da releitura das contas só aparece quando deixa o harness em vista sem conta que receba a conversa: com a
/// lista anterior ainda levando a troca, ela fica só no diário, que a leitura já grava.
fn accounts_failure_blocks(provider: Option<&str>, accounts: Option<&[HandoffAccount]>, loading: bool) -> bool {
    !loading && provider.is_some_and(|p| !accounts.is_some_and(|list| list.iter().any(|a| a.provider == p)))
}

/// Catálogo do Codex lido para a troca, da sessão e da conta em que foi pedido; `read` separa a leitura desta
/// abertura da de uma abertura anterior que ainda volta.
pub(in crate::app) struct HandoffCatalog { key: SessionKey, account: HandoffAccount, read: u64, catalog: Option<Result<Value, String>> }

fn handoff_hint(agent: &str, account: &str) -> String {
    let hint = if account.is_empty() { tr("picker_handoff_hint_no_account") } else { tr("picker_handoff_hint").replace("{account}", account) };
    hint.replace("{agent}", &provider_label(agent))
}

fn provider_label(provider: &str) -> String { super::super::orchestration::provider_name(provider).to_owned() }

/// Nome curto do modelo para o divisor e a faixa da troca: `claude-opus-5-5` vira "Opus 5.5", `gpt-6.2-sol` vira
/// "GPT-6.2-Sol". Sem modelo, o nome do agente.
pub(crate) fn model_display(provider: &str, model: &str) -> String {
    let model = model.trim();
    if model.is_empty() { return provider_label(provider); }
    // O Claude já tem o rótulo da linha de status; o resto ganha maiúscula por palavra, com "GPT" inteiro.
    if provider == "claude" { return crate::status::model_label(model); }
    // No OpenCode o id começa pelo provedor.
    let model = if provider == "opencode" { model.split_once('/').map_or(model, |(_, name)| name) } else { model };
    let (base, wide) = match model.strip_suffix("[1m]") { Some(base) => (base, true), None => (model, false) };
    let shown = base.split('-').map(|p| if p.eq_ignore_ascii_case("gpt") { "GPT".to_owned() } else { capitalized(p) }).collect::<Vec<_>>().join("-");
    if wide { format!("{shown} 1M") } else { shown }
}

/// Atalho da linha `n` (1…9) no jeito da plataforma.
fn jump_label(n: usize) -> String { if cfg!(target_os = "macos") { format!("⌘{n}") } else { format!("Ctrl+{n}") } }

/// A tecla do atalho como o `Kbd` do T3: fundo leve, sem borda, na fonte do texto.
fn jump_key(n: usize) -> Div {
    div().flex_shrink_0().h(px(20.)).min_w(px(20.)).px(px(4.)).flex().items_center().justify_center().rounded(px(4.))
        .bg(theme::text().opacity(0.07)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(jump_label(n))
}

/// De quem é um modelo do OpenCode, que junta vários provedores num catálogo só, e se ele é de graça.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Origin { pub(in crate::app) name: String, pub(in crate::app) free: bool }

impl Origin {
    /// Servidor antigo não manda o nome do provedor: vale o que vem antes da primeira barra do id.
    pub(in crate::app) fn of(id: &str, name: &str, free: bool) -> Self {
        let name = if name.is_empty() { id.split_once('/').map_or(id, |(owner, _)| owner) } else { name };
        Self { name: name.to_owned(), free }
    }
}

/// Um bloco por provedor, na ordem em que cada um aparece: o catálogo pode vir com dois intercalados.
pub(in crate::app) fn by_provider<T>(rows: Vec<T>, name: impl Fn(&T) -> String) -> Vec<(String, Vec<T>)> {
    let mut groups: Vec<(String, Vec<T>)> = Vec::new();
    for row in rows {
        let owner = name(&row);
        match groups.iter_mut().find(|(title, _)| *title == owner) {
            Some((_, list)) => list.push(row),
            None => groups.push((owner, vec![row])),
        }
    }
    groups
}

/// O título do provedor na primeira linha de cada bloco.
fn group_titles(rows: &[Choice]) -> Vec<Option<String>> {
    let mut last: Option<&str> = None;
    rows.iter().map(|c| {
        let name = c.origin.as_ref().map(|o| o.name.as_str());
        let first = name != last;
        last = name;
        name.filter(|_| first).map(str::to_owned)
    }).collect()
}

/// O que a busca do seletor acha: no OpenCode, também o provedor.
pub(in crate::app) fn search_label(provider: &str) -> String {
    if provider == "opencode" { tr_shared("model_picker_search", &[]) } else { tr("picker_search") }
}

/// Título de um bloco da lista de modelos.
pub(in crate::app) fn group_title(name: String) -> Div {
    chrome::section_label(name).flex_none().px(px(8.)).pt(px(12.)).pb(px(4.)).font_weight(FontWeight::SEMIBOLD).truncate()
}

/// O nome do modelo com o selo de grátis ao lado.
pub(in crate::app) fn with_free(name: AnyElement, free: bool) -> AnyElement {
    if !free { return name; }
    div().min_w_0().flex().items_center().gap(px(8.)).child(name)
        .child(div().flex_none().px(px(6.)).rounded(px(5.)).border_1().border_color(theme::border()).text_size(px(11.)).text_color(theme::muted())
            .child(tr_shared("model_picker_free", &[])))
        .into_any_element()
}

/// A ponta da linha: o provedor, onde ele não é o título do bloco, e a estrela.
pub(in crate::app) fn row_end(owner: Option<String>, star: AnyElement) -> AnyElement {
    div().flex_none().flex().items_center().gap(px(8.))
        .children(owner.map(|name| div().max_w(px(170.)).truncate().text_size(px(12.5)).text_color(theme::faint()).child(name)))
        .child(star).into_any_element()
}

/// O botão da estrela de um modelo; quem desenha a linha liga o clique.
pub(in crate::app) fn star_button(key: &str, favorite: bool) -> Button {
    Button::new(SharedString::from(format!("picker-fav-{key}"))).ghost().xsmall()
        .accessibility_label(tr(if favorite { "picker_unfavorite" } else { "picker_favorite" }))
        .child(star_icon(favorite))
}

/// A última lista marcada nesta execução. O seletor da conversa e a sessão nova marcam a mesma lista: quem abre logo
/// depois não pode ler do disco a que ainda está sendo gravada.
static MARKED: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

fn marked() -> std::sync::MutexGuard<'static, Option<Vec<String>>> { MARKED.lock().unwrap_or_else(|e| e.into_inner()) }

/// Os favoritos de agora; `None` quando o disco não leu.
pub(in crate::app) fn read_favorites() -> Option<Vec<String>> {
    let last = marked().clone();
    last.or_else(crate::appearance::favorite_models)
}

/// Marca ou desmarca `key`, grava e devolve a lista nova. `None`: os favoritos não leram, e gravar só esta estrela
/// apagaria os do disco.
pub(in crate::app) fn toggle_star(key: String, runtime: &tokio::runtime::Runtime) -> Option<Vec<String>> {
    let mut list = read_favorites()?;
    match list.iter().position(|f| *f == key) { Some(at) => { list.remove(at); } None => list.push(key) }
    *marked() = Some(list.clone());
    // Estrelas rápidas gravam uma por vez, e cada gravação leva a lista mais nova.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    runtime.spawn_blocking(|| {
        let _turn = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let list = marked().clone();
        if let Some(list) = list { crate::appearance::save_favorite_models(&list); }
    });
    Some(list)
}

/// O que um desenho do seletor monta uma vez só.
#[derive(Default)]
struct PickerView { own: Vec<Choice>, handoff: Vec<Choice>, tab: String, has_favorites: bool }

/// Linha de modelo: agente, nome, visto da atual, estrela e atalho. A tela e a animação da novidade usam a mesma.
pub(crate) fn row_view(id: SharedString, provider: &str, name: AnyElement, current: bool, lit: bool, star: Option<AnyElement>, jump: Option<usize>) -> Button {
    let more = provider.is_empty();
    // Como no T3: a atual só leva o visto, sem fundo; o fundo é da linha em foco. Visto colado no nome, estrela e atalho
    // na ponta.
    popup::row(id, false).aria_selected(current).py(px(8.))
        .when(lit, |el| el.bg(theme::text().opacity(0.09)))
        .child(div().w_full().flex().items_center().gap(px(10.))
            .when(!more, |el| el.child(chrome::provider_glyph(provider, 18.)))
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).child(div().min_w_0().child(name))
                .when(current, |el| el.child(chrome::small_icon(IconName::Check, 15., theme::muted()))))
            .children(star)
            .children(jump.map(jump_key)))
}

/// A estrela de favorito, acesa ou não.
pub(crate) fn star_icon(favorite: bool) -> Icon { chrome::small_icon(IconName::Star, 13., if favorite { theme::warning() } else { theme::faint() }) }

/// Aba do trilho com a barra de destaque quando está à vista.
pub(crate) fn rail_tab(button: Button, selected: bool) -> Div {
    div().relative().child(button)
        .when(selected, |el| el.child(div().absolute().right(px(-5.)).top(px(9.)).w(px(3.)).h(px(20.)).rounded_full().bg(theme::accent())))
}

pub(crate) fn rail_button(id: &str, selected: bool, label: String, child: AnyElement) -> Button {
    Button::new(SharedString::from(format!("picker-tab-{id}"))).ghost().w(px(38.)).h(px(38.)).rounded(px(9.)).selected(selected)
        .tooltip(label.clone()).accessibility_label(label).child(child)
}

pub(crate) fn rail_view(tabs: Vec<AnyElement>) -> Div {
    div().w(px(RAIL)).flex_none().flex().flex_col().items_center().gap(px(6.)).py(px(6.)).border_r_1().border_color(theme::border()).children(tabs)
}

/// Nível de raciocínio na coluna ao lado da lista.
pub(crate) fn effort_row(label: &str, on: bool) -> Button {
    popup::row(SharedString::from(format!("picker-effort-{label}")), on).py(px(8.))
        .child(div().w_full().flex().items_center().gap_2()
            .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::NORMAL).child(effort_label(label)))
            .when(on, |el| el.child(chrome::small_icon(IconName::Check, 15., theme::muted()))))
}

/// Cabeçalho do T3 na coluna ao lado: o título à esquerda, o modelo em foco à direita, com a linha embaixo.
fn side_head(title: String, focus: String) -> Div {
    div().mx(px(4.)).px(px(4.)).pt(px(8.)).pb(px(8.)).mb(px(4.)).flex().items_center().gap_2().border_b_1().border_color(theme::border())
        .child(div().flex_none().text_size(px(15.)).font_weight(FontWeight::NORMAL).text_color(theme::muted()).child(title))
        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::faint()).text_right().child(focus))
}

pub(crate) fn reasoning_view(header: String, rows: Vec<AnyElement>) -> Div { side_view(header, Vec::new(), false, rows) }

/// A coluna ao lado: por onde usar o modelo do OpenCode, quando há `routes`, e o raciocínio. `priced`: algum é cobrado por uso.
pub(in crate::app) fn side_view(header: String, routes: Vec<AnyElement>, priced: bool, rows: Vec<AnyElement>) -> Div {
    let (empty, via) = (rows.is_empty(), !routes.is_empty());
    div().w(px(REASONING)).flex_none().flex().flex_col().gap(px(2.)).pl(px(6.)).border_l_1().border_color(theme::border())
        .when(via, |el| el.child(side_head(tr_shared("model_picker_via", &[]), header.clone())).children(routes)
            .when(priced, |el| el.child(div().px(px(8.)).pt(px(2.)).text_xs().text_color(theme::faint()).whitespace_normal().child(tr_shared("model_picker_price_note", &[])))))
        .child(side_head(tr("new_chat_reasoning"), if via { String::new() } else { header }))
        .when(empty, |el| el.child(div().px(px(8.)).py(px(6.)).text_xs().text_color(theme::muted()).child(tr("picker_no_reasoning"))))
        .children(rows)
}

/// "Opus 5.5 → GPT-6.2-Sol" com a marca de cada agente.
pub(crate) fn route_view(from_provider: &str, from: String, to_provider: &str, to: String, size: f32) -> Div {
    div().flex().items_center().gap(px(5.)).min_w_0()
        .child(chrome::provider_glyph(from_provider, 14.)).child(div().truncate().text_size(px(size)).child(from))
        .child(chrome::small_icon(IconName::ArrowRight, 12., theme::faint()))
        .child(chrome::provider_glyph(to_provider, 14.)).child(div().truncate().text_size(px(size)).child(to))
}

/// Faixa sobre o compositor da troca pedida.
pub(crate) fn band_view(icon: IconName, title: String, color: Hsla, route: Div, cancel: Option<Button>) -> Div {
    div().py_2().flex().items_center().gap_2().border_t_1().border_color(theme::border())
        .child(chrome::small_icon(icon, 14., color))
        .child(div().flex_none().text_sm().text_color(color).child(title))
        .child(div().flex_1().min_w_0().child(route))
        .children(cancel)
}

/// O divisor da conversa onde o agente mudou; `images_omitted` avisa que as imagens da origem não foram levadas.
pub(crate) fn divider_view(route: Div, images_omitted: bool) -> Div {
    let content = div().flex().items_center().gap(px(8.)).flex_none().text_color(theme::muted())
        .child(chrome::small_icon(IconName::RefreshCw, 13., theme::faint()))
        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(tr_shared("handoff_divider", &[])))
        .child(route);
    div().w_full().flex().flex_col().items_center().gap(px(2.))
        .child(super::super::notice_line::notice_rule_line(content))
        .when(images_omitted, |el| el.child(div().id("handoff-images-omitted").flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::Info, 12., theme::faint()))
            .child(tr_shared("handoff_images_omitted", &[]))))
}

/// Favoritos primeiro, cada grupo na ordem do agente; a ordem dos favoritos não muda a da lista.
fn favorites_first(rows: &mut [Choice], favorites: &[String]) { rows.sort_by_key(|c| !favorites.contains(&c.key)); }

/// A aba mostra `SHORT` linhas e o "Mostrar mais"; a atual fica à vista mesmo além do corte.
fn shortened(rows: Vec<Choice>, more: bool) -> Vec<Choice> {
    if more || rows.len() <= SHORT + 1 { return rows; }
    let current = rows.iter().position(|c| c.current);
    let (mut kept, mut hidden) = (Vec::new(), 0);
    for (n, row) in rows.into_iter().enumerate() {
        if n < SHORT || Some(n) == current { kept.push(row) } else { hidden += 1 }
    }
    if hidden > 0 {
        kept.push(Choice { label: tr("picker_show_more"), detail: String::new(), path: Vec::new(), body: json!({"more": true}),
            current: false, enabled: true, provider: String::new(), key: String::new(), origin: None, offer: None, line: None, pick: Pick::More });
    }
    kept
}

impl Hangar {
    fn handoff_source_now(&self) -> Option<(String, String)> {
        self.selected.as_ref().and_then(super::super::sidebar::handoff_source).map(|(life, jsonl)| (life.to_owned(), jsonl.to_owned()))
    }

    fn favorite_list(&self) -> &[String] { self.controls.favorites.as_deref().unwrap_or_default() }

    /// O seletor abriu: aba e lista curta voltam ao começo, os favoritos são os de agora e as contas dos outros
    /// harnesses são lidas quando a sessão pode levar a conversa para outro agente.
    pub(super) fn picker_opened(&mut self, cx: &mut Context<Self>) {
        self.controls.picker_tab = None;
        self.controls.picker_more = false;
        let current = if self.provider().0 == "opencode" { self.ctl_live(Ctl::Model) } else { None };
        self.controls.offers = offers::State::opened(&current.unwrap_or_default());
        // Cada abertura relê as contas e os catálogos de handoff: uma falha não fica presa, e a conta de mais folga é a de agora.
        self.controls.handoffs.clear();
        // Leitura que falhou não marca carregado: a próxima abertura relê, e nenhuma estrela grava por cima.
        self.controls.favorites = read_favorites();
        self.controls.providers.reset();
        if self.provider().0 == "claude" { self.load_session_engines(cx); }
        if self.handoff_source_now().is_some() {
            self.ensure_session_accounts(cx);
            self.look_for_opencode();
        }
    }

    /// O OpenCode não aparece nas contas: quem diz se ele está instalado na máquina da sessão é a lista de agentes.
    fn look_for_opencode(&mut self) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        if self.provider().0 == "opencode" { return; }
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.server_read(&["providers"], &[], 30).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::HandoffAgents, result) }).await;
        });
    }

    pub(super) fn receive_handoff_agents(&mut self, key: SessionKey, result: Result<Value, Failure>) {
        // Sem a resposta a aba aparece assim mesmo: a leitura dos modelos é que diz por que não dá.
        let installed = result.map_or(true, |agents| agents["opencode"]["disponivel"] == true);
        self.controls.opencode_at = installed.then_some(key);
    }

    /// A máquina da sessão tem o OpenCode para receber a conversa.
    pub(in crate::app) fn opencode_receives(&self) -> bool {
        self.controls.opencode_at.is_some() && self.controls.opencode_at == self.selected_key()
    }

    /// Lê os catálogos dos demais harnesses elegíveis quando faltam: as contas chegam depois da abertura, e quem as
    /// espera é o desenho do seletor.
    pub(super) fn picker_poll(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        // A abertura relê as contas: até a leitura chegar, a lista antiga pode trazer uma conta que ficou cheia.
        if self.session_accounts().loading { return; }
        let own = self.provider().0.to_owned();
        let accounts = self.handoff_accounts();
        self.controls.handoffs.retain(|provider, chosen| {
            chosen.key == key && *provider != own && accounts.as_ref()
                .is_none_or(|list| list.iter().any(|a| a.provider == *provider && a.credential == chosen.account.credential))
        });
        if self.handoff_source_now().is_none() { return; }
        let Some(accounts) = accounts else { return };
        let Some(api) = self.session_api() else { return };
        static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut spawned = false;
        for account in accounts {
            if account.provider == own || self.controls.handoffs.contains_key(&account.provider) { continue; }
            // Ler os modelos do OpenCode sobe o serviço dele: só com a aba dele à vista.
            let opencode = account.provider == "opencode";
            if opencode && self.controls.picker_tab.as_deref() != Some("opencode") { continue; }
            let read = READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let query = handoff_query(&account);
            let provider = account.provider.clone();
            self.controls.handoffs.insert(provider, HandoffCatalog { key: key.clone(), account, read, catalog: None });
            let (connection, tx, api, key) = (self.connection, self.tx.clone(), api.clone(), key.clone());
            self.runtime.spawn(async move {
                let pairs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let result = api.server_read(&["model-options"], &pairs, if opencode { 60 } else { 30 }).await;
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::HandoffCatalog(read), result) }).await;
            });
            spawned = true;
        }
        if spawned { cx.notify(); }
    }

    pub(super) fn receive_handoff_catalog(&mut self, key: SessionKey, read: u64, result: Result<Value, Failure>) {
        let Some(handoff) = self.controls.handoffs.values_mut().find(|h| h.key == key && h.read == read) else { return };
        handoff.catalog = Some(result.map_err(|error| Self::failure(&error)));
    }

    /// A resposta é de uma leitura de catálogo de handoff que o seletor ainda espera: uma trocada é descartada.
    pub(in crate::app) fn handoff_read_current(&self, key: &SessionKey, read: u64) -> bool {
        self.controls.handoffs.values().any(|h| h.key == *key && h.read == read)
    }

    fn handoff_catalog(&self, provider: &str) -> Option<&HandoffCatalog> {
        let key = self.selected_key()?;
        self.controls.handoffs.get(provider).filter(|h| h.key == key)
    }

    /// Os modelos dos demais harnesses que podem receber a conversa, como linhas de troca.
    fn handoff_rows(&self) -> Vec<Choice> {
        let own = self.provider().0;
        let mut out = Vec::new();
        for provider in HANDOFF_PROVIDERS {
            if provider == own { continue; }
            let Some(handoff) = self.handoff_catalog(provider) else { continue };
            let Some(Ok(catalog)) = &handoff.catalog else { continue };
            out.extend(parse_handoff_models(provider, &handoff.account.credential, catalog));
        }
        out
    }

    /// Abas do trilho: o agente da sessão e os demais harnesses com conta disponível (ou aviso de falha na leitura).
    fn picker_providers(&self) -> Vec<(String, bool)> {
        let accounts = self.handoff_accounts();
        picker_providers_for(
            self.provider().0,
            self.handoff_source_now().is_some(),
            accounts.as_deref(),
            self.session_accounts_notice().is_some(),
        )
    }

    /// O que um desenho do seletor precisa, montado uma vez: as linhas do agente e dos demais harnesses, a aba e se há favoritos.
    fn picker_view(&self, catalog: &Value) -> PickerView {
        let (own, handoff) = (self.choices(Ctl::Model, catalog), self.handoff_rows());
        let favorites = self.favorite_list();
        let has_favorites = own.iter().chain(&handoff).any(|c| favorites.contains(&c.key));
        let providers = self.picker_providers();
        let tab = self.controls.picker_tab.clone()
            .filter(|tab| {
                if tab == FAVORITES { has_favorites }
                else if tab == super::providers::TAB { self.provider_picker_available() }
                else { providers.iter().any(|(p, enabled)| p == tab && *enabled) }
            })
            .unwrap_or_else(|| if has_favorites { FAVORITES.into() } else { self.provider().0.to_owned() });
        PickerView { own, handoff, tab, has_favorites }
    }

    /// As linhas do seletor: busca em todos os agentes; senão a aba, favoritos primeiro, e o "Mostrar mais". O OpenCode vem
    /// agrupado por família; com servidor antigo, inteiro em blocos por provedor.
    pub(super) fn picker_rows(&self, catalog: &Value, cx: &App) -> Vec<Choice> { self.picker_rows_of(self.picker_view(catalog), cx) }

    fn picker_rows_of(&self, view: PickerView, cx: &App) -> Vec<Choice> {
        let PickerView { own, handoff, tab, .. } = view;
        let query = self.ctl_search.read(cx).value().trim().to_owned();
        let favorites = self.favorite_list();
        if !query.is_empty() {
            let all: Vec<Choice> = own.into_iter().chain(handoff).collect();
            let Some(found) = offered(all.iter().filter(|c| c.provider == "opencode")) else { return keep(all, &query) };
            let (opencode, others): (Vec<Choice>, Vec<Choice>) = all.into_iter().partition(|c| c.provider == "opencode");
            let others = keep(others, &query);
            // Na aba dele a busca obedece ao filtro; os outros agentes só entram com todos à vista.
            let here = tab == "opencode";
            let narrowed = here && offers::narrowed(&found, &self.controls.offers);
            let list = offer_choices(&opencode, &found, &self.controls.offers, here, &query, favorites, if narrowed { others.len() } else { 0 });
            if narrowed { return list; }
            // O agente da conversa vem antes: o Enter na primeira linha não pode levá-la para outro.
            if here || self.provider().0 == "opencode" { list.into_iter().chain(others).collect() } else { others.into_iter().chain(list).collect() }
        } else if tab == FAVORITES {
            let mut rows: Vec<Choice> = own.into_iter().chain(handoff).filter(|c| favorites.contains(&c.key)).collect();
            rows.sort_by_key(|c| favorites.iter().position(|f| *f == c.key));
            rows
        } else {
            let mut rows = if tab != self.provider().0 {
                handoff.into_iter().filter(|c| c.provider == tab).collect()
            } else { own };
            if tab == "opencode" && let Some(found) = offered(&rows) {
                return offer_choices(&rows, &found, &self.controls.offers, true, "", favorites, 0);
            }
            if rows.iter().any(|c| c.origin.is_some()) {
                return by_provider(rows, |c| c.origin.as_ref().map(|o| o.name.clone()).unwrap_or_default()).into_iter().flat_map(|(_, rows)| rows).collect();
            }
            favorites_first(&mut rows, favorites);
            shortened(rows, self.controls.picker_more)
        }
    }

    /// Ctrl+N: a linha `n` da lista à vista.
    pub(super) fn picker_jump(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, choices, _)) = self.open_choices(cx) else { return };
        if choices.get(n - 1).is_none_or(|c| !c.pick.is_model()) { return; }
        self.pick_ctl(Some(n - 1), window, cx);
    }

    fn toggle_favorite(&mut self, key: String, cx: &mut Context<Self>) {
        // A aba à vista fica: a primeira estrela não leva a pessoa para os Favoritos.
        if self.controls.picker_tab.is_none() {
            let tab = self.controls.open.as_ref().and_then(|o| o.catalog.as_ref()).and_then(|c| c.as_ref().ok())
                .map(|catalog| self.picker_view(catalog).tab);
            self.controls.picker_tab = tab;
        }
        self.controls.favorites = toggle_star(key, &self.runtime);
        cx.notify();
    }

    /// A estrela do modelo põe ou tira uma linha no topo: o destaque segue no modelo clicado, e não na posição.
    fn star_model(&mut self, keys: &[String], shown: &str, nested: bool, cx: &mut Context<Self>) {
        for key in keys { self.toggle_favorite(key.clone(), cx); }
        let Some((_, rows, _)) = self.open_choices(cx) else { return };
        let same = |c: &Choice| c.key == shown || c.line.as_ref().is_some_and(|line| line.routes.iter().any(|r| r.key == shown));
        self.controls.highlight = rows.iter().position(|c| same(c) && c.line.as_ref().is_some_and(|line| line.row.nested() == nested))
            .or_else(|| rows.iter().position(same));
    }

    /// Pede a troca de agente: o servidor responde na hora e a linha da lista acompanha a espera.
    pub(super) fn request_handoff(&mut self, credential: String, model: String, effort: Option<String>, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        if self.controls.busy.contains_key(&key) || !self.chat_online { return; }
        let Some((life, jsonl)) = self.handoff_source_now() else {
            self.action_feedback.insert(key, (tr("handoff_unavailable"), true));
            cx.notify();
            return;
        };
        let used = (credential == HandoffAccount::opencode().credential).then(|| model.clone());
        let body = json!({"credential_id": credential, "source_life": life, "source_jsonl": jsonl, "model": model, "effort": effort, "when_idle": true});
        self.close_controls();
        self.controls.busy.insert(key.clone(), Ctl::Model);
        self.action_feedback.remove(&key);
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.act(&key.name, &["conta"], Some(body), false, 30).await;
            if result.is_ok() && let Some(model) = used { offers::remember(&model, &tokio::runtime::Handle::current()); }
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::Handoff, result) }).await;
        });
        cx.notify();
    }

    pub(super) fn receive_handoff(&mut self, key: SessionKey, result: Result<Value, Failure>) {
        if self.controls.busy.get(&key) == Some(&Ctl::Model) { self.controls.busy.remove(&key); }
        let note = match result { Ok(_) => (tr("handoff_requested"), false), Err(error) => (Self::failure(&error), true) };
        self.action_feedback.insert(key, note);
    }

    fn cancel_handoff(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.act(&key.name, &["conta"], None, true, 15).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::HandoffCancel, result) }).await;
        });
        cx.notify();
    }

    pub(super) fn receive_handoff_cancel(&mut self, key: SessionKey, result: Result<Value, Failure>) {
        if let Err(error) = result { self.action_feedback.insert(key, (Self::failure(&error), true)); }
    }

    /// Faixa sobre o compositor enquanto a troca espera, acontece ou acabou de falhar.
    pub(in crate::app) fn render_handoff_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.selected.as_ref()?;
        // A mudança de máquina aparece na linha da sessão; a faixa é só da troca de agente.
        let handoff = session.handoff.as_ref().filter(|h| h.machine.is_none())?;
        let live = self.status().and_then(|s| s.model);
        let from = model_display(&session.provider, session.model.as_deref().or(live.as_deref()).unwrap_or_default());
        let to = model_display(&handoff.provider, handoff.model.as_deref().unwrap_or_default());
        let route = route_view(&session.provider, from, &handoff.provider, to, 14.);
        let (title, color) = match handoff.state {
            HandoffState::Running => (tr_shared("handoff_running", &[]), theme::muted()),
            HandoffState::Failed => {
                let reason = handoff.code.as_deref().map(|code| crate::i18n::tr_web(code, &HashMap::new()).unwrap_or_else(|| code.to_owned())).unwrap_or_default();
                (tr_shared("handoff_failed", &[("reason", &reason)]), theme::warning())
            }
            HandoffState::Waiting => (tr_shared(if session.state == "working" { "handoff_waiting_turn" } else { "handoff_waiting" }, &[]), theme::muted()),
        };
        let waiting = handoff.state == HandoffState::Waiting;
        let icon = match handoff.state { HandoffState::Waiting => IconName::Hourglass, HandoffState::Failed => IconName::TriangleAlert, HandoffState::Running => IconName::LoaderCircle };
        let cancel = waiting.then(|| Button::new("handoff-cancel").small().ghost().label(tr_shared("handoff_cancel", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.cancel_handoff(cx))));
        Some(band_view(icon, title, color, route, cancel).id("handoff-band").into_any_element())
    }

    /// Divisor da conversa onde o agente mudou: "Troca de contexto · Opus 5.5 → GPT-6.2-Sol".
    pub(in crate::app) fn render_handoff_line(&self, event_index: usize) -> AnyElement {
        let Some(handoff) = self.chat.events.get(event_index).and_then(|event| event.handoff.as_ref()) else { return div().into_any_element() };
        let (from, to) = (handoff.from_provider.as_deref().unwrap_or_default(), handoff.to_provider.as_deref().unwrap_or_default());
        let route = route_view(from, model_display(from, handoff.from_model.as_deref().unwrap_or_default()),
            to, model_display(to, handoff.to_model.as_deref().unwrap_or_default()), 12.5);
        divider_view(route, handoff.images_omitted).into_any_element()
    }

    /// Abre uma família, mostra os antigos ou troca o filtro. O teclado segue na linha clicada.
    pub(super) fn offer_step(&mut self, step: offers::Step, at: usize, key: &str, cx: &mut Context<Self>) {
        let family = matches!(step, offers::Step::Family(_));
        let filter = matches!(step, offers::Step::Filter(_));
        self.controls.offers.apply(step, &self.runtime);
        // A família que fecha acima muda a posição da que abriu; ela sobe ao topo para os modelos dela aparecerem.
        let found = if family { self.open_choices(cx).and_then(|(_, rows, _)| rows.iter().position(|c| c.key == key)) } else { None };
        if let Some(row) = found { self.controls.scroll.scroll_to_top_of_item(row); }
        self.controls.highlight = if filter { None } else { found.or(Some(at)) };
        if filter { self.controls.revealed.set(false); }
        cx.notify();
    }

    /// Os filtros da lista do OpenCode.
    fn offer_filters(&self, view: &PickerView, cx: &mut Context<Self>) -> Option<Div> {
        if view.tab != "opencode" { return None; }
        let filters = offers::filters(&offered(view.own.iter().chain(&view.handoff).filter(|c| c.provider == "opencode"))?, &self.controls.offers);
        Some(offers::filters_view(filters.into_iter().map(|filter| offers::filter_button("picker", &filter, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.offer_step(offers::Step::Filter(filter.id.clone()), 0, "", cx)))).collect()))
    }

    /// Linha da lista agrupada do OpenCode: um modelo, com o custo e a estrela, uma família ou um "mostrar mais".
    fn offer_row(&self, n: usize, c: Choice, line: &OfferLine, lit: bool, busy: bool, named: bool, cx: &mut Context<Self>) -> AnyElement {
        let picked = c.key.clone();
        let hover = cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && this.controls.highlight != Some(n) { this.controls.highlight = Some(n); cx.notify(); }
        });
        let click = cx.listener(move |this, _: &ClickEvent, window, cx| this.pick_picker_row(&picked, window, cx));
        let nested = line.row.nested();
        let row = offers::step_row("picker", &line.row, lit).unwrap_or_else(|| {
            let (favorite, keys) = offers::star_keys(line.routes.iter().map(|r| r.key.clone()), c.key.clone(), self.favorite_list());
            let slot = if nested { "nested-" } else { "" };
            let shown = c.key.clone();
            let star = div().opacity(if favorite || lit { 1. } else { 0. }).child(star_button(&format!("{slot}{}", c.key), favorite)
                .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.star_model(&keys, &shown, nested, cx); })));
            let end = c.offer.as_ref().map(|offer| offers::model_end(offer, named, star.into_any_element()));
            let name = div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::NORMAL).child(c.label).into_any_element();
            row_view(SharedString::from(format!("ctl-choice-{slot}{}", c.key)), &c.provider, name, c.current, lit, end, None).disabled(busy)
        });
        offers::nested_row(row.on_hover(hover).on_click(click), nested).into_any_element()
    }

    /// Outro provedor para o modelo em foco: troca o modelo da sessão, ou leva a conversa por ele.
    fn pick_route(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if choice.current { return; }
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        match choice.pick {
            Pick::Handoff { credential, model, effort } => self.request_handoff(credential, model, effort, cx),
            _ => { self.apply_ctl(Ctl::Model, choice.path, choice.body, choice.label, cx); }
        }
    }

    /// `named`: a linha diz o provedor do modelo, que na aba do agente é o título do bloco.
    fn picker_row(&self, n: usize, mut c: Choice, lit: bool, busy: bool, named: bool, cx: &mut Context<Self>) -> AnyElement {
        if let Some(line) = c.line.take() { return self.offer_row(n, c, &line, lit, busy, named, cx); }
        let (current, enabled, more) = (c.current, c.enabled, c.pick == Pick::More);
        let id = SharedString::from(format!("ctl-choice-{}", if more { "more" } else { c.key.as_str() }));
        // O clique leva a chave da linha desenhada: a lista pode ter mudado (favorito chegando muda a aba) até ele.
        let picked = c.key.clone();
        let favorite = !c.key.is_empty() && self.favorite_list().contains(&c.key);
        let owner = c.origin.as_ref().filter(|_| named).map(|o| o.name.clone());
        // Como no T3: a estrela só aparece acesa ou na linha em foco. Ao lado do provedor ela guarda o lugar, para o nome não andar.
        let star = (!c.key.is_empty() && (favorite || lit || owner.is_some())).then(|| {
            let key = c.key.clone();
            row_end(owner, div().opacity(if favorite || lit { 1. } else { 0. }).child(star_button(&c.key, favorite)
                .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.toggle_favorite(key.clone(), cx); })))
                .into_any_element())
        });
        // Só o nome na linha, como no T3; a descrição fica na dica do nome e na busca. A dica mora no nome: a linha já
        // ouve o hover para o destaque, e o GPUI não aceita dois no mesmo elemento.
        let detail = c.detail.clone();
        let name = div().id(SharedString::from(format!("picker-name-{}", c.key))).min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::NORMAL)
            .text_color(if more { theme::muted() } else { theme::text() }).child(c.label)
            .when(!detail.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(detail.clone()).build(window, cx)));
        let provider = if more { String::new() } else { c.provider.clone() };
        let name = with_free(name.into_any_element(), c.origin.is_some_and(|o| o.free));
        row_view(id, &provider, name, current, lit, star, (!more && n < 9).then_some(n + 1))
            .disabled(busy || !enabled)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && enabled && this.controls.highlight != Some(n) { this.controls.highlight = Some(n); cx.notify(); }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.pick_picker_row(&picked, window, cx)))
            .into_any_element()
    }

    /// A linha desenhada com a chave `key` (vazia = o "Mostrar mais"), procurada na lista de agora; sumida, nada.
    fn pick_picker_row(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, choices, _)) = self.open_choices(cx) else { return };
        let found = choices.iter().position(|c| if key.is_empty() { c.pick == Pick::More } else { c.key == key });
        if let Some(n) = found { self.pick_ctl(Some(n), window, cx); }
    }

    fn picker_rail(&self, view: &PickerView, cx: &mut Context<Self>) -> Div {
        let tab = view.tab.clone();
        let has_favorites = view.has_favorites;
        let button = |id: String, selected: bool, enabled: bool, label: String, child: AnyElement, cx: &mut Context<Self>| {
            let tab = id.clone();
            let button = rail_button(&id, selected, label, child).disabled(!enabled)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.controls.picker_tab.as_deref() == Some(super::providers::TAB) {
                        this.controls.providers.reset();
                        this.ctl_search.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    this.controls.picker_tab = Some(tab.clone());
                    this.controls.picker_more = false;
                    this.controls.highlight = None;
                    this.controls.revealed.set(false);
                    cx.notify();
                }));
            // A aba à vista leva a barra de destaque na borda, como o trilho do T3.
            rail_tab(button, selected).into_any_element()
        };
        let mut items = Vec::new();
        if has_favorites {
            items.push(button(FAVORITES.into(), tab == FAVORITES, true, tr("picker_favorites"),
                chrome::small_icon(IconName::Star, 16., theme::accent()).into_any_element(), cx));
        }
        for (provider, enabled) in self.picker_providers() {
            let label = if provider != self.provider().0 && !enabled { tr("picker_handoff_no_account") } else { provider_label(&provider) };
            items.push(button(provider.clone(), tab == provider, enabled, label, chrome::provider_glyph(&provider, 20.).into_any_element(), cx));
        }
        use super::providers::TAB;
        if self.provider_picker_available() {
            let active = tab == TAB;
            let button = super::providers::tab_button(active)
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.controls.picker_tab.as_deref() != Some(TAB) {
                        this.controls.picker_tab = Some(TAB.into());
                        this.open_provider_picker(window, cx);
                    }
                    cx.notify();
                }));
            items.push(rail_tab(button, active).into_any_element());
        }
        rail_view(items)
    }

    /// Coluna de raciocínio do modelo em foco (o destacado; sem destaque, o atual).
    fn picker_reasoning(&self, catalog: &Value, rows: &[Choice], busy: bool, cx: &mut Context<Self>) -> Div {
        let pick = self.ctl_highlight(rows);
        let focus = rows.get(pick).filter(|c| c.pick.is_model()).or_else(|| rows.iter().find(|c| c.current));
        let provider = self.provider().0;
        // (rótulo, ligado, ação): a ação aplica o esforço no agente da sessão ou pede a troca com ele.
        let mut levels: Vec<(String, bool, Pick, Vec<&'static str>, Value)> = Vec::new();
        let mut header = String::new();
        // Nível de outro modelo troca o modelo junto (Claude, Codex e OpenCode): a resposta precisa refazer o catálogo de modelos.
        let ctl = if focus.is_some_and(|f| !f.current) { Ctl::Model } else { Ctl::Effort };
        if let Some(focus) = focus {
            header = focus.label.clone();
            match &focus.pick {
                Pick::Handoff { credential, model, .. } if focus.provider != "kimi" => {
                    let entry = self.handoff_catalog(&focus.provider).and_then(|h| h.catalog.as_ref()).and_then(|c| c.as_ref().ok())
                        .and_then(|c| c.get("models").and_then(Value::as_array))
                        .and_then(|models| models.iter().find(|m| {
                            text(m, "id") == *model || text(m, "alias") == *model || text(m, "model") == *model
                        }));
                    let default = entry.map(|m| text(m, "default_effort")).unwrap_or_default();
                    let listed: Vec<String> = entry.and_then(|m| m.get("efforts").and_then(Value::as_array)).into_iter().flatten()
                        .filter_map(|e| e.as_str().map(str::to_owned).or_else(|| Some(text(e, "value")).filter(|v| !v.is_empty())))
                        .filter(|e| !e.eq_ignore_ascii_case("off"))
                        .collect();
                    if !listed.is_empty() {
                        for effort in listed {
                            levels.push((effort.clone(), effort == default,
                                Pick::Handoff { credential: credential.clone(), model: model.clone(), effort: Some(effort) }, Vec::new(), Value::Null));
                        }
                    } else if focus.provider == "claude" && !focus.label.to_lowercase().contains("haiku") {
                        for effort in CLAUDE_EFFORTS {
                            levels.push((effort.to_owned(), effort == default,
                                Pick::Handoff { credential: credential.clone(), model: model.clone(), effort: Some(effort.to_owned()) }, Vec::new(), Value::Null));
                        }
                    }
                }
                Pick::Handoff { .. } => {}
                Pick::Apply if provider == "codex" => {
                    let model = focus.body.get("model").and_then(Value::as_str).unwrap_or_default();
                    levels.extend(codex_efforts(catalog, model).into_iter().map(|c| (c.label, c.current, Pick::Apply, c.path, c.body)));
                }
                // Claude: os níveis valem para qualquer modelo da lista (menos o Haiku, que não tem); noutro modelo, o nível
                // troca modelo e esforço no mesmo pedido.
                Pick::Apply if provider == "claude" && focus.path.first() == Some(&"model-effort") => {
                    if !focus.label.to_lowercase().contains("haiku") {
                        let now = self.ctl_label(Ctl::Effort).unwrap_or_default();
                        let model = focus.body.get("model").and_then(Value::as_str).unwrap_or_default().to_owned();
                        for effort in CLAUDE_EFFORTS {
                            let on = focus.current && claude_effort_current(&now) == Some(effort);
                            let body = if focus.current { json!({"effort": effort, "scope": "session"}) }
                                else { json!({"model": model, "effort": effort, "scope": "session"}) };
                            levels.push((effort.to_owned(), on, Pick::Apply, vec!["model-effort"], body));
                        }
                    }
                }
                // OpenCode: cada modelo tem os próprios níveis; no que não é o atual, o nível leva o modelo junto.
                Pick::Apply if provider == "opencode" => {
                    let now = self.ctl_label(Ctl::Effort).unwrap_or_default();
                    let model = focus.body.get("model").and_then(Value::as_str).unwrap_or_default();
                    for effort in opencode_efforts(catalog, model) {
                        let on = focus.current && effort.eq_ignore_ascii_case(now.trim());
                        let body = if focus.current { json!({"effort": effort}) } else { json!({"model": model, "effort": effort}) };
                        levels.push((effort, on, Pick::Apply, vec!["opencode", "model"], body));
                    }
                }
                Pick::Apply if focus.current && self.ctl_list().contains(&Ctl::Effort) => {
                    let now = self.ctl_label(Ctl::Effort).unwrap_or_default();
                    for c in self.choices(Ctl::Effort, catalog) {
                        let on = c.label.eq_ignore_ascii_case(now.trim()) || (now.trim().is_empty() && c.current);
                        levels.push((c.label, on, Pick::Apply, c.path, c.body));
                    }
                }
                _ => {}
            }
        }
        let list = levels.into_iter().map(|(label, on, pick, path, body)| {
            effort_row(&label, on).disabled(busy || !self.chat_online)
                .on_click(cx.listener(move |this, _, window, cx| {
                    match pick.clone() {
                        Pick::Handoff { credential, model, effort } => {
                            this.composer.update(cx, |input, cx| input.focus(window, cx));
                            this.request_handoff(credential, model, effort, cx);
                        }
                        _ if on => {}
                        _ => { this.apply_ctl(ctl, path.clone(), body.clone(), label.clone(), cx); }
                    }
                }))
                .into_any_element()
        }).collect::<Vec<_>>();
        let line = focus.and_then(|f| f.line.as_ref().map(|line| (f, line)));
        let priced = line.is_some_and(|(_, line)| line.routes.iter().filter_map(|r| r.offer.as_ref()).any(offers::priced));
        let shown: Vec<(&Choice, &hangar_api::agent_models::ModelOffer)> = line.into_iter().flat_map(|(_, line)| &line.routes).filter_map(|r| Some((r, r.offer.as_ref()?))).collect();
        let names = offers::route_names(&shown.iter().map(|(r, offer)| (r.key.strip_prefix("opencode:").unwrap_or(&r.key), *offer)).collect::<Vec<_>>());
        let routes = shown.into_iter().zip(names).map(|((route, offer), name)| {
            let choice = route.clone();
            offers::route_row("picker", &route.key, name, offer, line.is_some_and(|(focus, _)| focus.key == route.key)).disabled(busy || !self.chat_online)
                .on_click(cx.listener(move |this, _, window, cx| this.pick_route(choice.clone(), window, cx))).into_any_element()
        }).collect();
        side_view(header, routes, priced, list)
    }

    /// O acesso da sessão no canto do rodapé, como o "Full access" do T3: a permissão do Codex ou o modo do Claude.
    /// Abre o painel dele no lugar do seletor.
    fn picker_access(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.ctl_list();
        let ctl = [Ctl::Permission, Ctl::Mode].into_iter().find(|c| list.contains(c))?;
        let value = self.ctl_label(ctl)?;
        let shown = match (self.provider().0, ctl) {
            ("claude", Ctl::Mode) => tr(&format!("mode_{value}")),
            ("codex", Ctl::Mode) => tr(&format!("codex_mode_{value}")),
            ("antigravity" | "kimi" | "opencode", Ctl::Mode) => shown(self.provider().0, Ctl::Mode, value),
            _ => value,
        };
        Some(Button::new("picker-access").ghost().small().disabled(!self.chat_online)
            .accessibility_label(format!("{}: {shown}", tr(&format!("ctl_{}", ctl.key()))))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(13.5)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::KeyRound, 14., theme::faint())).child(shown)
                .child(chrome::small_icon(IconName::ChevronUp, 13., theme::faint())))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_ctl(ctl, false, cx);
                this.focus_ctl_panel(window, cx);
            }))
            .into_any_element())
    }

    /// Velocidade: Normal, Fast e Ultra Fast, cada uma liberada só quando o modelo atual a aceita.
    fn picker_speed(&self, catalog: &Value, busy: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let speed = match self.provider().0 {
            "codex" => codex_fast_state(catalog, self.ctl_label(Ctl::Fast).as_deref()),
            "claude" => {
                let (Some(key), Some(session)) = (self.selected_key(), self.selected.as_ref()) else { return None; };
                self.controls.model_catalog(&key, session)?;
                if !catalog_engine_matches(catalog, session.engine.as_deref()) { return None; }
                claude_fast_state(catalog)?
            }
            _ => return None,
        };
        let (labels, hints) = speed_texts();
        let hint = if !speed.available() { tr("ctl_fast_unavailable") } else if speed.ultrafast || speed.tier == Some("ultrafast") {
            hints[speed.selected()].clone()
        } else { format!("{} {}", hints[speed.selected()], tr("ctl_speed_ultrafast_unavailable")) };
        let locked = busy || !self.chat_online;
        let enabled = if locked { [false; 3] } else { speed.enabled() };
        let off_note = tr(if speed.fast { "ctl_speed_ultrafast_unavailable" } else { "ctl_fast_unavailable" });
        // Escolha que não pode mudar agora continua à vista, apagada; desconhecida não mostra nenhuma.
        Some(div().min_w_0().max_w(px(320.)).flex().flex_col().gap_1()
            .child(crate::app::settings::segments_where("ctl-speed", &labels, &hints, speed.selected(), &enabled,
                (locked || !speed.available()) && speed.tier.is_some(), off_note, |this, n, _, cx| {
                    let tier = SPEED_TIERS[n];
                    this.apply_ctl(Ctl::Fast, vec!["service-tier"], json!({"service_tier": tier}), tier.into(), cx);
                }, cx))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(hint))
            .into_any_element())
    }

    /// O painel do seletor: trilho, busca e lista, raciocínio ao lado, velocidade embaixo.
    pub(super) fn render_model_picker(&self, catalog: Option<&Result<Value, String>>, busy: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let searching = !self.ctl_search.read(cx).value().trim().is_empty();
        // O catálogo do agente que falhou ou não chegou afeta só as linhas dele: as do Codex da troca seguem.
        let none = Value::Null;
        let own = match catalog { Some(Ok(catalog)) => catalog, _ => &none };
        let view = self.picker_view(own);
        let tab = view.tab.clone();
        if tab == super::providers::TAB {
            let rail = self.picker_rail(&view, cx);
            return div().flex().child(rail).child(self.render_claude_provider_picker(busy, cx)).into_any_element();
        }
        let rail = (!searching).then(|| self.picker_rail(&view, cx));
        let filters = self.offer_filters(&view, cx);
        let rows = self.picker_rows_of(view, cx);
        let pick = self.ctl_highlight(&rows);
        if !rows.is_empty() && !self.controls.revealed.get() {
            if self.controls.scroll.bounds().size.height > px(0.) {
                self.controls.revealed.set(true);
                self.controls.scroll.scroll_to_item(pick);
            } else { window.request_animation_frame(); }
        }
        let handoff_tab = !searching && tab != FAVORITES && tab != self.provider().0;
        let focus_handoff_row = rows.get(pick).filter(|c| matches!(c.pick, Pick::Handoff { .. }));
        let active_handoff_provider = if handoff_tab { Some(tab.as_str()) } else { focus_handoff_row.map(|c| c.provider.as_str()) };
        let handoff_state = active_handoff_provider.and_then(|p| self.handoff_catalog(p)).map(|h| (&h.catalog, h.account.label.clone()));
        let focus_handoff = focus_handoff_row.is_some();
        let hint = (handoff_tab || focus_handoff)
            .then(|| handoff_state.as_ref().map(|(_, label)| label.clone())).flatten().zip(active_handoff_provider)
            .map(|(label, agent)| div().px(px(8.)).pb(px(4.)).text_xs().text_color(theme::muted()).whitespace_normal()
                .child(handoff_hint(agent, &label)));
        // A releitura das contas que falhou deixa a lista anterior valendo para a troca; o aviso só vem quando não sobra destino.
        let blocked = (handoff_tab || focus_handoff)
            && accounts_failure_blocks(active_handoff_provider, self.handoff_accounts().as_deref(), self.session_accounts().loading);
        let accounts_problem = blocked.then(|| self.session_accounts_notice()).flatten()
            .map(|reason| div().px(px(8.)).pb(px(4.)).text_xs().text_color(theme::danger()).whitespace_normal()
                .child(tr("accounts_refresh_failed").replace("{reason}", reason)));
        // Linha de troca em foco com o catálogo do Codex lido: os níveis dela aparecem mesmo com o do agente em erro.
        let handoff_levels = focus_handoff && matches!(handoff_state, Some((Some(Ok(_)), _)));
        let reasoning = (matches!(catalog, Some(Ok(_))) || handoff_tab || handoff_levels).then(|| self.picker_reasoning(own, &rows, busy, cx));
        // O provedor é título na aba do agente; nos favoritos e na busca, vem na linha.
        let grouped = !searching && tab != FAVORITES;
        let titles = if rows.iter().any(|c| c.line.is_some()) {
            rows.iter().map(|c| c.line.as_ref().and_then(|line| line.title).map(offers::block_title)).collect()
        } else if grouped { group_titles(&rows) } else { Vec::new() };
        // Carga ou erro do catálogo do agente: acima das linhas que chegaram, nunca no lugar delas; a lista à vista é a
        // mesma que o teclado e o clique percorrem.
        let own_state = (!handoff_tab && !matches!(catalog, Some(Ok(_)))).then(|| self.ctl_load_state(Ctl::Model, catalog, cx)).flatten();
        let list = match catalog {
            _ if handoff_tab && !matches!(handoff_state, Some((Some(Ok(_)), _))) => match handoff_state {
                Some((Some(Err(reason)), _)) => div().p(px(8.)).text_size(px(12.)).text_color(theme::danger())
                    .child(tr("ctl_failed").replace("{reason}", reason)).into_any_element(),
                // Leitura das contas que falhou, sem nada a caminho: o aviso em vermelho acima diz o motivo, e reabrir
                // o seletor relê.
                None if blocked && self.session_accounts_notice().is_some() => div().into_any_element(),
                _ => popup::skeleton("picker-handoff-loading", 4).into_any_element(),
            },
            _ if rows.is_empty() && own_state.is_some() => div().into_any_element(),
            _ if rows.is_empty() => div().px(px(8.)).py(px(24.)).text_size(px(12.)).text_color(theme::muted()).text_center()
                .child(tr(if searching { "ctl_no_results" } else if tab == FAVORITES { "picker_no_favorites" } else { "ctl_empty" })).into_any_element(),
            _ => div().id("ctl-list").flex_1().max_h(px(320.)).overflow_y_scroll().track_scroll(&self.controls.scroll).flex().flex_col()
                .children(rows.into_iter().enumerate().map(|(n, mut c)| {
                    // Com todas as linhas do OpenCode, a marca dele em cada uma não diz nada.
                    if c.origin.is_some() && (grouped || self.provider().0 == "opencode") { c.provider.clear(); }
                    let row = self.picker_row(n, c, n == pick, busy, !grouped, cx);
                    // O título mora junto da linha: a rolagem até a destacada conta um filho por modelo.
                    match titles.get(n).cloned().flatten() {
                        Some(title) => div().flex_none().flex().flex_col().child(group_title(title)).child(row).into_any_element(),
                        None => row,
                    }
                }))
                .into_any_element(),
        };
        // Busca do T3: sem caixa, com um traço fino na cor de destaque.
        let search = div().mx(px(4.)).mb(px(6.)).border_b_1().border_color(theme::accent())
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_ctl(-1, false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_ctl(1, false, cx)))
            .child(Input::new(&self.ctl_search).appearance(false).h(px(40.)).text_size(px(16.)).aria_label(search_label(self.provider().0))
                .prefix(chrome::small_icon(IconName::Search, 16., theme::faint())));
        let center = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).px(px(4.)).child(search).children(filters).children(hint).children(accounts_problem).children(own_state).child(list);
        let (speed, context) = match catalog {
            Some(Ok(catalog)) => (self.picker_speed(catalog, busy, cx), self.render_context_footer(catalog, busy, cx)),
            _ => (None, None),
        };
        let refresh = (self.provider().0 == "claude" && !handoff_tab).then(|| Button::new("ctl-model-refresh").ghost().xsmall()
            .icon(IconName::RefreshCw).tooltip(tr("voice_models_refresh")).accessibility_label(tr("voice_models_refresh")).disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_ctl(Ctl::Model, true, cx);
                this.focus_ctl_panel(window, cx);
            })));
        let access = self.picker_access(cx);
        // Rodapé do T3: velocidade à esquerda, o acesso (permissão) à direita.
        let footer = (speed.is_some() || refresh.is_some() || access.is_some()).then(|| div().mt(px(4.)).pt(px(8.)).px(px(4.)).flex().items_center().gap_2()
            .border_t_1().border_color(theme::border())
            .children(speed).children(refresh).child(div().flex_1()).children(access));
        div().flex().flex_col()
            .child(div().flex().min_h(px(300.))
                .children(rail)
                .child(center)
                .children(reasoning))
            .children(footer)
            .children(context)
            .when(self.provider().0 == "claude" && self.provider_choices_failed(), |el| {
                el.child(div().px_2().pt_2().flex().items_center().gap_2()
                    .child(div().text_xs().text_color(theme::warning()).child(tr("claude_provider_read_failed")))
                    .child(Button::new("picker-provider-retry").ghost().small().label(tr("retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.load_session_engines(cx)))))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn row(key: &str, current: bool) -> Choice {
        Choice { label: key.into(), detail: String::new(), path: Vec::new(), body: json!({"model": key}), current, enabled: true,
            provider: "codex".into(), key: format!("codex:{key}"), origin: None, offer: None, line: None, pick: Pick::Apply }
    }

    fn opencode_row(id: &str, label: &str, owner: &str) -> Choice {
        Choice { label: label.into(), detail: id.into(), body: json!({"model": id}), provider: "opencode".into(), key: format!("opencode:{id}"),
            origin: Some(Origin::of(id, owner, false)), ..row(id, false) }
    }

    #[test]
    fn a_model_without_the_provider_name_is_owned_by_the_front_of_its_id() {
        assert_eq!(Origin::of("openai/gpt-x", "OpenAI", true), Origin { name: "OpenAI".into(), free: true });
        assert_eq!(Origin::of("router/meta/llama", "", false).name, "router");
    }

    #[test]
    fn interleaved_providers_become_one_titled_block_each_in_catalog_order() {
        let rows = vec![opencode_row("go/a", "A", "OpenCode Go"), opencode_row("kimi/b", "B", "Kimi"), opencode_row("go/c", "C", "OpenCode Go")];
        let blocks = by_provider(rows, |c| c.origin.as_ref().map(|o| o.name.clone()).unwrap_or_default());
        assert_eq!(blocks.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>(), ["OpenCode Go", "Kimi"]);
        let rows: Vec<Choice> = blocks.into_iter().flat_map(|(_, rows)| rows).collect();
        assert_eq!(rows.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["A", "C", "B"]);
        assert_eq!(group_titles(&rows), [Some("OpenCode Go".to_owned()), None, Some("Kimi".to_owned())]);
        assert_eq!(group_titles(&[row("m", false)]), [None], "os outros agentes seguem sem título");
    }

    #[test]
    fn search_finds_an_opencode_model_by_provider_name() {
        let rows = || vec![opencode_row("kimi-for-coding/k3", "K3", "Kimi For Coding"), opencode_row("opencode/pickle", "Big Pickle", "OpenCode")];
        let labels = |q: &str| keep(rows(), q).into_iter().map(|c| c.label).collect::<Vec<_>>();
        assert_eq!(labels("for coding"), ["K3"]);
        assert_eq!(labels("opencode big"), ["Big Pickle"]);
        assert_eq!(labels("pickle"), ["Big Pickle"]);
    }

    #[test]
    fn model_names_read_like_the_t3_divider() {
        assert_eq!(model_display("claude", "claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_display("claude", "opus"), "Opus");
        assert_eq!(model_display("claude", "claude-opus-5-5[1m]"), "Opus 5.5 1M");
        assert_eq!(model_display("codex", "gpt-6.2-sol"), "GPT-6.2-Sol");
        assert_eq!(model_display("codex", ""), "Codex");
    }

    #[test]
    fn long_tab_shows_six_rows_the_current_one_and_show_more() {
        let rows: Vec<Choice> = (0..10).map(|n| row(&format!("m{n}"), n == 8)).collect();
        let short = shortened(rows.clone(), false);
        let keys: Vec<&str> = short.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(&keys[..7], ["m0", "m1", "m2", "m3", "m4", "m5", "m8"]);
        assert_eq!(short.last().map(|c| c.pick.clone()), Some(Pick::More));
        assert_eq!(shortened(rows.clone(), true).len(), 10, "expandida mostra tudo");
        assert_eq!(shortened(rows[..7].to_vec(), false).len(), 7, "sete linhas cabem sem o corte");
    }

    #[test]
    fn favorites_come_first_keeping_the_agent_order() {
        let mut rows: Vec<Choice> = ["a", "b", "c", "d"].iter().map(|k| row(k, false)).collect();
        favorites_first(&mut rows, &["codex:d".into(), "codex:b".into()]);
        let keys: Vec<&str> = rows.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(keys, ["b", "d", "a", "c"]);
    }

    #[test]
    fn handoff_query_passes_provider_specific_params() {
        let claude = HandoffAccount {
            provider: "claude".into(), credential: "claude:/home/u/.claude-work".into(),
            account: String::new(), config_dir: Some("/home/u/.claude-work".into()), label: "Work".into(),
        };
        assert_eq!(handoff_query(&claude), vec![("provider", "claude".into()), ("config_dir", "/home/u/.claude-work".into())]);
        let codex = HandoffAccount {
            provider: "codex".into(), credential: "codex:/home/u/.codex".into(),
            account: "default".into(), config_dir: None, label: "Codex".into(),
        };
        assert_eq!(handoff_query(&codex), vec![("provider", "codex".into()), ("codex_account", "default".into())]);
        let agy = HandoffAccount {
            provider: "antigravity".into(), credential: "antigravity:/home/u/.gemini".into(),
            account: String::new(), config_dir: None, label: "Agy".into(),
        };
        assert_eq!(handoff_query(&agy), vec![("provider", "antigravity".into())]);
        let agy_extra = HandoffAccount {
            provider: "antigravity".into(), credential: "antigravity:/home/u/.antigravity-work".into(),
            account: "work".into(), config_dir: None, label: "Agy Work".into(),
        };
        assert_eq!(handoff_query(&agy_extra), vec![("provider", "antigravity".into()), ("conta", "work".into())]);
        let kimi = HandoffAccount {
            provider: "kimi".into(), credential: "kimi:managed:kimi-code".into(),
            account: String::new(), config_dir: None, label: "Kimi".into(),
        };
        assert_eq!(handoff_query(&kimi), vec![("provider", "kimi".into())]);
        assert_eq!(handoff_query(&HandoffAccount::opencode()), vec![("provider", "opencode".into())]);
    }

    #[test]
    fn handoff_model_parsing_normalizes_all_four_providers() {
        let claude = json!({"kind": "claude", "models": [
            {"id": "claude-opus-4-6", "name": "Opus 4.6", "desc": "Mais capaz", "active": true},
            {"id": "hidden-m", "name": "Hidden", "hidden": true}
        ]});
        let rows = parse_handoff_models("claude", "claude:/c", &claude);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "claude");
        assert_eq!(rows[0].key, "claude:claude-opus-4-6");
        assert_eq!(rows[0].label, "Opus 4.6");
        assert_eq!(rows[0].detail, "Mais capaz");
        assert_eq!(rows[0].pick, Pick::Handoff { credential: "claude:/c".into(), model: "claude-opus-4-6".into(), effort: None });

        let codex = json!({"kind": "codex", "models": [
            {"id": "gpt-5.4", "name": "GPT-5.4", "desc": "Rápido", "default_effort": "medium", "efforts": ["low", "medium", "high"]},
            {"id": "gpt-off", "name": "GPT-Off", "default_effort": "off"}
        ]});
        let rows = parse_handoff_models("codex", "codex:/x", &codex);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, "codex:gpt-5.4");
        assert_eq!(rows[0].pick, Pick::Handoff { credential: "codex:/x".into(), model: "gpt-5.4".into(), effort: Some("medium".into()) });
        assert_eq!(rows[1].pick, Pick::Handoff { credential: "codex:/x".into(), model: "gpt-off".into(), effort: None });

        let agy = json!({"kind": "antigravity", "models": [
            {"id": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)"}
        ]});
        let rows = parse_handoff_models("antigravity", "antigravity:/g", &agy);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "antigravity:gemini-4-neon-high");
        assert_eq!(rows[0].label, "Gemini 4 Neon (High)");
        assert_eq!(rows[0].pick, Pick::Handoff { credential: "antigravity:/g".into(), model: "gemini-4-neon-high".into(), effort: None });

        let kimi = json!({"kind": "kimi", "models": [
            {"alias": "kimi-code/k2.5", "provider": "kimi-code", "id": "kimi-k2.5", "name": "Kimi K2.5", "default_effort": "off", "efforts": ["off", "low", "high"]}
        ]});
        let rows = parse_handoff_models("kimi", "kimi:managed:kimi-code", &kimi);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "kimi:kimi-code/k2.5");
        assert_eq!(rows[0].label, "Kimi K2.5");
        assert_eq!(rows[0].pick, Pick::Handoff { credential: "kimi:managed:kimi-code".into(), model: "kimi-code/k2.5".into(), effort: None });
        assert_eq!(rows[0].origin, None);
    }

    #[test]
    fn opencode_rows_carry_the_whole_id_and_the_provider_of_each_model() {
        let catalog = json!({"kind": "opencode", "models": [
            {"id": "openai/gpt-6.2", "name": "GPT-6.2", "efforts": ["low", "high"], "provider_name": "OpenAI", "free": false},
            {"id": "opencode/big-pickle", "name": "Big Pickle", "efforts": [], "provider_name": "OpenCode Zen", "free": true}
        ]});
        let rows = parse_handoff_models("opencode", "opencode:default", &catalog);
        assert_eq!(rows[0].pick, Pick::Handoff { credential: "opencode:default".into(), model: "openai/gpt-6.2".into(), effort: None });
        assert_eq!(rows.iter().map(|r| r.origin.clone().unwrap()).collect::<Vec<_>>(),
            [Origin { name: "OpenAI".into(), free: false }, Origin { name: "OpenCode Zen".into(), free: true }]);
        assert_eq!(rows[0].key, "opencode:openai/gpt-6.2", "a mesma chave da linha própria: a estrela vale nos dois lugares");
        assert_eq!(model_display("opencode", "openai/gpt-6.2-sol"), "GPT-6.2-Sol");
    }

    #[test]
    fn picker_providers_shows_current_and_available_handoff_harnesses() {
        let acc = |provider: &str, id: &str| HandoffAccount {
            provider: provider.into(), credential: id.into(), account: "default".into(), config_dir: None, label: provider.into(),
        };
        let available = vec![acc("claude", "claude:/c"), acc("antigravity", "antigravity:/g"), acc("codex", "codex:/x"), acc("kimi", "kimi:k"), HandoffAccount::opencode()];
        assert_eq!(
            picker_providers_for("codex", true, Some(&available), false),
            vec![("codex".into(), true), ("claude".into(), true), ("antigravity".into(), true), ("kimi".into(), true), ("opencode".into(), true)]
        );
        assert_eq!(
            picker_providers_for("claude", true, Some(&available[4..]), true),
            vec![("claude".into(), true), ("opencode".into(), true), ("antigravity".into(), true)],
            "a falha das contas segue com aba mesmo com o OpenCode à mão"
        );
        assert_eq!(
            picker_providers_for("claude", true, Some(&available[..2]), false),
            vec![("claude".into(), true), ("antigravity".into(), true)]
        );
        assert_eq!(
            picker_providers_for("claude", false, Some(&available), false),
            vec![("claude".into(), true)]
        );
        // Com falha na leitura de contas e nenhuma conta lida, mostra uma aba de aviso para expor o erro.
        assert_eq!(
            picker_providers_for("claude", true, Some(&[]), true),
            vec![("claude".into(), true), ("antigravity".into(), true)]
        );
    }

    #[test]
    fn accounts_failure_shows_only_without_a_destination_for_the_harness() {
        let codex = HandoffAccount {
            provider: "codex".into(), credential: "codex:/x".into(), account: "default".into(), config_dir: None, label: "Codex".into(),
        };
        let old_list = vec![codex];
        // Lista anterior ainda leva a conversa ao Codex: a falha não vira aviso.
        assert!(!accounts_failure_blocks(Some("codex"), Some(&old_list), false));
        // Sem conta do harness em vista (ou sem lista nenhuma), a falha é o bloqueio e aparece.
        assert!(accounts_failure_blocks(Some("kimi"), Some(&old_list), false));
        assert!(accounts_failure_blocks(Some("codex"), Some(&[]), false));
        assert!(accounts_failure_blocks(Some("codex"), None, false));
        // Releitura a caminho pode resolver sozinha.
        assert!(!accounts_failure_blocks(Some("kimi"), Some(&old_list), true));
        assert!(!accounts_failure_blocks(None, None, false));
    }
}
