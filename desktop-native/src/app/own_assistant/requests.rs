//! O pedido de uma sessão para ligar o assistente que ela fez (evento `own_assistant` da lista de cada máquina): um cartão na
//! conversa que pediu, com o que ele ganha. Ligar grava o endereço, guarda a chave da página e põe o botão na barra.
use super::*;
use super::{access::Access, options::{Address, address}};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(in crate::app) struct Request { id: String, interaction_id: String, origin: String, name: String, url: String }

#[derive(Deserialize)]
struct Event { requests: Vec<Request> }

/// Pedidos do evento `own_assistant`; `None` = corpo que não se lê (os cartões anteriores ficam).
pub(in crate::app) fn parse(data: &Value) -> Option<Vec<Request>> { serde_json::from_value::<Event>(data.clone()).ok().map(|event| event.requests) }

/// `sending`: a resposta em voo; `Some(true)` é o Ligar.
struct Card { request: Request, sending: Option<bool>, error: Option<String> }

/// O que acabou de ser ligado, à vista na conversa que pediu até a pessoa o abrir.
struct Linked { origin: String, name: String }

#[derive(Default)]
pub(super) struct Cards { open: HashMap<String, Vec<Card>>, linked: Option<Linked> }

impl Cards {
    /// A lista nova da máquina. O cartão com resposta em voo fica: a máquina o fecha antes de a resposta chegar aqui.
    fn apply(&mut self, server: &str, list: Vec<Request>) -> bool {
        let mut old = self.open.remove(server).unwrap_or_default();
        let had = !old.is_empty();
        let mut cards: Vec<Card> = list.into_iter().map(|request| {
            match old.iter().position(|card| card.request.interaction_id == request.interaction_id) {
                Some(at) => old.swap_remove(at),
                None => Card { request, sending: None, error: None },
            }
        }).collect();
        cards.extend(old.into_iter().filter(|card| card.sending.is_some()));
        let has = !cards.is_empty();
        if has { self.open.insert(server.to_owned(), cards); }
        had || has
    }

    fn card(&mut self, server: &str, id: &str) -> Option<&mut Card> { self.open.get_mut(server)?.iter_mut().find(|card| card.request.id == id) }

    fn remove(&mut self, server: &str, id: &str) {
        let Some(cards) = self.open.get_mut(server) else { return };
        cards.retain(|card| card.request.id != id);
        if cards.is_empty() { self.open.remove(server); }
    }
}

/// O que ligar muda: o assistente do Hangar continua como estava, e o que era de outro site (faixa, senha do cofre) não passa
/// para o novo.
fn connected(before: &Config, name: &str, url: &str) -> Config {
    let origin = |config: &Config| config.site().map(|site| site.origin);
    let next = Config { on: true, name: name.to_owned(), url: url.to_owned(), together: if before.on { before.together } else { true }, ..before.clone() };
    if origin(before) == origin(&next) { next } else { Config { strip_url: String::new(), login: None, ..next } }
}

fn frame(id: String, title: String, detail: Div, icon: AnyElement, aside: Option<AnyElement>) -> Stateful<Div> {
    div().id(SharedString::from(id)).role(Role::Group).aria_label(title.clone()).w_full().max_w(px(560.)).p(px(16.)).rounded(px(14.))
        .bg(theme::surface()).border_1().border_color(theme::border_strong()).shadow(theme::card_shadow()).flex().flex_col().gap(px(14.))
        .child(div().flex().items_center().gap(px(12.))
            .child(div().flex_none().size(px(38.)).rounded(px(10.)).bg(theme::accent_dim()).flex().items_center().justify_center().child(icon))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title))
                .child(detail))
            .children(aside))
}

impl Hangar {
    /// Pedidos novos de uma máquina (`None` na queda do stream, que os reenvia ao voltar). Devolve se a tela muda.
    pub(in crate::app) fn set_own_requests(&mut self, key: &str, data: Option<&Value>, cx: &mut Context<Self>) -> bool {
        let list = match data.map(parse) {
            None => Vec::new(),
            Some(Some(list)) => {
                // A máquina voltou a falar: a chave que ela ainda não tirou é pedida de novo.
                self.end_own_keys(Some(key), cx);
                list
            }
            Some(None) => {
                crate::log_line("assistant: own_assistant event not understood, the previous cards stay");
                return false;
            }
        };
        let changed = self.own_assistant.cards.apply(key, list);
        // Sem o identificador das máquinas, o cartão não acha a sessão que pediu.
        if changed { self.ensure_identities(); }
        changed
    }

    pub(in crate::app) fn own_requests_open(&self) -> bool { !self.own_assistant.cards.open.is_empty() }

    fn answer_own_request(&mut self, key: &str, id: &str, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.machine_api(key);
        let Some(card) = self.own_assistant.cards.card(key, id).filter(|card| card.sending.is_none()) else { return };
        cx.notify();
        if allow && address(&card.request.url) != Address::Good {
            card.error = Some(tr("own_assistant_bad_address"));
            return;
        }
        let Some(api) = api else {
            card.error = Some(tr("network_error"));
            return;
        };
        (card.sending, card.error) = (Some(allow), None);
        let (request, at) = (card.request.clone(), api.identity());
        let body = json!({"interaction_id": request.interaction_id, "decision": if allow { "allow" } else { "decline" }});
        let path = request.id.clone();
        let sent = async move { api.server_send(reqwest::Method::POST, &["own-assistant", "requests", &path], Some(body), 30).await };
        let key = key.to_owned();
        run(&self.runtime, sent, window, cx, move |this: &mut Self, result, window, cx| {
            let result = result.and_then(|reply| {
                if !allow { return Ok(None); }
                let text = |field: &str| reply[field].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
                text("device_id").zip(text("token")).map(Some).ok_or_else(|| Failure::local("invalid_response"))
            });
            match result {
                Ok(issued) => {
                    this.own_assistant.cards.remove(&key, &request.id);
                    if let Some((device_id, token)) = issued { this.own_assistant_allowed(key, at, device_id, token, request, window, cx); }
                }
                Err(error) => if let Some(card) = this.own_assistant.cards.card(&key, &request.id) {
                    (card.sending, card.error) = (None, Some(Self::fetch_failure(&error)));
                },
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn own_assistant_allowed(&mut self, server: String, at: String, device_id: String, token: String, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let next = connected(&self.own_assistant.config, &request.name, &request.url);
        let Some(site) = next.site() else { return };
        self.own_assistant.keys.replace(Access { server, device_id, url: at, token, origin: site.origin });
        self.save_own_keys(cx);
        self.end_own_keys(None, cx);
        // Os campos abertos em Configurações ainda têm o endereço anterior e o gravariam por cima.
        self.forget_own_fields();
        self.set_own_config(next, window, cx);
        self.own_access_changed(cx);
        self.own_assistant.cards.linked = Some(Linked { origin: request.origin, name: request.name });
    }

    /// Abriu: o aviso de que está ligado já cumpriu o papel dele.
    pub(super) fn own_assistant_seen(&mut self) { self.own_assistant.cards.linked = None; }

    /// Os cartões que passam em `keep`, de todas as máquinas, a ativa primeiro. O de ligado só sai na conversa que pediu.
    pub(in crate::app) fn own_request_cards(&self, keep: &dyn Fn(&str) -> bool, here: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut cards: Vec<AnyElement> = Vec::new();
        for key in self.machines_active_first(&self.own_assistant.cards.open) {
            for card in self.own_assistant.cards.open[key].iter().filter(|card| keep(&card.request.origin)) { cards.push(self.render_own_request(key, card, cx)); }
        }
        cards.extend(self.own_assistant.cards.linked.as_ref().filter(|linked| here && self.own_assistant_active() && keep(&linked.origin)).map(|linked| self.render_own_linked(linked, cx)));
        cards.into_iter().map(|card| div().px(px(8.)).py(px(6.)).child(card).into_any_element()).collect()
    }

    fn render_own_request(&self, key: &str, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let (request, off) = (&card.request, card.sending.is_some());
        let line = |icon: IconName, text: &str| div().flex().items_center().gap(px(10.))
            .child(div().flex_none().child(chrome::small_icon(icon, 16., theme::accent_text()))).child(div().min_w_0().whitespace_normal().child(tr(text)));
        let hangar = cx.entity().downgrade();
        let answer = |allow: bool| {
            let (key, id, hangar) = (key.to_owned(), request.id.clone(), hangar.clone());
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| { let _ = hangar.update(cx, |this, cx| this.answer_own_request(&key, &id, allow, window, cx)); }
        };
        // O endereço desta máquina, visto de outro computador, é outro programa ou nada.
        let elsewhere = servers::is_this_computer(&request.url) && !servers::is_this_computer(key);
        let url = div().font_family(theme::MONO).text_size(px(12.)).text_color(theme::muted()).truncate().child(request.url.trim_end_matches('/').to_owned());
        let note = |text: String, color: Hsla| div().text_size(px(12.)).text_color(color).whitespace_normal().child(text);
        frame(format!("own-assistant-ask-{}", request.id), tr("own_assistant_ask_title").replace("{name}", &request.name), url,
            chrome::small_icon(IconName::Bot, 20., theme::accent_text()).into_any_element(), None)
            .child(div().flex().flex_col().gap(px(9.)).text_size(px(13.)).text_color(theme::text())
                .child(line(IconName::AppWindow, "own_assistant_ask_button"))
                .child(line(IconName::Mic, "own_assistant_ask_microphone"))
                .child(line(IconName::KeyRound, "own_assistant_ask_key")))
            .child(note(tr("own_assistant_ask_undo"), theme::muted()))
            .when(elsewhere, |el| el.child(note(tr("own_assistant_ask_elsewhere").replace("{machine}", &self.vault_machine_label(key, cx)), theme::warning_text())))
            .children(card.error.clone().map(|error| div().id("own-assistant-ask-error").role(Role::Alert).child(note(error, theme::danger_text()))))
            .child(div().flex().items_center().gap(px(8.))
                .child(press(SharedString::from(format!("own-assistant-allow-{}", request.id)), Look::Primary).disabled(off).when(off, |el| el.opacity(0.7))
                    .child(tr(if card.sending == Some(true) { "own_assistant_ask_connecting" } else { "own_assistant_ask_connect" })).on_click(answer(true)))
                .child(press(SharedString::from(format!("own-assistant-decline-{}", request.id)), Look::Plain).disabled(off).when(off, |el| el.opacity(0.7))
                    .child(tr("own_assistant_ask_later")).on_click(answer(false))))
            .into_any_element()
    }

    fn render_own_linked(&self, linked: &Linked, cx: &mut Context<Self>) -> AnyElement {
        let icon = match self.own_assistant.icon.clone() {
            Some(icon) => img(icon).size(px(24.)).rounded(px(5.)).into_any_element(),
            None => chrome::small_icon(IconName::Bot, 20., theme::accent_text()).into_any_element(),
        };
        let done = div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::success_text())
            .child(chrome::small_icon(IconName::Check, 14., theme::success_text())).child(tr("own_assistant_linked_sub"));
        let open = press("own-assistant-linked-open", Look::Primary).child(tr("own_assistant_open"))
            .on_click(cx.listener(|this, _, window, cx| this.open_own_assistant(window, cx))).into_any_element();
        frame("own-assistant-linked".into(), tr("own_assistant_linked_title").replace("{name}", &linked.name), done, icon, Some(open)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Cards, Config, connected, parse};
    use serde_json::json;

    fn requests(ids: &[&str]) -> Vec<super::Request> {
        let rows: Vec<_> = ids.iter().map(|id| json!({"id": id, "interaction_id": format!("i-{id}"), "origin": "casa::web", "name": "Harvey", "url": "http://127.0.0.1:8790/"})).collect();
        parse(&json!({"requests": rows})).unwrap()
    }

    #[test]
    fn the_event_reads_the_requests_and_rejects_a_broken_body() {
        assert_eq!(requests(&["a", "b"]).len(), 2);
        assert_eq!(parse(&json!({"requests": []})), Some(Vec::new()));
        for broken in [json!({}), json!({"requests": [{"id": "a"}]}), json!([])] { assert_eq!(parse(&broken), None, "{broken}"); }
    }

    #[test]
    fn a_card_being_answered_stays_when_the_machine_closes_it_first() {
        let mut cards = Cards::default();
        assert!(!cards.apply("casa", Vec::new()), "nada antes nem depois");
        assert!(cards.apply("casa", requests(&["a", "b"])));
        cards.card("casa", "a").unwrap().sending = Some(true);
        assert!(cards.apply("casa", Vec::new()));
        assert!(cards.card("casa", "a").is_some() && cards.card("casa", "b").is_none());
        cards.remove("casa", "a");
        assert!(cards.open.is_empty());
    }

    #[test]
    fn connecting_keeps_the_hangar_assistant_and_leaves_nothing_of_another_site() {
        let first = connected(&Config::default(), "Harvey", "http://127.0.0.1:8790/");
        assert!(first.on && first.together && first.active());
        let before = Config { on: true, name: "Velho".into(), url: "https://velho.test/desk".into(), strip_url: "https://velho.test/strip".into(),
            login: Some(("id".into(), "senha".into())), ..Default::default() };
        let moved = connected(&before, "Harvey", "http://127.0.0.1:8790/");
        assert!(moved.strip_url.is_empty() && moved.login.is_none() && !moved.together, "a escolha de quem atende é da pessoa");
        let same = connected(&before, "Harvey", "https://velho.test/outra");
        assert!(same.login == before.login && same.strip_url == before.strip_url);
    }
}
