//! O `@` de modelos do campo de mensagem: a lista por agente e conta, a etiqueta dentro da frase e a referência que vai no
//! texto. A busca e o agrupamento seguem o `agentModels.ts` do core.
use super::*;
use super::mention::{fold_text, mention_kbd};
use super::orchestration::provider_name;
use crate::context_refs::{Model, model_spans};
use gpui_kit::component::input::{InlineToken, InputContent};
use hangar_api::agent_models::{AgentModel, AgentModels, AgentPending};
use std::rc::Rc;

/// Letras digitadas antes de a lista de modelos abrir: só `@` continua sendo das sessões e dos arquivos.
const QUERY_MIN: usize = 2;
/// A lista rola; o teto só evita desenhar o catálogo inteiro de um provedor com centenas de modelos.
const GROUPS_MAX: usize = 40;
const FRESH: Duration = Duration::from_secs(60);
/// Leitura que falhou ou voltou incompleta é refeita antes.
const RETRY: Duration = Duration::from_secs(5);
/// Quanto o servidor espera a primeira leitura das contas que ainda não têm lista.
const FIRST_READ_MS: u32 = 8_000;
const SCHEME: &str = "hangar-model";

/// Uma linha do `@`: o agente e a conta; sem `account`, o servidor escolhe (`auto`) ou o agente não tem conta.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    provider: String,
    model: String,
    name: String,
    account: Option<String>,
    account_label: String,
    used_pct: Option<f64>,
    /// "Automática": só quando o agente tem mais de uma conta com o modelo.
    auto: bool,
}

impl Choice {
    pub(super) fn key(&self) -> String { format!("m:{}:{}:{}:{}", self.provider, self.model, self.account.as_deref().unwrap_or_default(), self.auto) }

    fn same(&self, other: &Choice) -> bool { self.provider == other.provider && self.model == other.model }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group { pub(super) name: String, pub(super) rows: Vec<Choice> }

/// A lista de um servidor, relida quando envelhece.
#[derive(Default)]
pub(super) struct ServerModels {
    data: Option<AgentModels>,
    error: Option<Failure>,
    read_at: Option<Instant>,
    /// A conexão do pedido em voo: a resposta de uma conexão trocada nunca chega.
    busy: Option<u64>,
    rev: u64,
}

impl ServerModels {
    fn fresh(&self) -> bool {
        let whole = self.error.is_none() && self.data.as_ref().is_none_or(|data| data.loading.is_empty());
        self.read_at.is_some_and(|at| at.elapsed() < if whole { FRESH } else { RETRY })
    }
}

/// Etiqueta com o mouse em cima: o nome no texto, onde ela está e se é a do campo da prévia.
pub(super) struct TagHover { token: String, bounds: Bounds<Pixels>, preview: bool }

fn matches_query(needle: &[String], model: &AgentModel, provider: &str) -> bool {
    let offered_by = model.offer.as_ref().map_or("", |offer| offer.provider_name.as_str());
    let hay = fold_text(&format!("{} {} {provider} {} {offered_by}", model.name, model.id, provider_name(provider)));
    needle.iter().all(|part| hay.contains(part.as_str()))
}

pub(super) fn search_words(query: &str) -> Vec<String> {
    fold_text(query).split(|c: char| c.is_whitespace() || c == '-').filter(|part| !part.is_empty()).map(str::to_owned).collect()
}

fn needle_of(query: &str) -> Vec<String> {
    let parts = search_words(query);
    if parts.iter().map(|part| part.chars().count()).sum::<usize>() < QUERY_MIN { Vec::new() } else { parts }
}

/// Quantas contas o agente tem, com as que ainda não têm lista.
fn accounts_of(data: &AgentModels, provider: &str) -> usize {
    let read = |label: Option<&str>| data.agents.iter().filter(|agent| agent.provider == provider && label.is_none_or(|label| agent.label == label)).count();
    read(None) + data.loading.iter().chain(&data.failed).filter(|unread| unread.provider == provider && read(Some(&unread.label)) == 0).count()
}

/// As linhas do `@`, agrupadas pelo nome do modelo; o nome que começa pelo que foi digitado vem antes.
fn groups(data: &AgentModels, query: &str) -> Vec<Group> {
    let needle = needle_of(query);
    let Some(first) = needle.first() else { return Vec::new() };
    let mut found: Vec<(String, String, Vec<Vec<Choice>>)> = Vec::new();
    for agent in &data.agents {
        for model in agent.models.iter().filter(|model| matches_query(&needle, model, &agent.provider)) {
            let key = fold_text(&model.name);
            let at = found.iter().position(|(name, ..)| *name == key).unwrap_or_else(|| {
                found.push((key, model.name.clone(), Vec::new()));
                found.len() - 1
            });
            let parts = &mut found[at].2;
            let choice = Choice { provider: agent.provider.clone(), model: model.id.clone(), name: model.name.clone(), account: agent.account.clone(),
                account_label: agent.label.clone(), used_pct: agent.used_pct, auto: false };
            match parts.iter().position(|rows| rows[0].same(&choice)) {
                Some(part) => parts[part].push(choice),
                None => parts.push(vec![choice]),
            }
        }
    }
    found.sort_by_key(|(name, ..)| !name.starts_with(first.as_str()));
    found.truncate(GROUPS_MAX);
    found.into_iter().map(|(_, name, parts)| Group { name, rows: parts.into_iter().flat_map(|rows| account_rows(rows, data)).collect() }).collect()
}

/// As linhas de um agente com o modelo: várias contas ganham a "Automática" na frente. A conta única do agente não mostra o
/// nome, e a escolha fica com o servidor; a única que tem o modelo mostra, porque o servidor poderia escolher outra.
fn account_rows(mut rows: Vec<Choice>, data: &AgentModels) -> Vec<Choice> {
    if rows.iter().all(|row| row.account.is_none()) { return rows; }
    let any = Choice { account: None, account_label: String::new(), ..rows[0].clone() };
    if rows.len() == 1 { return if accounts_of(data, &any.provider) == 1 { vec![any] } else { rows }; }
    rows.insert(0, Choice { used_pct: None, auto: true, ..any });
    rows
}

/// O mais curto que nenhum modelo da bandeja usa. A ordem é a do `modelTokenFor` do core.
fn free_token(choice: &Choice, held: &[&Model]) -> String {
    let (name, agent) = (&choice.name, provider_name(&choice.provider));
    let place = if choice.account_label.is_empty() { agent } else { choice.account_label.as_str() };
    let full = format!("{name} ({agent}, {place})");
    [name.clone(), format!("{name} ({place})"), full.clone()].into_iter().chain((2..).map(|n| format!("{full} {n}")))
        .find(|token| !held.iter().any(|m| m.token == *token)).unwrap_or_default()
}

/// A escolha com o nome que entra no texto: o que ela já tem na bandeja, senão um livre.
fn model_from(choice: &Choice, held: &[&Model]) -> Model {
    let account = choice.account.clone().unwrap_or_default();
    let same = held.iter().find(|m| !m.token.is_empty() && m.provider == choice.provider && m.model == choice.model && m.account == account);
    Model {
        token: same.map_or_else(|| free_token(choice, held), |m| m.token.clone()),
        provider: choice.provider.clone(), model: choice.model.clone(), label: choice.name.clone(),
        account, account_label: choice.account_label.clone(), comment: String::new(),
    }
}

/// O texto digitado com cada modelo citado virando um link que o `ModelTags` desenha como etiqueta.
pub(super) fn tagged_markdown(typed: &str, models: &[&Model]) -> String {
    let mut out = String::with_capacity(typed.len());
    let mut from = 0;
    for (range, ix) in model_spans(typed, models) {
        // Dentro de código o link apareceria cru.
        if crate::context_refs::in_code(typed, range.start) { continue; }
        out.push_str(&typed[from..range.start]);
        let field = |value: &str| composer::encode_component(value).replace('(', "%28").replace(')', "%29");
        let m = models[ix];
        out.push_str(&format!("[{}]({SCHEME}:?provider={}&label={}&account={}&token={})", m.token.replace('[', "\\[").replace(']', "\\]"),
            field(&m.provider), field(&m.label), field(&m.account_label), field(&m.token)));
        from = range.end;
    }
    out.push_str(&typed[from..]);
    out
}

/// O modelo de um link `hangar-model:`; `None` em qualquer outro endereço.
fn model_link(url: &str) -> Option<Model> {
    let url = url::Url::parse(url).ok().filter(|url| url.scheme() == SCHEME)?;
    let get = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned()).unwrap_or_default();
    let (provider, label) = (get("provider"), get("label"));
    if provider.is_empty() || label.is_empty() { return None; }
    Some(Model { provider, model: String::new(), token: get("token"), label, account: String::new(), account_label: get("account"), comment: String::new() })
}

/// "Claude, conta X", ou só o agente quando a conta ficou para o servidor.
fn place(model: &Model) -> String {
    let agent = provider_name(&model.provider);
    if model.account_label.is_empty() { agent.to_owned() } else { tr_shared("model_ref_account", &[("agent", agent), ("account", &model.account_label)]) }
}

/// Logo e nome do modelo na cor do agente, com a conta ao lado: igual no campo e na mensagem enviada.
pub(crate) fn tag(model: &Model, height: Pixels, selected: bool) -> Div {
    let (color, _) = theme::provider(&model.provider);
    // A cor de marca pura não tem contraste sobre a própria tinta: puxa um terço para a do texto.
    let ink = color.blend(theme::text().opacity(0.3));
    div().h(height).min_w_0().flex().items_center().gap(px(5.)).pl(px(6.)).pr(px(8.)).rounded(px(7.)).overflow_hidden()
        .bg(color.opacity(if selected { 0.36 } else { 0.17 })).text_color(ink)
        .children(chrome::provider_logo(&model.provider, 14., color))
        .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(model.label.clone()))
        .when(!model.account_label.is_empty(), |el| el.child(div().min_w_0().truncate().text_size(px(12.)).text_color(ink.opacity(0.75))
            .child(model.account_label.clone())))
}

/// Desenha o link `hangar-model:` da mensagem `row` como a etiqueta do campo.
pub(super) struct ModelTags { pub(super) row: String }

impl gpui_kit::base::text::MarkdownPlugin for ModelTags {
    fn name(&self) -> &str { "model-tag" }
    fn parse(&self, node: &gpui_kit::base::text::markdown_ast::Node, context: &gpui_kit::base::text::MarkdownParseContext<'_>)
        -> Option<gpui_kit::base::text::MarkdownNode> {
        let gpui_kit::base::text::markdown_ast::Node::Link(link) = node else { return None; };
        let model = model_link(&link.url)?;
        let text = model.token.clone();
        Some(gpui_kit::base::text::MarkdownNode::new(self.name(), model).text(text)
            .markdown(context.node_source(node).unwrap_or_default().to_owned()))
    }
    fn render(&self, node: &gpui_kit::base::text::MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        let model = node.data::<Model>().unwrap();
        let title = place(model);
        tag(model, px(22.), false).id(SharedString::from(format!("model-tag-{}-{}", self.row, node.source_range().map_or(0, |range| range.start))))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx))
    }
}

/// O campo com os nomes de `models` desenhados como etiqueta e o cartão ao passar o mouse.
pub(super) fn with_tags(textarea: Textarea, models: Vec<Model>, preview: bool, owner: WeakEntity<Hangar>) -> Textarea {
    if models.is_empty() { return textarea; }
    let models = Rc::new(models);
    let hovered = models.clone();
    textarea
        .token(move |context, _, _| {
            let (name, height): (&str, _) = (context.token().text(), context.line_height().min(px(23.)));
            div().h(context.line_height()).max_w(context.available_width()).flex().items_center()
                .children(models.iter().find(|m| m.token == name).map(|m| tag(m, height, context.is_selected())))
        })
        .on_token_hover(move |event, _, cx| {
            let name: &str = event.token().text();
            let token = hovered.iter().find(|m| event.is_hovered() && m.token == name).map(|m| m.token.clone());
            let bounds = event.bounds();
            let _ = owner.update(cx, |this, cx| {
                this.tag_hover = token.map(|token| TagHover { token, bounds, preview });
                this.redraw(panes::Area::Bottom, cx);
                if preview { cx.notify(); }
            });
        })
}

/// Linha da lista: o agente, a conta e quanto dela já foi usado.
pub(super) fn render_row(choice: &Choice, selected: bool, fallback_bg: bool, probe: AnyElement,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static, on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    div().id(SharedString::from(format!("mention-{}", choice.key()))).relative().w_full().h(px(36.)).flex_shrink_0().px(px(9.)).rounded(px(8.)).cursor_pointer()
        .when(selected && fallback_bg, |el| el.bg(theme::hover()).border_1().border_color(theme::border()))
        .on_hover(on_hover)
        .on_click(on_pick)
        .child(probe)
        .child(row_face(&choice.provider, (!choice.auto).then(|| choice.account_label.clone()), choice.used_pct, selected))
        .into_any_element()
}

/// O miolo da linha, também na miniatura das novidades; sem `account`, "Automática".
pub(crate) fn row_face(provider: &str, account: Option<String>, used_pct: Option<f64>, selected: bool) -> Div {
    let color = if account.is_none() { theme::faint() } else { theme::muted() };
    div().size_full().min_w_0().flex().items_center().gap(px(10.)).text_size(px(13.))
        .child(chrome::provider_glyph(provider, 20.))
        .child(div().w(px(88.)).flex_shrink_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(provider_name(provider)))
        .child(div().flex_1().min_w_0().truncate().text_color(color).child(account.unwrap_or_else(|| tr_shared("mention_model_auto", &[]))))
        .children(used_pct.map(|pct| div().flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::faint())
            .child(chrome::context_ring(Some(chrome::ContextLevel::plain(pct)), 14., 12., 2.))
            .child(format!("{pct:.0}%"))))
        .when(selected, |el| el.child(mention_kbd("↵")))
}

pub(crate) fn render_group_title(name: &str) -> Div {
    // O `truncate` tira a altura mínima: sem a trava, a lista cheia achata o título em vez de rolar.
    div().flex_shrink_0().px(px(9.)).pt(px(7.)).pb(px(5.)).truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name.to_owned())
}

/// Os agentes de `pending`, sem repetir, na ordem.
fn pending_names(pending: &[AgentPending]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for item in pending {
        let name = provider_name(&item.provider);
        if !names.contains(&name) { names.push(name); }
    }
    names.join(", ")
}

impl Hangar {
    /// O servidor em que a mensagem vai ser lida: é com as contas dele que o subagente abre.
    fn model_api(&self, cx: &App) -> Option<Api> {
        if self.selected.is_some() { self.session_api() } else { self.new_chat_api(cx).or_else(|| self.session_api()) }
    }

    /// Busca a lista do servidor da conversa se ela falta ou envelheceu. A primeira resposta vem do que o servidor já
    /// tem; com conta ainda sem lista, um segundo pedido espera por ela.
    pub(super) fn ensure_agent_models(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.model_api(cx) else { return };
        let (server, connection) = (api.identity(), self.connection);
        let held = self.agent_models.entry(server.clone()).or_default();
        if held.busy == Some(connection) || held.fresh() { return; }
        held.busy = Some(connection);
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            for wait in [0, FIRST_READ_MS] {
                let result = api.agent_models(wait).await;
                let last = wait > 0 || !matches!(&result, Ok(Some(models)) if !models.loading.is_empty());
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::AgentModels(server.clone(), result, last) }).await;
                if last { break; }
            }
        });
    }

    pub(super) fn receive_agent_models(&mut self, server: String, result: Result<Option<AgentModels>, Failure>, last: bool, cx: &mut Context<Self>) {
        let held = self.agent_models.entry(server).or_default();
        if last { held.busy = None; }
        held.read_at = Some(Instant::now());
        held.rev += 1;
        match result {
            Ok(data) => { held.data = data; held.error = None; }
            // A lista de antes continua valendo.
            Err(error) => held.error = Some(error),
        }
        self.redraw(panes::Area::Bottom, cx);
        if self.tab_preview.is_some() { cx.notify(); }
    }

    /// Os modelos que casam com o `@` sob o cursor.
    pub(super) fn model_groups(&self, cx: &App) -> Rc<Vec<Group>> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let query = self.mention.query();
        if query.is_empty() { return Rc::default(); }
        let Some(server) = self.model_api(cx).map(|api| api.identity()) else { return Rc::default() };
        let Some(held) = self.agent_models.get(&server) else { return Rc::default() };
        let mut hasher = DefaultHasher::new();
        (server, held.rev, query).hash(&mut hasher);
        super::grouping::memo(&self.mention.groups, hasher.finish(), || held.data.as_ref().map(|data| groups(data, query)).unwrap_or_default())
    }

    /// O servidor da conversa atende a lista de modelos.
    pub(super) fn has_agent_models(&self, cx: &App) -> bool {
        self.model_api(cx).and_then(|api| self.agent_models.get(&api.identity())).is_some_and(|held| held.data.is_some())
    }

    /// O que falta na lista de modelos, dito embaixo dela. `alone`: nada mais casou com a busca.
    pub(super) fn model_note(&self, found: bool, alone: bool, cx: &App) -> Option<String> {
        if !(found || alone) || needle_of(self.mention.query()).is_empty() { return None; }
        let held = self.agent_models.get(&self.model_api(cx)?.identity())?;
        if held.error.is_some() { return Some(tr_shared("mention_models_error", &[])); }
        let data = held.data.as_ref()?;
        let note = |key: &str, list: &[AgentPending]| (!list.is_empty()).then(|| tr_shared(key, &[("names", &pending_names(list))]));
        note("mention_models_loading", &data.loading).or_else(|| note("mention_models_failed", &data.failed))
    }

    pub(super) fn pick_model(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mention_is_open(cx) { return; }
        let (Some(range), Some(key)) = (self.mention.range(), self.composer_key()) else { return };
        let model = model_from(&choice, &self.held_models(&key));
        // O espaço depois do nome é o que o separa do que vier digitado; o que já está ali serve.
        let spaced = self.composer.read(cx).value().get(range.end..).is_some_and(|rest| rest.starts_with(' '));
        let after = range.start + model.token.len() + 1;
        self.replace_composer(range, if spaced { model.token.clone() } else { format!("{} ", model.token) }, window, cx);
        self.composer.update(cx, |input, cx| input.set_selected_range(after..after, cx));
        self.add_model_ref(&key, model, cx);
        self.settle_mention(cx);
    }

    /// Marca no campo os nomes dos modelos da bandeja. O texto trocado inteiro (rascunho, volta de um envio) perde as
    /// marcas, por isso elas saem da bandeja a cada mudança.
    pub(super) fn sync_model_tags(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let content = {
            let held = self.held_models(key);
            let input = self.composer.read(cx);
            if held.is_empty() && input.tokens().is_empty() { return; }
            let text = input.value().to_string();
            let mut content = InputContent::new(text.clone());
            for (range, ix) in model_spans(&text, &held) {
                let m = held[ix];
                let token = InlineToken::new(format!("{}:{}:{}", m.provider, m.model, m.account), m.token.clone()).with_label(m.label());
                if let Ok(next) = content.clone().with_token(range, token) { content = next; }
            }
            content
        };
        // Recusado com o cursor no meio do nome ou um acento em composição: o nome fica como texto até a próxima mudança.
        let _ = self.composer.update(cx, |input, cx| input.set_tokens(content, cx));
    }

    /// Quanto da conta do modelo já foi usado, pela lista em mãos; sem conta escolhida, só quando o agente tem uma.
    fn model_used(&self, model: &Model, cx: &App) -> Option<f64> {
        let data = self.agent_models.get(&self.model_api(cx)?.identity())?.data.as_ref()?;
        let mut accounts = data.agents.iter().filter(|agent| agent.provider == model.provider
            && (model.account.is_empty() || agent.account.as_deref() == Some(model.account.as_str())));
        let first = accounts.next()?;
        if accounts.next().is_some() { None } else { first.used_pct }
    }

    /// Cartão da etiqueta sob o mouse, acima dela.
    pub(super) fn render_tag_card(&self, window: &mut Window, cx: &App) -> Option<AnyElement> {
        let hover = self.tag_hover.as_ref().filter(|hover| hover.preview == self.in_tab_preview)?;
        // Nome apagado ou conversa trocada com o mouse parado: a etiqueta some sem avisar que o mouse saiu dela.
        let model = self.held_models(&self.composer_key()?).into_iter().find(|m| m.token == hover.token)?;
        let t = motion::enter("model-tag-card", motion::MENU_IN, window, cx);
        let body = div().w(px(250.)).px(px(13.)).py(px(11.)).flex().gap(px(10.))
            .child(chrome::provider_glyph(&model.provider, 28.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(model.label.clone()))
                .child(div().truncate().text_size(px(12.5)).text_color(theme::muted()).child(place(model)))
                .children(self.model_used(model, cx).map(|pct| div().mt(px(4.)).flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::faint())
                    .child(chrome::context_ring(Some(chrome::ContextLevel::plain(pct)), 14., 12., 2.))
                    .child(tr_shared("model_ref_used", &[("pct", &format!("{pct:.0}"))])))));
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).anchor(Anchor::BottomLeft)
            .position(point(hover.bounds.left(), hover.bounds.top() - px(6.))).snap_to_window_with_margin(px(8.))
            .child(div().opacity(t).child(chrome::popover(body.into_any_element(), false)))).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{Choice, groups, model_from, model_link, tagged_markdown};
    use crate::context_refs::Model;
    use hangar_api::agent_models::{AgentAccount, AgentModel, AgentModels, AgentPending};

    fn account(provider: &str, account: Option<&str>, label: &str, models: &[(&str, &str)]) -> AgentAccount {
        AgentAccount { provider: provider.into(), account: account.map(str::to_owned), label: label.into(), used_pct: Some(11.),
            models: models.iter().map(|(id, name)| AgentModel { id: (*id).into(), name: (*name).into(), ..Default::default() }).collect(), ..Default::default() }
    }

    fn agents() -> AgentModels {
        AgentModels { agents: vec![
            account("claude", Some("a"), "Conta A", &[("opus", "Opus 5.6"), ("sonnet", "Sonnet 5.6")]),
            account("claude", Some("b"), "Conta B", &[("opus", "Opus 5.6")]),
            account("antigravity", Some("g"), "Conta G", &[("claude-opus", "Opus 5.6"), ("mini", "Claude Mini")]),
            account("codex", Some("c"), "Conta C", &[("gpt-6-luna", "GPT-6-Luna")]),
        ], ..Default::default() }
    }

    /// A lista do `@` com `groups` modelos, na altura máxima dela.
    struct FullList { groups: usize }

    impl gpui::Render for FullList {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px};
            let list = div().id("list").w(px(400.)).max_h(px(330.)).overflow_y_scroll().flex().flex_col();
            (0..self.groups).fold(list, |list, _| list
                .child(super::render_group_title("DeepSeek V4.1 Flash").debug_selector(|| "title".into()))
                .child(div().h(px(36.)).flex_shrink_0()))
                .child(super::popup::separator().debug_selector(|| "separator".into()))
        }
    }

    #[gpui::test]
    fn a_full_list_scrolls_without_squeezing_titles_and_separators(cx: &mut gpui::TestAppContext) {
        let mut heights = |groups| {
            let (_, cx) = cx.add_window_view(|_, _| FullList { groups });
            ["title", "separator"].map(|name| cx.debug_bounds(name).expect("está na lista").size.height)
        };
        let short = heights(1);
        assert!(short.iter().all(|height| *height > gpui::px(0.)));
        assert_eq!(heights(12), short);
    }

    #[test]
    fn a_model_shows_each_agent_and_account_with_the_automatic_first() {
        let list = groups(&agents(), "opus");
        assert_eq!(list.len(), 1);
        let rows: Vec<(&str, Option<&str>, &str, bool)> = list[0].rows.iter()
            .map(|row| (row.provider.as_str(), row.account.as_deref(), row.account_label.as_str(), row.auto)).collect();
        assert_eq!(rows, [("claude", None, "", true), ("claude", Some("a"), "Conta A", false), ("claude", Some("b"), "Conta B", false),
            ("antigravity", None, "", false)]);
    }

    #[test]
    fn a_search_with_many_matches_keeps_all_of_them() {
        let names: Vec<String> = (0..12).map(|n| format!("Modelo {n} Livre")).collect();
        let models: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), name.as_str())).collect();
        let list = groups(&AgentModels { agents: vec![account("opencode", None, "Venice AI", &models)], ..Default::default() }, "livre");
        assert_eq!(list.iter().map(|group| &group.name).collect::<Vec<_>>(), names.iter().collect::<Vec<_>>());
    }

    #[test]
    fn an_opencode_model_is_found_by_the_name_of_its_provider() {
        let mut zen = account("opencode", None, "OpenCode Zen", &[("opencode/kimi", "Kimi")]);
        zen.models[0].offer = Some(hangar_api::agent_models::ModelOffer { provider_name: "OpenCode Zen".into(), ..Default::default() });
        let list = groups(&AgentModels { agents: vec![zen], ..Default::default() }, "kimi zen");
        assert_eq!(list.iter().map(|group| group.rows[0].account_label.as_str()).collect::<Vec<_>>(), ["OpenCode Zen"]);
    }

    #[test]
    fn a_model_that_only_one_of_the_accounts_has_takes_that_account() {
        let list = groups(&agents(), "sonnet");
        assert_eq!(list[0].rows.len(), 1);
        let row = &list[0].rows[0];
        assert_eq!((row.account.as_deref(), row.account_label.as_str(), row.auto), (Some("a"), "Conta A", false));
        assert_eq!(model_from(row, &[]).account, "a", "o bloco leva a conta");
    }

    #[test]
    fn an_account_still_without_a_list_keeps_the_name_of_the_other() {
        let shown = |unread: &[(&str, &str)]| {
            let failed = unread.iter().map(|(provider, label)| AgentPending { provider: (*provider).into(), label: (*label).into(), code: None }).collect();
            groups(&AgentModels { failed, ..agents() }, "gpt-6")[0].rows[0].account_label.clone()
        };
        assert_eq!(shown(&[("codex", "Conta D")]), "Conta C");
        assert_eq!(shown(&[("codex", "Conta C"), ("claude", "Conta D")]), "", "a que falhou com a lista de antes é a mesma conta");
    }

    #[test]
    fn the_search_takes_pieces_and_waits_for_two_letters() {
        assert!(groups(&agents(), "o").is_empty());
        assert_eq!(groups(&agents(), "gpt-6")[0].name, "GPT-6-Luna");
        assert_eq!(groups(&agents(), "codex")[0].name, "GPT-6-Luna");
        // O nome que começa pela busca vem antes do que só a contém no agente.
        assert_eq!(groups(&agents(), "claude").iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Claude Mini", "Opus 5.6", "Sonnet 5.6"]);
    }

    fn choice(account: Option<&str>, label: &str) -> Choice {
        Choice { provider: "claude".into(), model: "opus".into(), name: "Opus 5.6".into(), account: account.map(str::to_owned),
            account_label: label.into(), used_pct: None, auto: account.is_none() }
    }

    #[test]
    fn the_second_account_of_a_model_already_in_the_text_is_named() {
        let first = model_from(&choice(Some("a"), "Conta A"), &[]);
        assert_eq!(first.token, "Opus 5.6");
        assert_eq!(model_from(&choice(Some("a"), "Conta A"), &[&first]).token, "Opus 5.6");
        assert_eq!(model_from(&choice(Some("b"), "Conta B"), &[&first]).token, "Opus 5.6 (Conta B)");
        assert_eq!(model_from(&choice(None, ""), &[&first]).token, "Opus 5.6 (Claude)");
    }

    #[test]
    fn the_same_model_and_account_name_in_other_agents_never_repeats_a_name() {
        let pick = |provider: &str, account: Option<&str>| Choice { provider: provider.into(), ..choice(account, account.unwrap_or_default()) };
        let first = model_from(&pick("claude", None), &[]);
        let second = model_from(&pick("pi", Some("openrouter")), &[&first]);
        let third = model_from(&pick("omp", Some("openrouter")), &[&first, &second]);
        assert_eq!([&first, &second, &third].map(|m| m.token.as_str()), ["Opus 5.6", "Opus 5.6 (openrouter)", "Opus 5.6 (OMP, openrouter)"]);
        let held = [&first, &second, &third];
        assert_eq!(model_from(&pick("omp", Some("openrouter")), &held).token, third.token, "a mesma escolha reusa o nome dela");
        let other = Choice { model: "opus-outro".into(), ..pick("omp", Some("openrouter")) };
        assert_eq!(model_from(&other, &held).token, "Opus 5.6 (OMP, openrouter) 2");
    }

    #[test]
    fn a_cited_model_becomes_a_link_outside_code_and_reads_back() {
        let model = Model { account_label: "Conta (A)".into(), ..model_from(&choice(Some("a"), "Conta A"), &[]) };
        let out = tagged_markdown("pede pro Opus 5.6 e não `Opus 5.6`", &[&model]);
        assert!(out.starts_with("pede pro [Opus 5.6](hangar-model:?") && out.ends_with(") e não `Opus 5.6`"), "{out}");
        let url = &out[out.find("](").unwrap() + 2..out.find(") e").unwrap()];
        let read = model_link(url).unwrap();
        assert_eq!((read.provider.as_str(), read.label.as_str(), read.account_label.as_str()), ("claude", "Opus 5.6", "Conta (A)"));
        assert_eq!(model_link("https://x.y/?provider=claude&label=a"), None);
    }
}
