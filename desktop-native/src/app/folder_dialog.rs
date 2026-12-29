//! O seletor de pasta da nova sessão num diálogo próprio, lendo a máquina de `api`: escolheu a pasta, o diálogo fecha e quem
//! o abriu decide o que fazer com ela.
use super::*;
use super::folder_picker::{FolderPicker, FolderPickerEvent, PickerReply, PickerSend};
use super::machines::enter_to_focused;
use std::rc::Rc;

struct FolderDialog {
    picker: Entity<FolderPicker>,
    machine: String,
    hint: String,
    _subscriptions: [Subscription; 2],
}

impl Render for FolderDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = (window.viewport_size().height - px(220.)).clamp(px(320.), px(560.));
        div().h(height).flex().flex_col().gap(px(14.))
            .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(self.hint.clone()))
            .child(self.picker.update(cx, |picker, cx| picker.render_dialog(&self.machine, cx)))
    }
}

/// O que o diálogo diz: o título, a frase acima do seletor e o nome da máquina que ele lê.
pub(super) struct FolderAsk { pub(super) title: String, pub(super) hint: String, pub(super) machine: String }

impl Hangar {
    /// `picked` recebe o caminho na máquina de `api`; o servidor pode ter mudado com o diálogo aberto, e quem o abriu confere.
    pub(super) fn open_folder_dialog(&mut self, api: Api, ask: FolderAsk, window: &mut Window, cx: &mut Context<Self>,
        picked: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static) {
        let (tx, rx) = async_channel::unbounded::<PickerReply>();
        let send: PickerSend = {
            let runtime = self.runtime.clone();
            Rc::new(move |read| {
                let tx = tx.clone();
                runtime.spawn(async move { let _ = tx.send(read.await).await; });
            })
        };
        // O seletor do sistema lista as pastas deste computador: só serve quando a pasta é dele.
        let computer = api.is_loopback();
        let (runtime, owner) = (self.runtime.clone(), cx.entity().downgrade());
        let FolderAsk { title, hint, machine } = ask;
        let view = cx.new(|cx| {
            let picker = cx.new(|cx| {
                let mut picker = FolderPicker::new(api, runtime, send, window, cx);
                (picker.computer, picker.use_root, picker.remember_roots, picker.submit_on_enter) = (computer, true, false, false);
                picker.load(cx);
                picker
            });
            cx.spawn(async move |this: WeakEntity<FolderDialog>, cx| {
                while let Ok(reply) = rx.recv().await {
                    if this.update(cx, |this, cx| this.picker.update(cx, |picker, cx| picker.receive(reply, cx))).is_err() { break; }
                }
            }).detach();
            let subscriptions = [
                cx.observe(&picker, |_, _, cx| cx.notify()),
                cx.subscribe_in(&picker, window, move |_, _, event: &FolderPickerEvent, window, cx| {
                    let FolderPickerEvent::Picked(path) = event else { return };
                    window.close_dialog(cx);
                    let _ = owner.update(cx, |this, cx| picked(this, path.clone(), window, cx));
                }),
            ];
            FolderDialog { picker, machine, hint, _subscriptions: subscriptions }
        });
        let picker = view.read(cx).picker.clone();
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(title.clone()).w(px(560.)).max_w_full().on_ok(enter_to_focused).child(view.clone()));
        picker.update(cx, |picker, cx| picker.focus_search(window, cx));
    }
}
