//! O que vai junto com o pedido: os anexos, que sobem pela mesma rota dos do Assistente, e o projeto, escolhido no seletor de
//! pasta da nova sessão.
use super::*;
use crate::api::Api;
use crate::app::dictation::{bench_key, voice_request};
use crate::app::folder_picker::{FolderPicker, FolderPickerEvent, PickerReply, PickerSend};
use crate::app::machines::enter_to_focused;
use crate::app::read_file;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct AttachUi {
    /// Quantos ainda sobem: o envio espera por eles.
    pub(super) uploading: usize,
    /// Os que não entraram, com o motivo.
    pub(super) errors: Vec<String>,
}

/// Quantos anexos ainda cabem.
fn room(attached: usize, uploading: usize) -> usize { MAX_FILES.saturating_sub(attached + uploading) }

async fn upload(api: Api, path: PathBuf) -> Result<FileRef, String> {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let read = tokio::task::spawn_blocking({ let name = name.clone(); move || read_file(&path, &name) }).await;
    let bytes = read.unwrap_or_else(|_| Err(tr("attach_read_failed").replace("{name}", &name)))?;
    let saved = api.assistant_upload(&name, bytes, |_, _| {}).await
        .map_err(|error| fill("bench_request_upload_failed", &[("name", &name), ("error", &Hangar::fetch_failure(&error))]))?;
    Ok(FileRef { file: saved.path, name })
}

/// O seletor de pasta da nova sessão, lendo a máquina em que a bancada roda.
struct ProjectDialog {
    picker: Entity<FolderPicker>,
    machine: String,
    _subscriptions: [Subscription; 2],
}

impl ProjectDialog {
    fn new(api: Api, machine: String, runtime: Arc<Runtime>, owner: WeakEntity<Hangar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded::<PickerReply>();
        let send: PickerSend = {
            let runtime = runtime.clone();
            Rc::new(move |read| {
                let tx = tx.clone();
                runtime.spawn(async move { let _ = tx.send(read.await).await; });
            })
        };
        // O seletor do sistema lista as pastas deste computador: só serve quando a bancada roda nele.
        let computer = api.is_loopback();
        let opened = api.identity();
        let picker = cx.new(|cx| {
            let mut picker = FolderPicker::new(api, runtime, send, window, cx);
            (picker.computer, picker.use_root, picker.remember_roots, picker.submit_on_enter) = (computer, true, false, false);
            picker.load(cx);
            picker
        });
        cx.spawn(async move |this, cx| {
            while let Ok(reply) = rx.recv().await {
                if this.update(cx, |this, cx| this.picker.update(cx, |picker, cx| picker.receive(reply, cx))).is_err() { break; }
            }
        }).detach();
        let subscriptions = [
            cx.observe(&picker, |_, _, cx| cx.notify()),
            cx.subscribe_in(&picker, window, move |_, _, event: &FolderPickerEvent, window, cx| {
                let FolderPickerEvent::Picked(path) = event else { return };
                window.close_dialog(cx);
                let _ = owner.update(cx, |this, cx| {
                    // O caminho é da máquina que abriu o seletor.
                    if this.api.as_ref().is_none_or(|api| api.identity() != opened) { return; }
                    let path = path.clone();
                    this.edit_bench_request(move |choice| choice.project = Some(path), cx);
                    cx.notify();
                });
            }),
        ];
        Self { picker, machine, _subscriptions: subscriptions }
    }
}

impl Render for ProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = (window.viewport_size().height - px(220.)).clamp(px(320.), px(560.));
        let machine = self.machine.clone();
        div().h(height).flex().flex_col().gap(px(14.))
            .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_request_project_hint")))
            .child(self.picker.update(cx, |picker, cx| picker.render_dialog(&machine, cx)))
    }
}

impl Hangar {
    pub(super) fn pick_request_files(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        let connection = self.connection;
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) if this.connection == connection => this.attach_request_files(paths, cx),
                Ok(Ok(_)) => {}
                _ => {
                    this.settings_ui.bench.duel.request.files.errors = vec![tr("picker_failed")];
                    cx.notify();
                }
            });
        }).detach();
    }

    /// Sobe cada arquivo por si: o que falha aparece com o nome, e os outros entram.
    pub(super) fn attach_request_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let bench = &mut self.settings_ui.bench;
        if bench.duel.request.start.loading { return; }
        let attached = bench.new_run.current_request(bench.overview.ok()).files.len();
        let files = &mut bench.duel.request.files;
        let room = room(attached, files.uploading);
        files.errors.clear();
        if paths.len() > room { files.errors.push(fill("bench_request_files_limit", &[("max", &MAX_FILES.to_string())])); }
        let connection = self.connection;
        for path in paths.into_iter().take(room) {
            files.uploading += 1;
            let api = api.clone();
            run_no_window(&self.runtime, async move { Ok(upload(api, path).await) }, cx, move |this: &mut Self, result: Result<Result<FileRef, String>, Failure>, cx| {
                // O arquivo subiu para o servidor de antes.
                if this.connection != connection { return; }
                let files = &mut this.settings_ui.bench.duel.request.files;
                files.uploading = files.uploading.saturating_sub(1);
                match result.unwrap_or_else(|error| Err(Hangar::fetch_failure(&error))) {
                    Ok(file) => this.edit_bench_request(move |choice| choice.files.push(file), cx),
                    Err(error) => files.errors.push(error),
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    /// As falas que não viraram texto sobem como anexos, com o pedido de transcrevê-las no texto, e o Enviar segue. A que não
    /// sobe continua na linha dela.
    pub(super) fn attach_request_voices(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let key = bench_key();
        let voices = self.dictation.take_sendable(&key);
        let bench = &mut self.settings_ui.bench;
        let attached = bench.new_run.current_request(bench.overview.ok()).files.len();
        let files = &mut bench.duel.request.files;
        files.errors.clear();
        if voices.len() > room(attached, files.uploading) {
            files.errors.push(fill("bench_request_files_limit", &[("max", &MAX_FILES.to_string())]));
            for voice in voices { self.dictation.hold(key.clone(), voice); }
            return cx.notify();
        }
        let connection = self.connection;
        for voice in voices {
            files.uploading += 1;
            let (api, bytes) = (api.clone(), voice.bytes());
            let name = "ditado.wav".to_owned();
            run_no_window(&self.runtime, async move { Ok(api.assistant_upload(&name, bytes, |_, _| {}).await.map(|saved| FileRef { file: saved.path, name })) }, cx,
                move |this: &mut Self, result: Result<Result<FileRef, Failure>, Failure>, cx| {
                    if this.connection != connection { return this.dictation.hold(bench_key(), voice.clone()); }
                    let files = &mut this.settings_ui.bench.duel.request.files;
                    files.uploading = files.uploading.saturating_sub(1);
                    match result.and_then(|sent| sent) {
                        Ok(file) => {
                            let request = voice_request(voice.seconds());
                            this.edit_bench_request(move |choice| {
                                choice.files.push(file);
                                choice.text = format!("{} {request}", choice.text.trim_end()).trim_start().to_owned();
                            }, cx);
                            voice.forget();
                        }
                        Err(error) => {
                            files.errors.push(fill("bench_request_upload_failed", &[("name", "ditado.wav"), ("error", &Hangar::fetch_failure(&error))]));
                            this.dictation.hold(bench_key(), voice.clone());
                        }
                    }
                    let files = &this.settings_ui.bench.duel.request.files;
                    if files.uploading == 0 && files.errors.is_empty() { this.send_bench_request(cx); }
                    cx.notify();
                });
        }
        cx.notify();
    }

    pub(super) fn open_request_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let (machine, runtime, owner) = (self.server_scope_context(cx).label, self.runtime.clone(), cx.entity().downgrade());
        let view = cx.new(|cx| ProjectDialog::new(api, machine, runtime, owner, window, cx));
        let picker = view.read(cx).picker.clone();
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(tr("bench_request_project_title")).w(px(560.)).max_w_full()
            .on_ok(enter_to_focused).child(view.clone()));
        picker.update(cx, |picker, cx| picker.focus_search(window, cx));
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{read_file, room};

    #[test]
    fn at_most_ten_files_counting_the_ones_still_uploading() {
        assert_eq!((room(0, 0), room(7, 2), room(8, 2), room(12, 0)), (10, 1, 0, 0));
    }

    /// Pasta e arquivo que sumiu não sobem, e o aviso diz qual foi.
    #[test]
    fn what_cannot_be_read_is_named() {
        crate::i18n::english_in_this_thread(false);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nota.txt");
        std::fs::write(&file, b"oi").unwrap();
        assert_eq!(read_file(&file, "nota.txt"), Ok(b"oi".to_vec()));
        assert!(read_file(dir.path(), "pasta").unwrap_err().contains("pasta"));
        assert!(read_file(&dir.path().join("sumiu.png"), "sumiu.png").unwrap_err().contains("sumiu.png"));
    }
}
