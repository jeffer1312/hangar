//! O conteúdo dos menus com palco da conversa nova: a máquina, a conta e onde o agente trabalha, este com as páginas internas
//! (de qual branch a cópia começa, as cópias que já existem e o Git da pasta). O desenho do alto é do `menu_stage`.
use super::*;
use super::menu_stage::{ACCOUNT_HOLD, BARE_HOLD, FOLDER_HOLD, Gauge, HERE, MACHINE_HOLD, Mark, MenuMotion, NEW, PLACE_HOLD, Page, Spotted, Stop, accounts, card, card_head, card_title, fits, heading,
    machines, pane, places, pressable, radio, short_trail, stop_seat, tile, trail, usage_color};
use crate::app::main_machine::stage::Clock;
use gpui_kit::{HighlightStyle, StyledText, component::{VirtualListScrollHandle, tooltip::Tooltip, v_virtual_list}};

/// Com mais opções que isto o menu de máquina ou de conta ganha a busca.
const SEARCH_FROM: usize = 6;
/// A altura de um cartão de máquina, de conta e dos três de lugar juntos, só para decidir se o palco cabe.
const MACHINE_ROOM: f32 = 76.;
const ACCOUNT_ROOM: f32 = 64.;
const PLACE_ROOM: f32 = 211.;
/// Lista longa rola: só o começo dela conta para o palco caber.
const LIST_ROOM: f32 = 216.;
/// A altura do que o menu de pasta tem além da lista: a busca, as raízes, "Usar" e o rodapé.
const FOLDER_ROOM: f32 = 168.;
/// A lista de pastas com folga na janela, e o mínimo dela na baixa.
const FOLDER_LIST: f32 = 206.;
const FOLDER_LIST_MIN: f32 = 112.;
/// A chave da conta "Padrão" na conversa fechada, que não tem caminho.
const REOPEN_DEFAULT: &str = "default";

/// A altura do título de um trecho da lista de bases e a de uma branch: a lista só monta o que está à vista e precisa delas antes.
const BASE_TITLE: f32 = 37.;
const BASE_ROW: f32 = 48.;

enum BaseRow { Title(String), Branch(BranchChoice) }

type PickAccount = Rc<dyn Fn(&mut NewSession, &mut Window, &mut Context<NewSession>)>;

/// Uma conta do menu, de qualquer agente. `note`: o que se lê ao lado do nome ("atual", o e-mail, o login).
struct AccountRow { key: String, id: String, label: String, note: String, aria: String, credential: Option<String>, disabled: bool, pick: PickAccount }

/// A cor da máquina escrita: no tom da marca ela não se lê em todo tema.
fn readable(color: Hsla) -> Hsla { Hsla { l: if theme::is_dark() { color.l.max(0.74) } else { color.l.min(0.4) }, ..color } }

/// O trecho de `label` que casou com a busca, aceso. `query` já vem em minúsculas.
pub(in crate::app) fn found_in(label: &str, query: &str) -> Option<std::ops::Range<usize>> {
    if query.is_empty() { return None; }
    let at = label.to_lowercase().find(query)?;
    let range = at..at + query.len();
    label.get(range.clone()).is_some_and(|part| part.to_lowercase() == query).then_some(range)
}

fn counted(n: usize, one: &str, many: &str) -> String { if n == 1 { tr_shared(one, &[]) } else { tr_shared(many, &[("n", &n.to_string())]) } }

/// Uma linha do quadro "Numa cópia nova": o rótulo, o valor e o ícone do que se faz com ele.
fn field(label: String, value: impl IntoElement, end: Option<IconName>) -> Div {
    div().w_full().min_h(px(44.)).px(px(13.)).py(px(6.)).flex().items_center().gap(px(10.))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(12.5)).line_height(px(17.)).text_color(theme::muted()).child(label))
            .child(value))
        .children(end.map(|icon| chrome::small_icon(icon, 16., theme::muted())))
}

impl NewSession {
    /// A conta escolhida no menu aberto, como chave das linhas dele.
    fn account_key(&self) -> String {
        if let Some(reopen) = &self.reopen_config { return reopen.clone().unwrap_or_else(|| REOPEN_DEFAULT.to_owned()); }
        if self.proxy_accounts().is_some() { return self.engine_account.clone(); }
        match self.provider {
            "antigravity" => self.agy_route().to_owned(),
            "codex" => self.codex_account.clone(),
            _ => self.config.clone().unwrap_or_default(),
        }
    }

    /// O agente dono das contas do menu aberto.
    fn account_provider(&self) -> &'static str {
        if self.reopen_config.is_some() { "claude" } else if self.proxy_accounts().is_some() { "codex" } else { self.provider }
    }

    fn account_rows(&self) -> Vec<AccountRow> {
        let active = |c: &ConfigDir| if c.active { tr("create_current") } else { String::new() };
        let spoken = |label: &str, hint: &str| if hint.is_empty() { label.to_owned() } else { format!("{label}, {hint}") };
        if self.reopen_config.is_some() {
            // `config_dir` nulo no resume = a conta dona da conversa, que aqui é a do servidor.
            let default = self.reopen_default.then(|| AccountRow { key: REOPEN_DEFAULT.into(), id: "reopen-account-default".into(), label: tr("create_default"),
                note: String::new(), aria: tr("create_default"), credential: None, disabled: false,
                pick: Rc::new(|this, _, _| this.reopen_config = Some(None)) });
            return default.into_iter().chain(self.accounts().map(|c| {
                let path = c.path.clone();
                AccountRow { key: path.clone(), id: format!("reopen-account-{path}"), label: c.label.clone(), note: active(c), aria: spoken(&c.label, &self.config_hint(c)),
                    credential: Some(format!("claude:{path}")), disabled: false, pick: Rc::new(move |this, _, _| this.reopen_config = Some(Some(path.clone()))) }
            })).collect();
        }
        if let Some(accounts) = self.proxy_accounts() {
            return accounts.iter().map(|account| {
                let id = account.account.clone();
                let label = if account.label.is_empty() { account.email.clone() } else { account.label.clone() };
                AccountRow { key: id.clone(), id: format!("new-chat-engine-account-{id}"), aria: spoken(&label, &account.email), label, note: account.email.clone(),
                    credential: Some(account.credential_id.clone()), disabled: self.creating || self.engines.loading,
                    pick: Rc::new(move |this, window, cx| if this.engine_account != id {
                        this.engine_account = id.clone();
                        this.build_engine_account_pick(window, cx);
                        this.load_models(window, cx);
                    }) }
            }).collect();
        }
        match self.provider {
            "antigravity" => self.agy.ok().into_iter().flatten().map(|account| {
                let id = account.id.clone();
                AccountRow { key: id.clone(), id: format!("new-chat-agy-{id}"), label: account.label(), note: account.hint(), aria: spoken(&account.label(), &account.hint()),
                    credential: Some(account.credential.clone()), disabled: self.creating, pick: Rc::new(move |this, window, cx| this.choose_agy_account(id.clone(), window, cx)) }
            }).collect(),
            "codex" => self.codex.ok().into_iter().flatten().map(|account| {
                let id = account.id.clone();
                AccountRow { key: id.clone(), id: format!("new-chat-codex-{id}"), label: account.name.clone(), note: account.hint(), aria: spoken(&account.name, &account.hint()),
                    credential: account.credential_id.clone(), disabled: false,
                    pick: Rc::new(move |this, window, cx| {
                        this.wish = None;
                        this.codex_touched = true;
                        if this.codex_account != id { this.codex_account = id.clone(); this.load_models(window, cx); }
                    }) }
            }).collect(),
            _ => self.accounts().map(|c| {
                let path = c.path.clone();
                let on = self.config.as_ref() == Some(&path);
                AccountRow { key: path.clone(), id: format!("new-chat-account-{path}"), label: c.label.clone(), note: active(c), aria: spoken(&c.label, &self.config_hint(c)),
                    credential: Some(format!("claude:{path}")), disabled: !on && self.account_exhausted(&path),
                    pick: Rc::new(move |this, window, cx| {
                        (this.model_choice_touched, this.account_touched) = (true, true);
                        // A mesma conta mantém o "abrir nela mesmo assim"; outra passa pela regra dos 95%.
                        if this.config.as_ref() != Some(&path) { this.pick_account(path.clone(), window, cx); }
                    }) }
            }).collect(),
        }
    }

    /// O menu `menu` abre com a busca à vista, e por isso com o foco nela.
    pub(super) fn menu_searches(&self, menu: Menu) -> bool {
        match menu {
            Menu::Machine => self.servers.ok().is_some_and(|list| list.len() > SEARCH_FROM),
            Menu::Account => self.account_rows().len() > SEARCH_FROM,
            Menu::Branch | Menu::Mode => false,
            Menu::Folder | Menu::Model => true,
        }
    }

    /// Onde o agente vai trabalhar, como chave do palco.
    pub(super) fn place_key(&self) -> String {
        if self.new_branch || !self.branch.is_empty() { NEW.to_owned() } else { self.existing.clone().unwrap_or_else(|| HERE.to_owned()) }
    }

    /// A branch de onde a cópia nova parte, como a pessoa a lê: a principal sem o remoto.
    pub(super) fn base_shown(&self) -> String {
        if !self.branch.is_empty() { return self.branch.clone(); }
        let base = self.chosen_base();
        self.checkout.ok().and_then(Option::as_ref).map(|checkout| base_label(checkout, &base).to_owned()).unwrap_or(base)
    }

    /// A página a desenhar: sem as branches lidas só há o começo do menu, e de onde partir só existe na cópia nova.
    fn place_page(&self) -> Page {
        if !matches!(self.checkout.ok(), Some(Some(_))) || self.page == Page::Base && !self.new_branch { Page::Menu } else { self.page }
    }

    /// Os menus de máquina, de conta e de onde o agente trabalha. Com `pair`, sem palco: o menu abre dentro do diálogo do aceite,
    /// de largura própria e pouca altura.
    pub(super) fn render_stage_menu(&mut self, menu: Menu, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        if !self.motion.shows(menu) { self.motion = MenuMotion::open(menu); }
        let shared = self.motion.shared.unwrap_or_else(|| menu == Menu::Machine && !self.central && !self.pair && !self.no_project()
            && self.branch_pill_label().is_some());
        self.motion.shared = Some(shared);
        // No aceite de par a máquina é a da caixa da Empresa: o menu traz só onde o agente trabalha.
        let place = shared || menu == Menu::Branch || menu == Menu::Machine && self.pair;
        let page = if place { self.place_page() } else { Page::Menu };
        let accounts = if menu == Menu::Account { self.account_rows() } else { Vec::new() };
        let machines = self.servers.ok().map_or(0, Vec::len);
        let cards = if place {
            matches!(self.checkout.ok(), Some(Some(_))).then(|| PLACE_ROOM + if shared { 30. + (machines as f32 * MACHINE_ROOM).min(LIST_ROOM) } else { 0. })
        } else if menu == Menu::Account { (!accounts.is_empty()).then(|| (accounts.len() as f32 * ACCOUNT_ROOM).min(LIST_ROOM)) }
            else { (machines > 0).then(|| (machines as f32 * MACHINE_ROOM).min(LIST_ROOM)) };
        self.motion.staged = page == Page::Menu && !self.pair && cards.is_some_and(|cards| fits(room, cards));
        let key = if place { self.place_key() } else if menu == Menu::Account { self.account_key() } else { self.shown_key() };
        let clock = self.motion.clock(cx);
        self.motion.follow(&key, self.base_shown(), page, clock);
        let (id, body) = match page {
            Page::Base => ("new-chat-base-page", self.render_base_page(room, cx)),
            Page::Existing => ("new-chat-existing-page", self.render_existing_page(cx)),
            Page::Git => ("new-chat-git-page", self.render_git_page(cx)),
            Page::Menu if menu == Menu::Account => ("new-chat-account-menu", self.render_account_menu(accounts, clock, cx)),
            Page::Menu if !place => ("new-chat-where-menu", self.render_machine_menu(clock, cx)),
            Page::Menu => ("new-chat-branch-menu", {
                let machines = shared.then(|| self.render_shared_machines(clock, cx));
                pane().children(machines).children(self.render_place(clock, cx))
            }),
        };
        let live = self.menu.get() == Some(menu);
        self.motion.sheet(id, room, clock, live, body.track_focus(&self.menu_focus))
    }

    // ---- Máquina ----

    fn render_machine_menu(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        let list: Vec<Spotted> = self.servers.ok().into_iter().flatten().map(|choice| {
            let tag = self.machine_tag(&choice.key);
            Spotted { key: choice.key.clone(), name: super::super::tags::machine_name(tag, &choice.label, &choice.address), icon: machine_look(tag, &choice.id).0, off: choice.offline }
        }).collect();
        let staged = self.motion.staged;
        pane().when(staged, |el| el.child(machines(&self.motion, &list, clock)))
            .child(heading(staged, tr_shared("new_chat_machine_title", &[]), tr_shared("new_chat_machine_body", &[]), None))
            .child(self.render_machine_cards(clock, cx))
    }

    /// As máquinas em cima de onde o agente trabalha, no menu que traz os dois: só os cartões, porque o palco ali é o da pasta.
    fn render_shared_machines(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().pt(px(6.)).child(popup::title(tr("new_chat_run_on"), None))
            .child(div().id("new-chat-machine-rail").max_h(px(260.)).overflow_y_scroll().child(self.render_machine_cards(clock, cx)))
    }

    fn render_machine_cards(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        let query = self.menu_filter(cx);
        let list = match (&self.servers.value, self.servers.ok()) {
            _ if self.servers.loading => return popup::skeleton("new-chat-machines", 2),
            (Some(Err(error)), _) => return div().child(Self::menu_failure("new-chat-machines-error", error.clone(), |this, window, cx| this.load_servers(window, cx), cx)),
            (_, Some(list)) => list,
            _ => return div(),
        };
        let shown = self.shown_key();
        // No menu com os dois, quem anda é onde o agente trabalha: a máquina já aparece marcada.
        let shared = self.motion.shared == Some(true);
        let cards: Vec<AnyElement> = list.iter().filter(|c| wanted(&query, &c.label, &c.address)).map(|choice| {
            let current = choice.key == shown;
            let mark = if shared { if current { (1., 1.) } else { (0., 0.) } } else { self.motion.mark(&choice.key, clock) };
            self.render_machine_card(choice, current, mark, cx)
        }).collect();
        div().flex().flex_col().when(self.menu_searches(Menu::Machine), |el| el.child(self.menu_search()))
            .when(cards.is_empty(), |el| el.child(Self::menu_list("new-chat-machine-list", Vec::new()))).children(cards)
    }

    fn render_machine_card(&self, choice: &ServerChoice, current: bool, mark: (f32, f32), cx: &mut Context<Self>) -> AnyElement {
        let key = choice.key.clone();
        let tag = self.machine_tag(&key);
        let (icon, color) = machine_look(tag, &choice.id);
        let name = super::super::tags::machine_name(tag, &choice.label, &choice.address);
        // Etiqueta com outro nome: o nome desta tela fica ao lado, menor, para reconhecer a máquina.
        let hint = [(name != choice.label).then(|| choice.label.clone()), choice.offline.then(|| tr("new_chat_machine_offline"))]
            .into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let aria = [Some(name.clone()), (!hint.is_empty()).then(|| hint.clone()), current.then(|| tr("create_current"))]
            .into_iter().flatten().collect::<Vec<_>>().join(", ");
        let tip = [self.machine_reason(&key), self.accounts_tip(&key)].into_iter().flatten().collect::<Vec<_>>().join("\n");
        card(mark.0).child(card_head(SharedString::from(format!("new-chat-machine-{key}")), aria, false)
            .role(Role::RadioButton).aria_toggled(if current { Toggled::True } else { Toggled::False })
            .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .child(tile(icon, color))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(div().flex().items_center().gap(px(8.)).child(card_title(name).text_color(readable(color)))
                    .when(!hint.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(hint))))
                .children(self.machine_accounts(&key)))
            .child(radio(mark))
            .on_click(cx.listener(move |this, _, window, cx| {
                let (before, shared) = (this.shown_key(), this.motion.shared == Some(true));
                // No menu com os dois, a máquina de agora não é motivo para fechar onde ainda se escolhe o lugar.
                if before == key && shared { return; }
                if before != key { this.pick_machine(key.clone(), window, cx); }
                // A troca fecha os menus; sem onde trabalhar junto, este espera a conversa chegar à máquina nova.
                this.menu.set(Some(Menu::Machine));
                this.settle_menu(!shared && this.shown_key() != before, MACHINE_HOLD, cx);
            }))).into_any_element()
    }

    // ---- Pasta ----

    /// O menu de pasta: o caminho no palco e, embaixo, o seletor. Em janela baixa sai o palco, depois a lista encolhe e por fim o
    /// título sai; o aceite de par, de altura fixa, já começa sem os dois.
    pub(super) fn render_folder_menu(&mut self, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        if !self.motion.shows(Menu::Folder) { self.motion = MenuMotion::open(Menu::Folder); }
        let (levels, searching) = {
            let picker = self.picker.read(cx);
            if self.motion.astray(picker.dir()) { self.motion.stay(); }
            (picker.levels(self.motion.landing()), picker.global_search(cx))
        };
        self.motion.staged = !self.pair && !levels.is_empty() && fits(room, FOLDER_ROOM + FOLDER_LIST);
        let (staged, free) = (self.motion.staged, f32::from(room) - FOLDER_ROOM - 20.);
        let titled = staged || free >= 62. + FOLDER_LIST_MIN;
        let height = if staged { FOLDER_LIST } else { (free - if titled { 62. } else { 0. }).clamp(FOLDER_LIST_MIN, FOLDER_LIST) };
        let machine = self.shown_key();
        let stops: Vec<Stop> = std::iter::once(Stop { key: "machine".into(), path: None, icon: machine_look(self.machine_tag(&machine), &machine).0,
                name: if self.choice_of(&machine).is_some() { self.machine_title(&machine) } else { self.server_label() } })
            .chain(levels.into_iter().map(|level| Stop { key: level.path.clone(), path: Some(level.path), name: level.name,
                icon: if level.git { IconName::GitBranch } else { IconName::Folder } })).collect();
        let (depth, clock) = (stops.len(), self.motion.clock(cx));
        self.motion.follow("", String::new(), Page::Menu, clock);
        self.motion.walk(short_trail(stops), depth, searching, clock);
        let list = self.motion.list(clock);
        let picker = self.picker.update(cx, |picker, cx| picker.render_menu(list, height, !staged, cx));
        let body = pane().when(staged, |el| el.child(self.render_trail(clock, cx)))
            .when(titled, |el| el.child(heading(staged, tr_shared("new_chat_folder_title", &[]), tr_shared("new_chat_folder_body", &[]), None)))
            .when(!titled, |el| el.pt(px(12.))).child(picker);
        let live = self.menu.get() == Some(Menu::Folder);
        self.motion.sheet("new-chat-folder-menu", room, clock, live, body)
    }

    fn render_trail(&self, clock: Clock, cx: &mut Context<Self>) -> Stateful<Div> {
        let stops = self.motion.stops();
        let count = stops.len();
        // A última é a pasta aberta: não há para onde voltar.
        let seats: Vec<AnyElement> = stops.iter().enumerate().take(count.saturating_sub(1)).filter_map(|(index, stop)| {
            let path = stop.path.clone()?;
            let name = if stop.name.is_empty() { basename(&path).to_owned() } else { stop.name.clone() };
            let tip = path.clone();
            Some(pressable(stop_seat(index, count).id(SharedString::from(format!("new-chat-trail-{index}"))).role(Role::Button).aria_label(tr("create_open").replace("{nome}", &name)), self.creating)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .when(!self.creating, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                    this.motion.stay();
                    this.picker.update(cx, |picker, cx| picker.go_to(path.clone(), window, cx));
                }))).into_any_element())
        }).collect();
        trail(&self.motion, clock).id("new-chat-trail").role(Role::Group).aria_label(tr("create_path")).children(seats)
    }

    /// A pasta foi escolhida no menu: ele fica à vista só até o caminho chegar nela.
    pub(super) fn land_folder(&mut self, path: &str, changed: bool, cx: &mut Context<Self>) {
        let dir = self.picker.read(cx).dir().to_owned();
        self.motion.land(path, &dir);
        self.menu.set(Some(Menu::Folder));
        // "Usar" a pasta aberta não tem caminho a andar.
        self.settle_menu(changed, if path == dir { BARE_HOLD } else { FOLDER_HOLD }, cx);
    }

    // ---- Conta ----

    fn render_account_menu(&self, rows: Vec<AccountRow>, clock: Clock, cx: &mut Context<Self>) -> Div {
        let (query, now, provider) = (self.menu_filter(cx), chrono::Local::now().timestamp() as f64, self.account_provider());
        let brand = theme::provider(provider).0;
        let gauges: Vec<Gauge> = rows.iter().map(|row| {
            let badge = row.credential.as_deref().and_then(|id| self.account_badge(id));
            let pct = row.credential.as_deref().and_then(|id| self.quota_of(id)).and_then(|quota| quota.week(now)).map(|(pct, _)| pct as f32);
            Gauge { key: row.key.clone(), pct, warn: pct.is_some_and(|pct| f64::from(pct) > choices::QUOTA_WARN), mark: Mark {
                icon: badge.and_then(|badge| super::super::tags::account_icon(&badge.icon)), provider,
                color: badge.and_then(|badge| badge.color.as_deref()).and_then(theme::tag_color).unwrap_or(brand) } }
        }).collect();
        let staged = self.motion.staged;
        let note = self.reopen_config.is_none().then(|| self.render_account_note(cx)).flatten();
        let proxy = (self.reopen_config.is_none() && self.proxy_accounts().is_some()).then(|| self.proxy_note()).flatten();
        let searching = rows.len() > SEARCH_FROM;
        let cards: Vec<AnyElement> = rows.into_iter().zip(&gauges).enumerate().filter(|(_, (row, _))| wanted(&query, &row.label, &row.note))
            .map(|(order, (row, gauge))| self.render_account_card(row, gauge, order, clock, cx)).collect();
        pane().when(staged, |el| el.child(accounts(&self.motion, &gauges, clock)))
            .child(heading(staged, tr_shared("new_chat_account_title", &[]), tr_shared("new_chat_account_body", &[]), None))
            // A troca de conta por cota cheia, com a volta, dita onde a conta se escolhe.
            .children(note.map(|note| note.px(px(4.)).pb(px(8.))))
            .children(proxy.map(|note| alert("new-chat-proxy-error", note).mb(px(8.))))
            .when(searching, |el| el.child(self.menu_search()))
            .when(cards.is_empty(), |el| el.child(Self::menu_list("new-chat-account-list", Vec::new())))
            .children(cards)
    }

    fn render_account_card(&self, row: AccountRow, gauge: &Gauge, order: usize, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let AccountRow { key, id, label, note, aria, credential, disabled, pick } = row;
        let mark = self.motion.mark(&key, clock);
        let on = self.account_key() == key;
        // A etiqueta que a pessoa deu à conta; sem ela, o logo do agente já está no palco.
        let badge = credential.as_deref().and_then(|id| self.account_badge(id))
            .filter(|badge| badge.color.is_some() || super::super::tags::account_icon(&badge.icon).is_some());
        let bar = gauge.pct.map(|pct| div().flex_shrink_0().w(px(44.)).h(px(5.)).rounded_full().bg(theme::text().opacity(0.14)).overflow_hidden()
            .child(div().h_full().w(px(44. * (pct / 100.).clamp(0., 1.) * self.motion.filled(order, clock))).rounded_full().bg(usage_color(gauge.warn))));
        let usage = credential.as_deref().and_then(|credential| self.quota_line(format!("{id}-quota"), credential))
            .unwrap_or_else(|| tr_shared("new_chat_account_unread", &[]).into_any_element());
        card(mark.0).child(card_head(SharedString::from(id), aria, disabled)
            .role(Role::RadioButton).aria_toggled(if on { Toggled::True } else { Toggled::False })
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(div().flex().items_center().gap(px(6.))
                    .children(badge.map(|badge| div().flex_shrink_0().child(account_mark(Some(badge), gauge.mark.provider, 14.))))
                    .child(card_title(label))
                    .when(!note.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(theme::muted()).child(note))))
                .child(div().flex().items_center().gap(px(9.)).text_size(px(12.5)).text_color(theme::muted()).children(bar).child(div().flex_1().min_w_0().child(usage))))
            .child(radio(mark))
            .when(!disabled, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                if this.creating { return; }
                let before = this.account_key();
                pick(this, window, cx);
                this.settle_menu(this.account_key() != before, ACCOUNT_HOLD, cx);
            })))).into_any_element()
    }

    // ---- Onde o agente trabalha ----

    /// O palco, os três lugares e a entrada do Git da pasta. Serve também à tarefa agendada, sem o nome da branch e sem o Git.
    fn render_place(&self, clock: Clock, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Sem a leitura das branches, o Git da pasta (com o erro dele) continua alcançável.
        let Some(Some(checkout)) = self.checkout.ok() else { return self.render_git_head(cx).into_iter().map(|git| div().pt(px(8.)).child(git).into_any_element()).collect() };
        let staged = self.motion.staged;
        let chosen = self.place_key();
        let body = |key: &str| tr_shared(match key { HERE => "new_chat_where_here_body", NEW => "new_chat_where_copy_body", _ => "new_chat_where_existing_body" }, &[]);
        let name = |key: &str| if key == NEW { tr_shared("new_chat_where_node_copy", &[]) } else { basename(key).to_owned() };
        let agent = self.provider;
        let mut parts: Vec<AnyElement> = Vec::new();
        if staged { parts.push(places(&self.motion, agent, name, clock).into_any_element()); }
        parts.push(heading(staged, tr_shared("worktree_menu_titulo", &[]), body(&chosen), self.motion.crossing(clock).map(|(key, t)| (body(key), t))).into_any_element());
        parts.push(self.render_here_card(checkout, chosen == HERE, clock, cx));
        parts.push(self.render_new_card(checkout, chosen == NEW, clock, cx));
        parts.push(self.render_existing_card(clock, cx));
        parts.extend(self.occupied_notice().map(IntoElement::into_any_element));
        if !self.scheduled && self.git_label().is_some() {
            parts.push(pressable(div().id("new-chat-git-open").role(Role::Button).aria_label(tr_shared("new_chat_where_git", &[])), self.creating)
                .h(px(34.)).mb(px(-4.)).flex_shrink_0().rounded(px(9.)).flex().items_center().justify_center().gap(px(7.))
                .text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
                .child(chrome::small_icon(IconName::GitBranch, 15., theme::muted())).child(tr_shared("new_chat_where_git", &[]))
                .when(!self.creating, |el| el.on_click(cx.listener(|this, _, window, cx| {
                    this.page = Page::Git;
                    this.open_page_search(tr("git_branch_search"), window, cx);
                }))).into_any_element());
        }
        parts.extend(self.git_warning().map(|text| worktree_warning(text).id("new-chat-git-warning").debug_selector(|| "new-chat-git-warning".into()).role(Role::Alert)
            .flex_shrink_0().pt(px(8.)).px(px(8.)).text_center().into_any_element()));
        parts
    }

    fn render_here_card(&self, checkout: &Checkout, on: bool, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let current = checkout.current.clone().unwrap_or_else(|| tr("create_checkout_current"));
        let changed = self.git_changes().filter(|n| *n > 0).map(|n| counted(n as usize, "new_chat_where_changed_one", "new_chat_where_changed"));
        let mark = self.motion.mark(HERE, clock);
        let aria = [Some(tr_shared("worktree_menu_pasta", &[])), Some(current.clone()), changed.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        card(mark.0).child(card_head("new-chat-branch-main", aria, self.creating)
            .role(Role::RadioButton).aria_toggled(if on { Toggled::True } else { Toggled::False })
            .child(tile(IconName::Folder, theme::accent_text()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(card_title(tr_shared("worktree_menu_pasta", &[])))
                .child(div().flex().items_center().text_size(px(12.5)).line_height(px(17.)).text_color(theme::muted()).child(div().truncate().child(current))
                    .children(changed.map(|text| div().flex_shrink_0().flex().child(div().px(px(4.)).child("·")).child(div().text_color(theme::warning_text()).child(text))))))
            .child(radio(mark))
            .when(!self.creating, |el| el.on_click(cx.listener(|this, _, _, cx| {
                if this.creating { return; }
                let before = this.place_key();
                (this.new_branch, this.existing) = (false, None);
                this.branch.clear();
                this.settle_menu(this.place_key() != before, PLACE_HOLD, cx);
            })))).into_any_element()
    }

    /// "Numa cópia nova": marcada, abre embaixo de qual branch ela começa e o nome da branch dela. O menu fica aberto.
    fn render_new_card(&self, checkout: &Checkout, on: bool, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let title = if self.scheduled { tr_shared("scheduled_worktree", &[]) } else { tr("where_new") };
        let mark = self.motion.mark(NEW, clock);
        card(mark.0).child(card_head("new-chat-branch-new", title.clone(), self.creating)
                .role(Role::RadioButton).aria_toggled(if on { Toggled::True } else { Toggled::False })
                .child(tile(IconName::Copy, theme::success()))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(card_title(title))
                    .child(div().truncate().text_size(px(12.5)).line_height(px(17.)).text_color(theme::muted()).child(tr_shared("new_chat_where_copy_hint", &[]))))
                .child(radio(mark))
                .when(!self.creating, |el| el.on_click(cx.listener(|this, _, _, cx| {
                    if this.creating || this.new_branch || !this.branch.is_empty() { return; }
                    this.existing = None;
                    this.motion.stay();
                    // O campo guarda o que foi digitado antes de trocar de opção: vale de novo a mesma regra.
                    let typed = this.new_branch_name.read(cx).value().trim().to_owned();
                    this.apply_typed_branch(typed);
                    cx.notify();
                }))))
            .when(on, |el| el.child(self.render_new_fields(checkout, mark.0, cx)))
            .into_any_element()
    }

    /// De onde a cópia nova parte e a branch dela, com os avisos; a pasta onde vai nascer fica na dica.
    fn render_new_fields(&self, checkout: &Checkout, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.chosen_base();
        let left_out = commits_left_out(checkout, &chosen).filter(|_| self.new_branch)
            .map(|(branch, ahead)| tr_shared("worktree_menu_commits_left_out", &[("branch", branch), ("n", &ahead.to_string())]));
        let typed = self.new_branch_name.read(cx).value().trim().to_string();
        // Branch que já existe (escrita no nome): a worktree abre nela; a base não vale para ela.
        let notice = if !self.branch.is_empty() {
            let remote = checkout.remotes.contains(&self.branch).then(|| tr_shared("worktree_nova_so_remoto", &[]));
            Some(tr_shared("worktree_menu_ja_existe", &[("branch", &self.branch)]) + &remote.map(|r| format!(" ({r})")).unwrap_or_default())
        } else {
            let wanted = self.wanted_branch(cx);
            if wanted.is_empty() { None }
            else if checkout.current.as_deref() == Some(wanted.as_str()) {
                Some(tr_shared("worktree_menu_ja_aberta", &[("branch", &wanted), ("pasta", self.picked.as_deref().map(basename).unwrap_or_default())]))
            } else {
                checkout.elsewhere.get(&wanted).map(|at| tr_shared("worktree_menu_ja_aberta", &[("branch", &wanted), ("pasta", basename(&at.path))]))
            }
        };
        let folder = checkout.worktree_parent.as_ref().map(|parent| {
            let sep = if parent.contains('\\') && !parent.contains('/') { '\\' } else { '/' };
            // O nome da pasta é o da branch passado pelo `sanitize`, como na abertura da sessão no servidor.
            let stem = if typed.is_empty() { tr_shared("worktree_menu_nome_sessao", &[]) }
                else { Some(sanitize(&typed)).filter(|s| !s.is_empty()).unwrap_or_else(|| "worktree".into()) };
            format!("{}: {}{sep}{stem}", tr_shared("worktree_menu_pasta_destino", &[]), parent.trim_end_matches(['/', '\\']))
        });
        let (label, shown_base) = (tr_shared("new_chat_where_base", &[]), self.base_shown());
        // Com uma branch que já existe no nome, não há de onde partir: a linha só diz qual é.
        let fixed = !self.new_branch || self.creating;
        let value = div().truncate().text_size(px(14.)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD).child(shown_base.clone());
        let base = div().id("new-chat-branch-base").role(Role::Button).aria_label(format!("{label}: {shown_base}"))
            .child(field(label, value, (!fixed).then_some(IconName::ChevronRight)));
        let base = if fixed { base } else {
            pressable(base.rounded(px(11.)), false).on_click(cx.listener(|this, _, window, cx| {
                (this.page, this.base_scroll) = (Page::Base, VirtualListScrollHandle::new());
                this.open_page_search(tr("git_branch_search"), window, cx);
            }))
        };
        let named = (!self.scheduled).then(|| div().border_t_1().border_color(theme::border()).child(field(tr_shared("new_chat_where_name", &[]),
            Input::new(&self.new_branch_name).appearance(false).h(px(22.)).px(px(0.)).text_size(px(14.)).aria_label(tr_shared("new_chat_where_name", &[])).disabled(self.creating),
            Some(IconName::Pencil))));
        let warnings = [left_out, notice.filter(|_| !self.scheduled), (self.scheduled && checkout.dirty).then(|| tr("create_checkout_dirty"))];
        div().id("new-chat-new-fields").relative().mx(px(11.)).mb(px(11.)).opacity(shown)
            .when_some(folder, |el, folder| el.tooltip(move |window, cx| Tooltip::new(folder.clone()).build(window, cx)))
            .child(div().rounded(px(12.)).bg(theme::page_backdrop().opacity(0.5)).child(base).children(named))
            .children(warnings.into_iter().flatten().map(|text| worktree_warning(text).pt(px(7.)).px(px(2.))))
            .into_any_element()
    }

    fn render_existing_card(&self, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.existing.as_deref().filter(|_| !self.new_branch);
        let summary = match self.worktrees.ok() {
            _ if self.worktrees.loading => tr("create_checkout_loading"),
            None => self.worktrees.value.as_ref().and_then(|v| v.as_ref().err()).cloned().unwrap_or_default(),
            Some(_) if chosen.is_some() => chosen.map(basename).unwrap_or_default().to_owned(),
            Some(list) if list.is_empty() => tr_shared("worktree_menu_nenhuma", &[]),
            Some(list) => {
                let total = counted(list.len(), "new_chat_where_copies_one", "new_chat_where_copies");
                match list.iter().filter(|w| !w.sessions.is_empty()).count() {
                    0 => total,
                    busy => format!("{total}, {}", tr_shared("worktree_menu_n_em_uso", &[("n", &busy.to_string())])),
                }
            }
        };
        let title = tr("where_existing");
        let on = chosen.map_or(0., |path| self.motion.mark(path, clock).0);
        card(on).child(card_head("new-chat-branch-existing", format!("{title}, {summary}"), self.creating).role(Role::Button)
            .child(tile(IconName::Layers, theme::muted()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(card_title(title))
                .when(!summary.is_empty(), |el| el.child(div().truncate().text_size(px(12.5)).line_height(px(17.)).text_color(theme::muted()).child(summary))))
            .when(chosen.is_some(), |el| el.child(chrome::small_icon(IconName::Check, 16., theme::accent_text())))
            .child(chrome::small_icon(IconName::ChevronRight, 17., theme::muted()))
            .when(!self.creating, |el| el.on_click(cx.listener(|this, _, window, cx| {
                if this.creating { return; }
                this.page = Page::Existing;
                this.open_page_search(tr("ctl_search"), window, cx);
            })))).into_any_element()
    }

    // ---- Páginas internas ----

    /// A busca de uma página interna: vazia, com a dica dela e o foco. Quem entra numa página não quer mais que o menu se feche.
    fn open_page_search(&mut self, hint: String, window: &mut Window, cx: &mut Context<Self>) {
        self.motion.stay();
        self.menu_query.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// De volta ao começo do menu: o campo da busca some, e o foco fica no menu.
    fn leave_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Menu;
        self.menu_query.update(cx, |input, cx| input.set_value("", window, cx));
        let focus = self.menu_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// O alto de uma página interna: a volta ao menu, com o título.
    pub(super) fn page_head(id: &'static str, title: String, cx: &mut Context<Self>) -> Stateful<Div> {
        pressable(div().id(id).role(Role::Button).aria_label(format!("{}: {title}", tr("costs_back"))), false)
            .flex_shrink_0().mt(px(8.)).mb(px(8.)).ml(px(-4.)).h(px(30.)).pr(px(8.)).rounded(px(8.)).flex().items_center().gap(px(4.))
            .child(chrome::small_icon(IconName::ChevronLeft, 20., theme::accent_text()))
            .child(div().flex_1().min_w_0().truncate().text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).child(title))
            .on_click(cx.listener(|this, _, window, cx| this.leave_page(window, cx)))
    }

    fn page_search(&self, label: String) -> Div {
        div().flex_shrink_0().child(Input::new(&self.menu_query).h(px(38.)).rounded(px(10.)).text_size(px(14.)).aria_label(label)
            .prefix(chrome::small_icon(IconName::Search, 16., theme::muted())))
    }

    /// "Começar de qual branch?": a busca fica parada no alto e só a lista rola.
    fn render_base_page(&self, room: Pixels, cx: &mut Context<Self>) -> Div {
        let Some(Some(checkout)) = self.checkout.ok() else { return pane() };
        let query = self.menu_filter(cx);
        let (suggested, rest) = branch_choices(checkout, &query);
        let mut rows: Vec<BaseRow> = Vec::new();
        if !suggested.is_empty() { rows.push(BaseRow::Title(tr_shared("new_chat_base_suggested", &[]))); }
        rows.extend(suggested.into_iter().map(BaseRow::Branch));
        if !rest.is_empty() {
            rows.push(BaseRow::Title(if query.is_empty() { tr_shared("new_chat_base_all", &[]) } else { counted(rest.len(), "new_chat_base_found_one", "new_chat_base_found") }));
        }
        rows.extend(rest.into_iter().map(BaseRow::Branch));
        let page = pane().child(Self::page_head("new-chat-base-back", tr_shared("new_chat_base_title", &[]), cx)).child(self.page_search(tr("git_branch_search")));
        if rows.is_empty() {
            return page.child(div().id("new-chat-base-none").role(Role::Status).py(px(24.)).text_center().text_size(px(13.)).text_color(theme::muted()).child(tr("git_no_branch")));
        }
        let heights: Vec<f32> = rows.iter().map(|row| if matches!(row, BaseRow::Title(_)) { BASE_TITLE } else { BASE_ROW }).collect();
        let height = px(heights.iter().sum::<f32>()).min((room - px(112.)).min(px(390.)).max(px(120.)));
        let sizes = Rc::new(heights.into_iter().map(|height| gpui_kit::size(px(0.), px(height))).collect::<Vec<_>>());
        let chosen = self.chosen_base();
        let list = v_virtual_list(cx.entity(), "new-chat-base-list", sizes, move |this: &mut Self, range, _, cx| {
            rows[range].iter().map(|row| match row {
                BaseRow::Title(text) => div().w_full().h(px(BASE_TITLE)).px(px(6.)).pb(px(5.)).flex().items_end().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::muted()).child(text.clone()).into_any_element(),
                BaseRow::Branch(choice) => this.render_base_row(choice, choice.name == chosen, &query, cx),
            }).collect::<Vec<_>>()
        }).track_scroll(&self.base_scroll);
        page.child(div().w_full().h(height).flex_shrink_0().child(list))
    }

    fn render_base_row(&self, choice: &BranchChoice, on: bool, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let about = match (choice.kind, &choice.elsewhere) {
            (BranchKind::Main, _) => Some(tr_shared(if self.fetched_now() { "new_chat_base_main_fresh" } else { "new_chat_base_main" }, &[])),
            (BranchKind::Current, _) => Some(tr_shared("new_chat_base_current", &[])),
            (_, Some(path)) => Some(tr_shared("new_chat_base_elsewhere", &[("pasta", basename(path))])),
            (BranchKind::Remote, None) => Some(tr_shared("new_chat_base_remote", &[])),
            (BranchKind::Local, None) => None,
        };
        let behind = (choice.behind > 0).then(|| tr("folder_git_behind").replace("{n}", &choice.behind.to_string()));
        let icon = match choice.kind { BranchKind::Main => IconName::ShieldCheck, BranchKind::Current => IconName::Folder, BranchKind::Remote => IconName::Cloud, BranchKind::Local => IconName::GitBranch };
        let aria = [Some(choice.label.clone()), about.clone(), behind.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let mark = found_in(&choice.label, query).map(|range| (range, HighlightStyle { background_color: Some(theme::accent().opacity(0.3)), ..Default::default() }));
        let name = choice.name.clone();
        pressable(div().id(SharedString::from(format!("new-chat-base-{}", choice.name))).role(Role::RadioButton).aria_label(aria)
                .aria_toggled(if on { Toggled::True } else { Toggled::False }).when(on, |el| el.bg(theme::accent().opacity(0.15))), false)
            .w_full().h(px(BASE_ROW)).px(px(10.)).rounded(px(13.)).flex().items_center().gap(px(12.))
            .child(div().size(px(30.)).flex_shrink_0().rounded(px(10.)).bg(theme::text().opacity(0.08)).flex().items_center().justify_center()
                .child(chrome::small_icon(icon, 17., theme::body_text())))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).child(StyledText::new(choice.label.clone()).with_highlights(mark)))
                .children(about.map(|about| div().truncate().text_size(px(12.5)).line_height(px(16.)).text_color(theme::muted()).child(about))))
            .children(behind.map(|behind| div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(behind)))
            .when(on, |el| el.child(chrome::small_icon(IconName::Check, 18., theme::accent_text())))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.base = name.clone();
                this.leave_page(window, cx);
            }))
            .into_any_element()
    }

    /// As worktrees que já existem: as em uso primeiro e as de subagente agrupadas no fim.
    fn render_existing_page(&self, cx: &mut Context<Self>) -> Div {
        use super::super::worktrees::{age_days, is_agent, stale_days, title};
        let query = self.menu_filter(cx);
        let now = super::super::side::now_seconds();
        let row = |w: &super::super::worktrees::WorktreeStatus, cx: &mut Context<Self>| {
            let on = !self.new_branch && self.existing.as_deref() == Some(w.path.as_str());
            let stale = stale_days(w, now);
            let hint = match (w.sessions.first(), stale, age_days(w, now)) {
                (Some(name), _, _) => tr_shared("worktree_menu_em_uso", &[("nome", name)]),
                (None, Some(d), _) => tr_shared("worktree_parada_dias", &[("n", &d.to_string())]),
                (None, None, Some(d)) if d > 0 => tr_shared("worktree_dias_atras", &[("n", &d.to_string())]),
                _ => String::new(),
            };
            let color = if !w.sessions.is_empty() { theme::accent() } else if stale.is_some() { theme::warning_text() } else { theme::faint() };
            let (path, busy) = (w.path.clone(), !w.sessions.is_empty());
            popup::row(SharedString::from(format!("new-chat-worktree-{}", w.path)), on).accessibility_label(title(w)).disabled(self.creating)
                .child(div().w_full().flex().items_center().gap_2()
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(title(w)))
                    .when(!hint.is_empty(), |el| el.child(div().flex_shrink_0().max_w(px(170.)).truncate().text_xs().text_color(theme::muted()).child(hint)))
                    .when(on, |el| el.child(chrome::small_icon(IconName::Check, 16., theme::accent()))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.creating { return; }
                    let before = this.place_key();
                    (this.new_branch, this.existing, this.page) = (false, Some(path.clone()), Page::Menu);
                    this.branch.clear();
                    // Ocupada, o menu fica aberto para o aviso de que outra sessão já trabalha nela.
                    if busy { this.leave_page(window, cx); } else { this.settle_menu(this.place_key() != before, PLACE_HOLD, cx); }
                }))
                .into_any_element()
        };
        let body = match (&self.worktrees.value, self.worktrees.ok()) {
            _ if self.worktrees.loading => popup::skeleton("new-chat-worktrees", 2).into_any_element(),
            (Some(Err(error)), _) => Self::menu_failure("new-chat-worktrees-error", error.clone(),
                |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| this.load_folder_worktrees(cx), cx),
            (_, Some(list)) => {
                let found: Vec<_> = list.iter().filter(|w| wanted(&query, &title(w), w.branch.as_deref().unwrap_or(""))).collect();
                let (agents, mut mine): (Vec<_>, Vec<_>) = found.into_iter().partition(|w| is_agent(w));
                mine.sort_by_key(|w| w.sessions.is_empty());
                let mut rows: Vec<AnyElement> = mine.into_iter().map(|w| row(w, cx)).collect();
                // Com busca, as de subagente que casam aparecem soltas: a busca acha qualquer uma.
                if !query.is_empty() { rows.extend(agents.into_iter().map(|w| row(w, cx))); }
                else if !agents.is_empty() {
                    rows.push(popup::row("new-chat-worktree-agents", false).accessibility_label(tr_shared("worktree_subagentes", &[]))
                        .child(div().w_full().flex().items_center().gap_2()
                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(theme::muted()).child(tr_shared("worktree_subagentes", &[])))
                            .child(div().text_xs().text_color(theme::muted()).child(agents.len().to_string()))
                            .child(chrome::small_icon(if self.agents_open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint())))
                        .on_click(cx.listener(|this, _, _, cx| { this.agents_open = !this.agents_open; cx.notify(); }))
                        .into_any_element());
                    if self.agents_open { rows.extend(agents.into_iter().map(|w| row(w, cx))); }
                }
                Self::menu_list("new-chat-worktree-list", rows)
            }
            _ => div().into_any_element(),
        };
        pane().child(Self::page_head("new-chat-existing-back", tr_shared("worktree_menu_existentes", &[]), cx))
            .child(self.page_search(tr("ctl_search"))).child(div().pt(px(8.)).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::found_in;

    #[test]
    fn the_found_part_of_a_branch_ignores_case() {
        assert_eq!(found_in("fix/Voice-phone", "voice"), Some(4..9));
        assert_eq!(found_in("main", "voice"), None);
        assert_eq!(found_in("main", ""), None);
    }
}
