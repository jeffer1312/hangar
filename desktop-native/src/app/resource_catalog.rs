//! Catálogo de recursos distribuídos pela versão do servidor selecionado.
use super::*;
use super::device::Remote;
use super::settings::{PageHeader, SettingsPage, fold, segments, settings_alert_banner, settings_box, settings_table_head, settings_table_row, settings_toolbar, table_number};
use serde::Deserialize;

#[derive(Deserialize)]
struct Resource {
    name: String,
    description: String,
    details: Option<String>,
    catalog: usize,
    load: Option<usize>,
    inactive_reason: Option<String>,
}

#[derive(Deserialize)]
struct Catalog { skills: Vec<Resource>, tools: Vec<Resource> }

#[derive(Default)]
pub(super) struct CatalogPage {
    data: Remote<Catalog>,
    tools: bool,
    alphabetical: bool,
    expanded: Option<String>,
    filter: Option<(Entity<InputState>, Subscription)>,
    method: bool,
}

/// Nome e descrição à esquerda; o peso no catálogo e o custo ao usar, em colunas de número.
const COLUMNS: [Option<f32>; 3] = [None, Some(88.), Some(88.)];

pub(crate) fn resource_row(
    name: String, description: String, catalog: usize, load: Option<usize>, inactive_reason: Option<&str>,
) -> Div {
    let status = inactive_reason.map(|reason| match reason {
        "orchestration_disabled" => tr("catalog_orchestration_disabled"),
        "whatsapp_not_installed" => tr("catalog_whatsapp_not_installed"),
        "connect_not_linked" => tr("catalog_connect_not_linked"),
        "no_peers_configured" => tr("catalog_no_peers_configured"),
        _ => tr("catalog_inactive"),
    });
    let color = if status.is_some() { theme::muted() } else { theme::text() };
    settings_table_row(&COLUMNS, [
        div().flex().flex_col().gap(px(2.))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_sm().text_color(color).font_weight(FontWeight::SEMIBOLD).child(name))
                .when_some(status, |row, label| row.child(super::vault::chip(label, theme::muted(), theme::inset()))))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(description)).into_any_element(),
        table_number(format!("≈ {catalog}")).text_color(color).into_any_element(),
        table_number(load.map_or_else(|| tr("catalog_varies"), |n| format!("+{n}"))).text_color(theme::muted()).into_any_element(),
    ]).items_start()
}

impl Hangar {
    pub(super) fn load_resource_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.resource_catalog.data.start();
        let (tx, connection) = (self.tx.clone(), self.connection);
        self.runtime.spawn(async move {
            let result = api.server_read(&["resource-catalog"], &[], 10).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::ResourceCatalog(seq, result) }).await;
        });
        cx.notify();
    }

    pub(super) fn receive_resource_catalog(&mut self, seq: u64, result: Result<Value, Failure>, cx: &mut Context<Self>) {
        let parsed = result.map_err(|e| Self::fetch_failure(&e))
            .and_then(|v| serde_json::from_value(v).map_err(|_| tr("invalid_response")));
        if self.resource_catalog.data.finish(seq, parsed) { cx.notify(); }
    }

    pub(super) fn render_resource_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let header: PageHeader = self.page_top("settings_page_resource_catalog", tr("catalog_intro"));
        let quiet = |text: String| div().text_sm().text_color(theme::muted()).child(text);
        if self.api.is_none() { return SettingsPage::new(header, quiet(tr("settings_offline"))); }
        let refresh = Button::new("catalog-refresh").outline().small().label(tr("catalog_refresh"))
            .on_click(cx.listener(|this, _, _, cx| this.load_resource_catalog(cx)));
        if self.resource_catalog.data.loading { return SettingsPage::new(header.action(refresh), quiet(tr("loading"))); }
        let data = match &self.resource_catalog.data.value {
            Some(Ok(data)) => data,
            Some(Err(error)) => return SettingsPage::new(header.action(refresh),
                settings_alert_banner(theme::Alert::Danger, error.clone()).id("catalog-error").role(Role::Alert)),
            None => return SettingsPage::new(header.action(refresh), div()),
        };
        let is_tools = self.resource_catalog.tools;
        let tabs = segments("catalog-tabs",
            &[format!("{} ({})", tr("catalog_skills"), data.skills.len()), format!("{} ({})", tr("catalog_mcp"), data.tools.len())],
            is_tools as usize, 2, false, String::new(),
            |this: &mut Hangar, n, window: &mut Window, cx| {
                if let Some((input, _)) = &this.resource_catalog.filter {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
                this.resource_catalog.tools = n == 1;
                this.resource_catalog.expanded = None;
                cx.notify();
            }, cx);
        let (input, _) = self.resource_catalog.filter.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("catalog_search")));
            let sub = cx.subscribe_in(&input, window, |_: &mut Hangar, _, _: &InputEvent, _, cx| cx.notify());
            (input, sub)
        });
        let query = fold(input.read(cx).value().trim());
        let items = if is_tools { &data.tools } else { &data.skills };
        let total_key = if items.iter().any(|i| i.inactive_reason.is_some()) {
            "native_catalog_available_total"
        } else {
            "native_catalog_total"
        };
        let total = items.iter().filter(|i| i.inactive_reason.is_none())
            .map(|i| i.catalog).sum::<usize>().to_string();
        let mut rows: Vec<_> = items.iter().map(|item| {
            let key = format!("resource_summary_{}", item.name.replace('-', "_"));
            let description = crate::i18n::tr_web(&key, &Default::default()).unwrap_or_else(|| item.description.clone());
            (item, description)
        }).filter(|(i, description)| query.is_empty() || fold(&i.name).contains(&query)
            || fold(description).contains(&query) || fold(&i.description).contains(&query)).collect();
        rows.sort_by(|a,b| if self.resource_catalog.alphabetical { a.0.name.cmp(&b.0.name) }
            else { b.0.catalog.cmp(&a.0.catalog).then(a.0.name.cmp(&b.0.name)) });
        // O total do catálogo é o número que a pessoa compara entre as abas: fica à vista, junto da busca.
        let total = div().px(px(10.)).py(px(5.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::inset())
            .text_size(px(12.)).text_color(theme::muted()).font_family(theme::MONO).child(tr_shared(total_key, &[("n", &total)]));
        let sort = Button::new("catalog-sort").outline().small()
            .label(if self.resource_catalog.alphabetical { tr("catalog_alpha") } else { tr("catalog_weight") })
            .on_click(cx.listener(|this, _, _, cx| { this.resource_catalog.alphabetical ^= true; cx.notify(); }));
        let bar = settings_toolbar(tabs, div().flex().flex_wrap().items_center().gap_2().child(total)
            .child(div().w(px(220.)).max_w_full().child(Input::new(input).small().prefix(chrome::small_icon(IconName::Search, 14., theme::faint()))))
            .child(sort));
        let header = header.action(refresh).toolbar(bar);
        let mut table = settings_box().child(settings_table_head(&[
            (if is_tools { tr("catalog_mcp") } else { tr("catalog_skills") }, COLUMNS[0]),
            (tr("catalog_listed"), COLUMNS[1]),
            (if is_tools { tr("catalog_per_call") } else { tr("catalog_used") }, COLUMNS[2]),
        ]));
        if rows.is_empty() { table = table.child(div().px(px(18.)).py(px(14.)).text_sm().text_color(theme::muted()).child(tr("catalog_empty"))); }
        for (index, (item, short)) in rows.into_iter().enumerate() {
            let expanded = self.resource_catalog.expanded.as_ref() == Some(&item.name);
            let name = item.name.clone();
            table = table.child(resource_row(name.clone(), short, item.catalog, item.load, item.inactive_reason.as_deref()).id(("catalog-item", index)).cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| { this.resource_catalog.expanded = (!expanded).then(|| name.clone()); cx.notify(); })));
            if expanded {
                let details = item.details.as_deref().unwrap_or(&item.description).to_owned();
                let details = if !is_tools {
                    super::settings::markdown_block(format!("catalog-details-{}", item.name), details).into_any_element()
                } else {
                    div().text_sm().whitespace_normal().child(details).into_any_element()
                };
                table = table.child(div().px(px(18.)).pb(px(14.)).child(details));
            }
        }
        let body = div().w_full().flex().flex_col().gap_3().child(table)
            .child(div().flex().child(Button::new("catalog-method").small().outline().label(tr("catalog_method"))
                .on_click(cx.listener(|this, _, _, cx| { this.resource_catalog.method ^= true; cx.notify(); }))))
            .when(self.resource_catalog.method, |p| p.child(div().max_w(px(super::settings::READING_WIDTH)).text_sm().text_color(theme::muted())
                .whitespace_normal().child(tr("catalog_explanation"))));
        SettingsPage::new(header, body)
    }
}
