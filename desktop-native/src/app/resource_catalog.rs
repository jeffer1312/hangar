//! Catálogo de recursos distribuídos pela versão do servidor selecionado.
use super::*;
use super::device::Remote;
use super::settings::fold;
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

pub(crate) fn resource_row(
    name: String, description: String, catalog: usize, load: Option<usize>, inactive_reason: Option<&str>,
) -> Div {
    let status = inactive_reason.map(|reason| match reason {
        "orchestration_disabled" => tr("catalog_orchestration_disabled"),
        "whatsapp_not_installed" => tr("catalog_whatsapp_not_installed"),
        _ => tr("catalog_inactive"),
    });
    let color = if status.is_some() { theme::muted() } else { theme::text() };
    div().flex().gap_3().items_start().w_full()
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_sm().text_color(color).font_weight(FontWeight::SEMIBOLD).child(name))
                .when_some(status, |row, label| row.child(super::vault::chip(label, theme::muted(), theme::inset()))))
            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(description)))
        .child(div().w(px(85.)).text_right().text_sm().text_color(color).child(format!("≈ {catalog}")))
        .child(div().w(px(87.)).text_right().text_sm().text_color(theme::muted())
            .child(load.map_or_else(|| tr("catalog_varies"), |n| format!("+{n}"))))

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

    pub(super) fn render_resource_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut page = div().w_full().flex().flex_col().gap_3()
            .child(self.page_top("settings_page_resource_catalog", tr("catalog_intro")));
        if self.api.is_none() { return page.child(tr("settings_offline")).into_any_element(); }
        let refresh = Button::new("catalog-refresh").outline().small().label(tr("catalog_refresh"))
            .on_click(cx.listener(|this, _, _, cx| this.load_resource_catalog(cx)));
        if self.resource_catalog.data.loading { return page.child(tr("loading")).into_any_element(); }
        let data = match &self.resource_catalog.data.value {
            Some(Ok(data)) => data,
            Some(Err(error)) => return page.child(error.clone()).child(refresh).into_any_element(),
            None => return page.into_any_element(),
        };
        let is_tools = self.resource_catalog.tools;
        let mut tabs = div().flex().gap_2();
        for (id, tools, label, n) in [("catalog-skills", false, tr("catalog_skills"), data.skills.len()),
            ("catalog-tools", true, tr("catalog_mcp"), data.tools.len())] {
            tabs = tabs.child(Button::new(id).small().selected(is_tools == tools).label(format!("{label} ({n})"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some((input, _)) = &this.resource_catalog.filter {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    this.resource_catalog.tools = tools;
                    this.resource_catalog.expanded = None;
                    cx.notify();
                })));
        }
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
        page = page.child(tabs).child(tr_shared(total_key, &[("n", &total)]))
            .child(div().flex().gap_2().child(Input::new(input).small().flex_1())
                .child(Button::new("catalog-sort").outline().small().label(if self.resource_catalog.alphabetical { tr("catalog_alpha") } else { tr("catalog_weight") })
                    .on_click(cx.listener(|this, _, _, cx| { this.resource_catalog.alphabetical ^= true; cx.notify(); }))));
        if rows.is_empty() { page = page.child(tr("catalog_empty")); }
        page = page.child(div().px_2().flex().gap_3().text_xs().text_color(theme::muted())
            .child(div().flex_1().child(if is_tools { tr("catalog_mcp") } else { tr("catalog_skills") }))
            .child(div().w(px(85.)).text_right().child(tr("catalog_listed")))
            .child(div().w(px(87.)).text_right().child(if is_tools { tr("catalog_per_call") } else { tr("catalog_used") })));
        for (index, (item, short)) in rows.into_iter().enumerate() {
            let expanded = self.resource_catalog.expanded.as_ref() == Some(&item.name);
            let name = item.name.clone();
            let row = resource_row(name.clone(), short, item.catalog, item.load, item.inactive_reason.as_deref());
            page = page.child(div().id(("catalog-item", index)).px_2().py_2().border_t_1().border_color(theme::border()).cursor_pointer().child(row)
                .on_click(cx.listener(move |this, _, _, cx| { this.resource_catalog.expanded = (!expanded).then(|| name.clone()); cx.notify(); })));
            if expanded {
                let details = item.details.as_deref().unwrap_or(&item.description).to_owned();
                if item.load.is_some() {
                    page = page.child(super::settings::markdown_block(format!("catalog-details-{}", item.name), details));
                } else {
                    page = page.child(div().px_2().text_sm().whitespace_normal().child(details));
                }
            }
        }
        page.child(div().flex().child(refresh)).child(Button::new("catalog-method").small().outline().label(tr("catalog_method"))
            .on_click(cx.listener(|this, _, _, cx| { this.resource_catalog.method ^= true; cx.notify(); })))
            .when(self.resource_catalog.method, |p| p.child(div().max_w(px(super::settings::READING_WIDTH)).text_sm().whitespace_normal().child(tr("catalog_explanation"))))
            .into_any_element()
    }
}
