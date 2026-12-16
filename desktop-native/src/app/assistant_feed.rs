//! O que a conversa do Assistente tem além da conversa das sessões: os cartões citados no texto por
//! `[título](assistant-card:<id>)`, o cartão do resumo da manhã, o cartão de apps, a linha "lendo…" da rodada e o
//! botão das novidades que chegaram fora do fim.
use super::*;
use super::mark::TypingDots;
use hangar_api::assistant::{Integration, IntegrationLogo, IntegrationState};
use std::sync::LazyLock;

const CITE: &str = "](assistant-card:";
const CITE_GROUP: &str = "assistant-cite";

/// Um pedaço da mensagem: markdown solto, ou um cartão citado com o motivo que vem na linha de baixo.
#[derive(Debug, PartialEq)]
pub(super) enum Block { Text(String), Cited { card: String, title: String, why: Vec<String> } }

/// Os links de cartão de uma linha: onde começa o `[`, onde termina o `)`, título e id.
fn links(line: &str) -> Vec<(usize, usize, String, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = line[from..].find(CITE).map(|at| from + at) {
        let rest = &line[at + CITE.len()..];
        let (Some(open), Some(close)) = (line[from..at].rfind('[').map(|o| from + o), rest.find(')')) else { from = at + CITE.len(); continue };
        let (title, id) = (line[open + 1..at].trim(), rest[..close].trim());
        if !id.is_empty() { out.push((open, at + CITE.len() + close + 1, title.to_owned(), id.to_owned())); }
        from = at + CITE.len() + close + 1;
    }
    out
}

/// Os ids dos cartões citados no texto.
pub(super) fn cited_ids(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines().filter(|line| line.contains(CITE)).flat_map(|line| links(line).into_iter().map(|(_, _, _, id)| id))
}

/// Tira o marcador de lista do começo (`- `, `* `, `1. `).
fn list_marker(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).or_else(|| line.strip_prefix("• ")) { return Some(rest); }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    (digits > 0).then(|| line[digits..].strip_prefix(". ").or_else(|| line[digits..].strip_prefix(") "))).flatten()
}

/// O motivo vai como texto simples: o negrito e o itálico do markdown saem.
fn plain(text: &str) -> String { text.replace("**", "").replace("__", "").trim().trim_start_matches(['—', '-', ':']).trim().to_owned() }

/// Corta a mensagem nos cartões citados. Cada linha com link vira um item; as linhas recuadas logo abaixo dela (ou a
/// linha seguinte, num item de lista) são o motivo. O texto antes do link na mesma linha continua texto.
pub(super) fn split_cited(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut buffer = String::new();
    // Depois de um item: `Some(lista)` enquanto a linha seguinte ainda pode ser o motivo dele.
    let mut after_item: Option<bool> = None;
    let flush = |buffer: &mut String, out: &mut Vec<Block>| {
        let text = std::mem::take(buffer);
        if !text.trim().is_empty() { out.push(Block::Text(text.trim_end().to_owned())); }
    };
    for line in text.lines() {
        let found = links(line);
        if !found.is_empty() {
            let listed = list_marker(line).is_some();
            let lead = &line[..found[0].0];
            let lead = list_marker(lead).unwrap_or(lead).trim();
            if !lead.is_empty() { buffer.push_str(lead); buffer.push('\n'); }
            flush(&mut buffer, &mut out);
            for (n, (_, end, title, card)) in found.iter().enumerate() {
                let tail = &line[*end..found.get(n + 1).map_or(line.len(), |next| next.0)];
                let why: Vec<String> = Some(plain(tail)).filter(|t| !t.is_empty()).into_iter().collect();
                out.push(Block::Cited { card: card.clone(), title: plain(title), why });
            }
            after_item = Some(listed);
            continue;
        }
        let indented = line.starts_with([' ', '\t']);
        match (after_item, out.last_mut()) {
            (Some(listed), Some(Block::Cited { why, .. })) if !line.trim().is_empty() && list_marker(line).is_none() && (indented || listed) => {
                why.push(plain(line));
                continue;
            }
            (Some(_), _) if line.trim().is_empty() => { after_item = None; continue; }
            _ => {}
        }
        after_item = None;
        buffer.push_str(line);
        buffer.push('\n');
    }
    flush(&mut buffer, &mut out);
    out
}

/// "0,50" em português, "0.50" em inglês.
pub(super) fn money(value: f64) -> String {
    let text = format!("{value:.2}");
    if crate::i18n::english() { text } else { text.replace('.', ",") }
}

/// "lendo Slack e Gmail…": as integrações ligadas que a rodada consegue ler.
pub(super) fn reading_line(integrations: &[Integration]) -> String {
    let names: Vec<&str> = integrations.iter().filter(|i| reads(i)).map(|i| i.name.as_str()).collect();
    match names.split_last() {
        None => tr("assistant_reading_any"),
        Some((one, [])) => tr("assistant_reading").replace("{integracoes}", one),
        Some((last, head)) => tr("assistant_reading").replace("{integracoes}", &tr("assistant_and").replace("{a}", &head.join(", ")).replace("{b}", last)),
    }
}

/// A ordem dos apps do catálogo: Gmail, Google Agenda, Slack.
fn app_order(logo: Option<IntegrationLogo>) -> u8 {
    match logo { Some(IntegrationLogo::Gmail) => 0, Some(IntegrationLogo::GoogleCalendar) => 1, _ => 2 }
}

/// Os apps do catálogo do Assistente, um de cada, na ordem do cartão; o cartão some quando todos estão conectados.
pub(super) fn missing_apps(integrations: &[Integration]) -> Option<Vec<&Integration>> {
    let apps = featured_apps(integrations);
    apps.iter().any(|i| i.status != IntegrationState::Connected).then_some(apps)
}

/// A integração que a rodada consegue ler: conectada, com login válido, e com ferramenta de leitura.
pub(super) fn reads(integration: &Integration) -> bool { integration.status == IntegrationState::Connected && integration.readable }

/// Um de cada app do catálogo, na ordem do cartão; com duas contas do mesmo app fica a que a rodada lê, senão a
/// conectada, senão a primeira (a mesma regra do `featuredApps` do core).
pub(super) fn featured_apps(integrations: &[Integration]) -> Vec<&Integration> {
    let rank = |app: &Integration| if reads(app) { 2 } else if app.status == IntegrationState::Connected { 1 } else { 0 };
    let mut apps: Vec<&Integration> = Vec::new();
    for app in integrations.iter().filter(|i| i.logo.is_some()) {
        match apps.iter_mut().find(|kept| kept.logo == app.logo) {
            Some(kept) => if rank(app) > rank(kept) { *kept = app; },
            None => apps.push(app),
        }
    }
    apps.sort_by_key(|i| app_order(i.logo));
    apps
}

/// O que o Assistente lê em cada app do catálogo.
pub(super) fn app_reads(logo: IntegrationLogo) -> String {
    match logo {
        IntegrationLogo::Gmail => tr("assistant_app_gmail"),
        IntegrationLogo::GoogleCalendar => tr("assistant_app_googlecalendar"),
        IntegrationLogo::Slack => tr("assistant_app_slack"),
    }
}

/// O que falta num app do catálogo, com a ação dele: o login vencido ou o Conectar. Conectado é `None`: cada tela mostra
/// o seu estado.
pub(super) fn app_state_chip(app: &Integration, id: SharedString, open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
    match app.status {
        IntegrationState::Connected => None,
        IntegrationState::AuthRequired => Some(div().id(id).px(px(8.)).py(px(2.)).rounded_full().text_xs().text_color(theme::warning_text())
            .bg(theme::warning().opacity(0.12)).cursor_pointer().hover(|s| s.bg(theme::warning().opacity(0.2)))
            .child(tr("assistant_app_login")).on_click(open).into_any_element()),
        _ => Some(Button::new(id).xsmall().primary().rounded(px(10.)).label(tr("assistant_app_connect")).on_click(open).into_any_element()),
    }
}

/// O logo colorido (`assets/integrations-color`); os de `assets/integrations` são de uma cor só.
pub(super) fn logo_image(logo: IntegrationLogo) -> Arc<Image> {
    static LOGOS: LazyLock<[Arc<Image>; 3]> = LazyLock::new(|| [
        include_bytes!("../../assets/integrations-color/gmail.svg").as_slice(),
        include_bytes!("../../assets/integrations-color/googlecalendar.svg").as_slice(),
        include_bytes!("../../assets/integrations-color/slack.svg").as_slice(),
    ].map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()))));
    LOGOS[match logo { IntegrationLogo::Gmail => 0, IntegrationLogo::GoogleCalendar => 1, IntegrationLogo::Slack => 2 }].clone()
}

/// O desenho de traço simples no canto do resumo: a bandeja do dia, com o que chegou nela.
fn paint_doodle(bounds: Bounds<Pixels>, window: &mut Window) {
    let unit = f32::from(bounds.size.width) / 64.;
    let at = |x: f32, y: f32| point(bounds.origin.x + px(x * unit), bounds.origin.y + px(y * unit));
    let line = |points: &[(f32, f32)], closed: bool, color: Hsla, window: &mut Window| {
        let options = StrokeOptions { line_width: 2.2 * unit, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        let mut path = PathBuilder::stroke(px(2.2 * unit)).with_style(PathStyle::Stroke(options));
        for (n, (x, y)) in points.iter().enumerate() { if n == 0 { path.move_to(at(*x, *y)) } else { path.line_to(at(*x, *y)) } }
        if closed { path.close(); }
        if let Ok(path) = path.build() { window.paint_path(path, color); }
    };
    let ink = theme::muted();
    line(&[(10., 30.), (54., 30.), (51., 54.), (13., 54.)], true, ink, window);
    line(&[(22., 30.), (22., 14.), (27., 18.), (32., 14.), (32., 30.)], false, ink, window);
    line(&[(40., 30.), (46., 12.), (51., 14.), (46., 30.)], false, ink, window);
    line(&[(14., 40.), (50., 40.)], false, theme::accent(), window);
}

/// O cartão do resumo da manhã em volta do conteúdo da mensagem.
pub(super) fn summary_frame(content: Div) -> Div {
    div().relative().w_full().p(px(16.)).pr(px(68.)).rounded(px(14.)).border_1().border_color(theme::ask_card_border()).bg(theme::ask_card_bg())
        .child(canvas(|_, _, _| {}, |bounds, _, window, _| paint_doodle(bounds, window)).absolute().top(px(12.)).right(px(14.)).size(px(44.)))
        .child(content)
}

impl Hangar {
    /// O texto da mensagem com os cartões citados no lugar dos links.
    pub(super) fn render_assistant_blocks(&mut self, message: &str, blocks: &[Block], feed: &FeedCache, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap(px(10.));
        for (n, block) in blocks.iter().enumerate() {
            column = match block {
                Block::Text(text) => {
                    let view = self.assistant_text_view(&format!("{message}#{n}"), text, cx);
                    column.child(chat_text(&view, cx))
                }
                Block::Cited { card, title, why } => column.child(self.render_cited(&format!("{message}#{n}"), card, title, why, feed.card(card), cx)),
            };
        }
        column
    }

    /// Um cartão citado: o título é o link (abre o cartão inteiro embaixo) e a ação aparece ao passar o mouse.
    fn render_cited(&self, key: &str, id: &str, title: &str, why: &[String], card: Option<&Card>, cx: &mut Context<Self>) -> AnyElement {
        let expanded = self.assistant.cited_open.contains(key);
        let busy = self.assistant.busy.contains(id);
        let toggle = key.to_owned();
        let link = div().id(SharedString::from(format!("assistant-cite-{key}"))).min_w_0().text_color(theme::link()).underline()
            .font_weight(FontWeight::MEDIUM).whitespace_normal().child(title.to_owned())
            .when(card.is_some(), |el| el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                if !this.assistant.cited_open.remove(&toggle) { this.assistant.cited_open.insert(toggle.clone()); }
                cx.notify();
            })));
        let action = card.filter(|c| card_open(c)).map(|c| {
            let go = c.id.clone();
            let label = match c.body { CardBody::Task { .. } => tr("assistant_start"), CardBody::Action { .. } => tr("assistant_approve") };
            div().flex_shrink_0().opacity(0.).group_hover(CITE_GROUP, |s| s.opacity(1.)).when(busy, |el| el.opacity(1.))
                .child(Button::new(SharedString::from(format!("assistant-cite-go-{key}"))).xsmall().outline().rounded(px(10.)).label(label)
                    .loading(busy).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.assistant_card_go(&go, window, cx))))
        });
        let state = card.and_then(state_text).map(|text| div().flex_shrink_0().text_xs().text_color(theme::muted()).child(text));
        let error = card.and_then(|c| self.assistant.card_errors.get(&c.id)).cloned()
            .map(|e| div().id(SharedString::from(format!("assistant-cite-error-{key}"))).role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(e));
        div().group(CITE_GROUP).flex().gap(px(10.))
            .child(div().mt(px(9.)).size(px(5.)).flex_shrink_0().rounded_full().bg(theme::faint()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(div().flex().flex_wrap().items_center().gap(px(8.)).child(link).children(action).children(state))
                .children(why.iter().map(|line| div().text_sm().text_color(theme::muted()).whitespace_normal().child(line.clone())))
                .children(error)
                .children(card.filter(|_| expanded).map(|card| div().pt(px(6.)).child(self.render_assistant_card(card, cx)))))
            .into_any_element()
    }

    /// O cartão de apps no topo da conversa, enquanto Gmail, Google Agenda ou Slack não estiver conectado.
    pub(super) fn render_assistant_apps(&self, status: &Status, cx: &mut Context<Self>) -> Option<AnyElement> {
        let apps = missing_apps(&status.integrations)?;
        let tiles = apps.into_iter().map(|app| {
            let logo = app.logo.unwrap_or(IntegrationLogo::Slack);
            let reads = app_reads(logo);
            let id = SharedString::from(format!("assistant-app-{}", app.id));
            let open = cx.listener(|this, _, window, cx| this.open_settings(super::super::settings::Page::Integrations, window, cx));
            let state = app_state_chip(app, id, open).unwrap_or_else(|| div().px(px(8.)).py(px(2.)).rounded_full().text_xs()
                .text_color(theme::success_text()).bg(theme::success().opacity(0.12)).child(format!("● {}", tr("assistant_app_connected"))).into_any_element());
            div().flex_1().min_w(px(170.)).flex().flex_col().items_start().gap(px(6.)).p(px(10.)).rounded(px(10.)).bg(theme::inset())
                .child(div().size(px(34.)).flex().items_center().justify_center().rounded(px(9.)).bg(theme::elevated()).border_1().border_color(theme::border())
                    .child(img(logo_image(logo)).size(px(20.)).object_fit(ObjectFit::Contain)))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(app.name.clone()))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(reads))
                .child(state)
        });
        Some(in_column(div().my(px(6.)).p(px(14.)).rounded(px(14.)).border_1().border_color(theme::ask_card_border()).bg(theme::ask_card_bg())
            .flex().flex_col().gap(px(10.))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("assistant_apps_title")))
            .child(div().flex().flex_wrap().gap(px(10.)).children(tiles))).into_any_element())
    }

    /// A linha da rodada em andamento: os três pontos e o que ela está lendo.
    pub(super) fn render_assistant_typing(&self, status: &Status) -> AnyElement {
        in_column(div().id("assistant-typing").py(px(8.)).flex().items_center().gap(px(10.)).text_sm().text_color(theme::muted())
            .child(TypingDots::new("assistant-typing-dots")).child(reading_line(&status.integrations))).into_any_element()
    }

    /// "↓ N novidades": chegou mensagem enquanto a conversa estava rolada para cima.
    pub(super) fn render_assistant_news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.assistant.unseen;
        if n == 0 { return None; }
        let label = if n == 1 { tr("assistant_news_1") } else { tr("assistant_news").replace("{n}", &n.to_string()) };
        let pill = floating_pill("assistant-news", theme::border(), cx).pl(px(11.))
            .child(div().flex().items_center().gap(px(6.)).child(chrome::small_icon(IconName::ArrowDown, 14., theme::text())).child(label))
            .on_click(cx.listener(|this, _, _, cx| { this.assistant.unseen = 0; this.assistant.scroll.scroll_to_bottom(); cx.notify(); }));
        Some(div().absolute().bottom(px(12.)).left_0().right_0().flex().justify_center()
            .child(jump_fade(div().child(floating_material(pill, 15.)), "assistant-news-in", cx)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, cited_ids, featured_apps, missing_apps, money, split_cited};
    use hangar_api::assistant::{Integration, IntegrationLogo, IntegrationState};

    fn cited(card: &str, title: &str, why: &[&str]) -> Block {
        Block::Cited { card: card.into(), title: title.into(), why: why.iter().map(|s| (*s).to_owned()).collect() }
    }

    #[test]
    fn morning_summary_items_take_the_line_below_as_the_reason() {
        let text = "**Bom dia, Jefferson!**\nO build falhou à noite.\n\n- [💬 Revisar o PR #1012](assistant-card:a)\n  O Ciclano pediu às 13h22.\n- [Responder o Fulano](assistant-card:b)\n  Deixei a resposta pronta.";
        assert_eq!(split_cited(text), vec![
            Block::Text("**Bom dia, Jefferson!**\nO build falhou à noite.".into()),
            cited("a", "💬 Revisar o PR #1012", &["O Ciclano pediu às 13h22."]),
            cited("b", "Responder o Fulano", &["Deixei a resposta pronta."]),
        ]);
        assert_eq!(cited_ids(text).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn inline_link_keeps_the_sentence_and_the_next_paragraph() {
        let text = "A Beltrana pediu o link. [💬 Mandar o link](assistant-card:c)\n\nNo resto, nada novo.";
        assert_eq!(split_cited(text), vec![
            Block::Text("A Beltrana pediu o link.".into()),
            cited("c", "💬 Mandar o link", &[]),
            Block::Text("No resto, nada novo.".into()),
        ]);
    }

    #[test]
    fn text_without_card_links_stays_whole() {
        assert_eq!(split_cited("Olá [site](https://x.dev)\nfim"), vec![Block::Text("Olá [site](https://x.dev)\nfim".into())]);
        assert_eq!(cited_ids("[x](assistant-card:)").count(), 0, "id vazio não é citação");
    }

    #[test]
    fn money_uses_the_comma_in_portuguese() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(money(0.5), "0,50");
        crate::i18n::english_in_this_thread(true);
        assert_eq!(money(0.5), "0.50");
    }

    fn app(id: &str, logo: IntegrationLogo, status: IntegrationState, readable: bool) -> Integration {
        Integration { id: id.into(), name: id.into(), logo: Some(logo), status, readable, used: true }
    }

    #[test]
    fn two_accounts_of_one_app_show_once_preferring_the_one_the_round_reads() {
        use IntegrationState::{Connected, NotConnected};
        let list = [
            app("slack", IntegrationLogo::Slack, NotConnected, false),
            app("gmail-a", IntegrationLogo::Gmail, NotConnected, false),
            app("gmail-b", IntegrationLogo::Gmail, Connected, false),
            app("gmail-c", IntegrationLogo::Gmail, Connected, true),
            app("agenda-a", IntegrationLogo::GoogleCalendar, NotConnected, false),
            app("agenda-b", IntegrationLogo::GoogleCalendar, Connected, false),
        ];
        let ids = |apps: Vec<&Integration>| apps.into_iter().map(|a| a.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(featured_apps(&list)), ["gmail-c", "agenda-b", "slack"]);
        assert_eq!(missing_apps(&list).map(ids), Some(vec!["gmail-c".to_owned(), "agenda-b".to_owned(), "slack".to_owned()]));
        // A conta desconectada a mais não segura o cartão quando cada app já tem uma conectada.
        let connected = [app("gmail-a", IntegrationLogo::Gmail, NotConnected, false), app("gmail-b", IntegrationLogo::Gmail, Connected, true)];
        assert!(missing_apps(&connected).is_none());
    }
}
