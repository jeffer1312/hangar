//! A aparência do Assistente neste aparelho: a leitura da máquina dona, a gravação de cada toque, os desenhos e a última
//! conhecida, guardada em disco para quando a dona está fora do ar.
use super::model::{Change, Known, known_at};
use super::super::*;
use super::{Board, Talk, Undo};
use crate::media::MediaState;
use hangar_api::assistant::LOOK_API;
use hangar_assistant_look::{ImageName, Look, Patch, READY_CHARACTERS, View as LookView};
use std::sync::atomic::{AtomicU64, Ordering};

/// Lado maior dos desenhos e do fundo na memória: o que a tela mostra deles, com folga para a de alta densidade.
pub(super) const CHARACTER_SIZE: (u32, u32) = (860, 860);
const BACKGROUND_SIZE: (u32, u32) = (2560, 1600);

/// A última aparência lida, com a máquina de onde veio e o nível de API dela, que diz as peças que ela serve.
#[derive(Clone, Debug, PartialEq, serde::Serialize, Deserialize)]
pub(super) struct Remembered { pub key: String, pub view: LookView, #[serde(default)] pub api: Option<u32> }

fn folder() -> Option<PathBuf> { Some(appearance::dir()?.join("assistant-look")) }

/// O desenho de um personagem pronto na API (`characters/robot`); o orbe é desenhado pelo app.
pub(super) fn ready_picture(id: &str) -> Option<String> { (id != READY_CHARACTERS[0]).then(|| format!("characters/{id}")) }

/// O desenho do personagem em uso.
pub(super) fn character_picture(look: &Look) -> Option<String> {
    match look.character.image() { Some(own) => Some(own_picture(&own)), None => ready_picture(look.character.as_str()) }
}

pub(super) fn background_picture(look: &Look) -> Option<String> { look.background.as_ref().map(own_picture) }

pub(super) fn own_picture(name: &ImageName) -> String { format!("images/{}", name.as_str()) }

/// As imagens da pessoa que `look` usa e as dos personagens dela, que a folha mostra.
fn own_pictures(look: &Look, view: Option<&LookView>) -> HashSet<String> {
    let characters = view.into_iter().flat_map(|view| &view.own_characters).map(own_picture);
    [character_picture(look), background_picture(look)].into_iter().flatten().chain(characters).filter(|key| key.starts_with("images/")).collect()
}

/// O arquivo da cópia de um desenho. A chave só tem nome de personagem pronto, igual em toda máquina, ou de imagem já validado, que
/// duas donas podem repetir. O `-` só separa a dona da imagem: dentro dela, duas donas dariam o mesmo arquivo.
fn copy_name(key: &str, owner: &str) -> String {
    let Some(image) = key.strip_prefix("images/") else { return key.replace('/', "-") };
    let owner: String = owner.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
    format!("images-{owner}-{image}")
}

/// Tira do disco as imagens fora de `used`. `current`: a limpeza que atrasou apagaria a de uma aparência mais nova.
fn sweep(folder: &std::path::Path, used: &HashSet<String>, current: impl Fn() -> bool) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if !current() { return; }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("images-") && !used.contains(&name) { let _ = std::fs::remove_file(entry.path()); }
    }
}

/// Busca o desenho na dona e guarda uma cópia em `copy`; sem ela, vale a cópia da última vez.
async fn fetch(api: Option<Api>, key: String, copy: Option<PathBuf>, (w, h): (u32, u32)) -> Result<Arc<RenderImage>, Failure> {
    let path: Vec<&str> = ["assistant", "look"].into_iter().chain(key.split('/')).collect();
    let fetched = match &api { Some(api) => api.server_bytes(&path, 30).await, None => Err(Failure::local("network_error")) };
    tokio::task::spawn_blocking(move || {
        let bytes = match (fetched, copy) {
            (Ok(bytes), Some(copy)) => {
                let written = copy.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&copy, &bytes));
                if let Err(error) = written { crate::log_line(&format!("assistant: look picture not kept: {error}")); }
                bytes
            }
            (Ok(bytes), None) => bytes,
            (Err(error), copy) => copy.and_then(|copy| std::fs::read(copy).ok()).ok_or(error)?,
        };
        media::decode(&bytes, w, h, None).ok_or_else(|| Failure::local("invalid_response"))
    }).await.unwrap_or_else(|_| Err(Failure::local("invalid_response")))
}

/// Devolve a memória de vídeo depois da troca: até lá o personagem de antes ainda é pintado, sumindo.
pub(super) fn release(images: Vec<Arc<RenderImage>>, cx: &mut App) {
    if images.is_empty() { return; }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(motion::CHARACTER_GROW.total()).await;
        cx.update(|cx| for image in images { cx.drop_image(image, None); });
    }).detach();
}

impl Board {
    /// A aparência lida nesta execução; antes dela, ou sem a dona, a última conhecida.
    pub(super) fn known_view(&self, owner: Option<&str>) -> Option<&LookView> {
        self.view.as_ref().or_else(|| self.remembered.as_ref().filter(|kept| owner.is_none_or(|owner| owner == kept.key)).map(|kept| &kept.view))
    }

    /// Nada ainda para mostrar da aparência da dona: nem lida, nem guardada, nem com a leitura falha.
    pub(super) fn look_loading(&self, owner: Option<&str>) -> bool { self.known_view(owner).is_none() && self.read_error.is_none() }

    /// A aparência de que um toque parte. Com a leitura por chegar, nenhuma: a daqui pode ser de antes da última troca em outro aparelho.
    fn read_look(&self) -> Option<Look> { self.view.as_ref().filter(|_| !self.reading).map(|view| view.look.clone()) }

    /// Ninguém pediu ainda a aparência da dona de agora.
    pub(in crate::app) fn unread(&self) -> bool { self.view.is_none() && !self.reading && self.read_error.is_none() }

    /// A leitura falhou. Com a aparência na tela, a que ninguém pediu não avisa: o motivo volta, para o diário.
    fn read_failed(&mut self, owner: &str, reason: String) -> Option<String> {
        // O toque que esperava a leitura também é pedido; o que já falhou ao gravar tem o aviso dele.
        let asked = std::mem::take(&mut self.asked) || (self.save_error.is_none() && self.queue.waiting());
        if !asked && self.known_view(Some(owner)).is_some() { return Some(reason); }
        self.read_error = Some(reason);
        None
    }

    /// A próxima gravação. Sem a aparência lida, ou com uma leitura a caminho, nenhuma: é sobre a que chegar que a mudança vale.
    fn next_patch(&mut self) -> Option<Patch> {
        if self.reading { return None; }
        self.queue.next(self.view.as_ref()?)
    }

    /// O envio do quadro chegou: o balão passa a mostrar o que vier depois de `message`.
    pub(in crate::app) fn follow(&mut self, message: Option<String>) { self.talk = self.talk.take().and(message).map(|id| Talk::Sent { id, seen: None }); }

    /// Tira os desenhos que `keep` não quer, e a memória de vídeo deles.
    fn keep_pictures(&mut self, keep: impl Fn(&str, &MediaState) -> bool, cx: &mut App) {
        let gone: Vec<MediaState> = self.pictures.extract_if(|key, picture| !keep(key, picture)).map(|(_, picture)| picture).collect();
        release(gone.into_iter().filter_map(|picture| match picture { MediaState::Image(image) => Some(image), _ => None }).collect(), cx);
    }

    /// A imagem da pessoa que saiu de uso não fica na memória; os personagens prontos e, com a folha Aparência aberta, os dela ficam.
    fn drop_unused(&mut self, look: &Look, cx: &mut App) {
        let used = own_pictures(look, self.view.as_ref().filter(|_| self.sheet));
        self.keep_pictures(|key, _| !key.starts_with("images/") || used.contains(key), cx);
    }

    /// Guarda o desenho que chegou. O que a limpeza tirou da lista no meio da busca não volta, a menos que esteja em uso de novo.
    fn picture_arrived(&mut self, key: String, picture: MediaState, look: &Look, cx: &mut App) {
        let wanted = self.pictures.contains_key(&key) || own_pictures(look, None).contains(&key);
        let gone = if wanted { self.pictures.insert(key, picture) } else { Some(picture) };
        if let Some(MediaState::Image(image)) = gone { release(vec![image], cx); }
    }

    /// Outra dona: a aparência, a conversa pelo balão e o que se ia gravar eram da anterior.
    pub(in crate::app) fn reset(&mut self, cx: &mut App) {
        (self.view, self.read_error, self.save_error, self.seen_rev, self.talk) = (None, None, None, None, None);
        self.leaving = None;
        (self.reread, self.reading, self.asked, self.sheet) = (false, false, false, false);
        if let Some((creator, _)) = self.creator.take() { creator.update(cx, |creator, cx| creator.close(cx)); }
        self.made = None;
        self.erase.reset();
        self.queue.clear();
        self.undo.clear();
        self.read_seq += 1;
        self.kept.reset();
        self.agenda.reset();
        // Os personagens prontos são os mesmos em toda máquina; o que não abriu na anterior é pedido à nova.
        self.keep_pictures(|key, picture| key.starts_with("characters/") && !matches!(picture, MediaState::Failed(_)), cx);
    }
}

impl Hangar {
    /// A dona já tem as rotas da aparência. Sem elas, a página é a conversa de sempre.
    pub(in crate::app) fn assistant_supports_look(&self) -> bool {
        self.assistant_owner().and_then(|m| m.api_level).is_some_and(|level| level >= LOOK_API)
    }

    /// O que a tela mostra: a aparência lida com o que ainda não foi gravado por cima.
    pub(super) fn board_look(&self) -> Look {
        let board = &self.assistant.board;
        let mut look = board.known_view(self.assistant.owner.as_deref()).map(|view| view.look.clone()).unwrap_or_default();
        board.queue.over(&mut look);
        look
    }

    /// As peças que aparecem com a dona de agora ou, sem resposta dela, com a da última aparência guardada.
    pub(super) fn board_known(&self) -> Known {
        known_at(self.assistant_owner().and_then(|m| m.api_level).or_else(|| self.assistant.board.remembered.as_ref()?.api))
    }

    /// Ao abrir a página e ao achar a dona: tudo o que o quadro mostra, com a gaveta aberta ou não.
    pub(in crate::app) fn load_board(&mut self, cx: &mut Context<Self>) {
        self.recall_look(cx);
        self.load_look_pictures(cx);
        if !self.assistant_supports_look() { return; }
        self.reload_look(cx);
        self.load_kept_presentations(cx);
        self.assistant.board.agenda.ask_again();
        self.reload_inbox(true, cx);
    }

    /// Lê do disco a última aparência conhecida, uma vez por execução: é ela que diz qual era a dona quando esta não responde.
    pub(in crate::app) fn recall_look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.assistant.board.recalled, true) { return; }
        let Some(folder) = folder() else { return };
        let read = cx.background_executor().spawn(async move { appearance::read_json::<Remembered>(&folder.join("view.json")) });
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                match found {
                    Ok(Some(kept)) if this.assistant.board.remembered.is_none() => this.assistant.board.remembered = Some(kept),
                    Ok(_) => {}
                    Err(error) => crate::log_line(&format!("assistant: last look not read: {error}")),
                }
                this.forget_moved_look();
                if this.board_away().is_some() { this.assistant.beta = true; }
                if this.assistant.open { this.load_look_pictures(cx); }
                cx.notify();
            });
        }).detach();
    }

    /// A máquina lembrada respondeu e o Assistente não roda mais nela: quando ela cair, não é mais a dona.
    pub(in crate::app) fn forget_moved_look(&mut self) {
        let moved = self.assistant.board.remembered.as_ref().is_some_and(|kept| self.assistant.machines.iter()
            .any(|m| m.key == kept.key && m.status.ready().is_some_and(|status| !status.settings.active())));
        if !moved { return; }
        self.assistant.board.remembered = None;
        if let Some(Err(error)) = folder().map(|folder| std::fs::remove_file(folder.join("view.json"))) && error.kind() != std::io::ErrorKind::NotFound {
            crate::log_line(&format!("assistant: last look not forgotten: {error}"));
        }
    }

    /// O evento da lista disse que a aparência mudou, daqui ou de outro lugar.
    pub(in crate::app) fn look_moved(&mut self, rev: Option<&String>, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        if rev.is_none() || board.seen_rev.as_ref() == rev { return; }
        let first = board.seen_rev.is_none();
        board.seen_rev = rev.cloned();
        // Fechada, a próxima abertura lê; o primeiro evento chega junto da leitura da abertura.
        if self.assistant.open && !(first && self.assistant.board.reading) { self.reload_look(cx); }
    }

    pub(super) fn reload_look(&mut self, cx: &mut Context<Self>) {
        if !self.assistant_supports_look() { return; }
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let board = &mut self.assistant.board;
        // A resposta da gravação em curso é mais nova que esta leitura: lê de novo quando ela acabar.
        if board.queue.sending() { board.reread = true; return; }
        board.read_seq += 1;
        board.reading = true;
        let seq = board.read_seq;
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "look"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, cx| {
            if this.assistant.owner.as_deref() != Some(owner.as_str()) || this.assistant.board.read_seq != seq { return; }
            this.assistant.board.reading = false;
            match result.and_then(|value| read_body("look", value)) {
                Ok(view) => {
                    this.assistant.board.asked = false;
                    this.take_look(view, cx);
                }
                Err(error) => if let Some(reason) = this.assistant.board.read_failed(&owner, Self::assistant_failure(&error)) {
                    crate::log_line(&format!("assistant: look not refreshed: {reason}"));
                },
            }
        });
    }

    pub(super) fn take_look(&mut self, view: LookView, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        // O que falhou já não vale: o aviso da falha sai junto.
        if board.queue.settle(&view) { board.save_error = None; }
        if let Some(made) = &mut board.made { made.arrived(&view); }
        if board.view.as_ref().is_some_and(|old| old.look.character != view.look.character) { board.forget_erase_failure(); }
        (board.view, board.read_error) = (Some(view), None);
        board.settle_undo();
        self.remember_look(cx);
        self.drop_unused_images(cx);
        self.load_look_pictures(cx);
        self.refresh_personality(cx);
        // A mudança recusada espera o "Tentar de novo"; a que esperava a leitura vai agora.
        if self.assistant.board.save_error.is_none() { self.send_look(cx); }
    }

    /// Cada toque já vale na tela e entra na fila de gravação.
    pub(super) fn change_look(&mut self, change: Change, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        let seen = board.read_look();
        if matches!(change, Change::Character(_)) { board.forget_erase_failure(); }
        board.queue.push(change, seen);
        board.save_error = None;
        self.load_look_pictures(cx);
        self.send_look(cx);
        cx.notify();
    }

    fn send_look(&mut self, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let board = &mut self.assistant.board;
        // A leitura que chegar manda o que esperava.
        if (board.view.is_none() || board.queue.stale()) && !board.reading { return self.reload_look(cx); }
        let Some(patch) = board.next_patch() else { return };
        let seq = board.read_seq;
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PATCH, &["assistant", "look"], Some(json!(patch)), TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                // A dona pode ter trocado e voltado: a fila já é outra.
                if this.assistant.owner.as_deref() != Some(owner.as_str()) || this.assistant.board.read_seq != seq { return; }
                match result.and_then(|value| read_body("look", value)) {
                    Ok(view) => {
                        this.assistant.board.queue.saved(&view);
                        this.take_look(view, cx);
                        let board = &mut this.assistant.board;
                        if !board.queue.sending() && std::mem::take(&mut board.reread) { this.reload_look(cx); }
                    }
                    Err(error) => {
                        let board = &mut this.assistant.board;
                        let changed = error.code.as_deref() == Some("look_changed");
                        if !(changed && board.queue.overtaken()) {
                            // Sem status não houve recusa: a resposta se perdeu ou não se leu.
                            if error.uncertain || error.status.is_none() { board.queue.lost(); } else { board.queue.refused(); }
                            board.save_error = Some(Self::assistant_failure(&error));
                        }
                        // O arquivo quebrado ou trocado por outro: a releitura traz a linha do erro e o que vale agora. A que esperava a
                        // gravação acabar também sai.
                        if std::mem::take(&mut board.reread) || changed || error.code.as_deref() == Some("look_invalid") { this.reload_look(cx); }
                    }
                }
            });
    }

    /// "Tentar de novo" da leitura ou da gravação: relê, e o que ficou por gravar vai em seguida.
    pub(super) fn retry_look(&mut self, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        (board.save_error, board.read_error, board.asked) = (None, None, true);
        board.pictures.retain(|_, picture| !matches!(picture, MediaState::Failed(_)));
        self.load_look_pictures(cx);
        self.reload_look(cx);
        cx.notify();
    }

    /// "Usar o último que funcionou": o servidor troca o arquivo quebrado pelo último bom.
    pub(super) fn restore_look(&mut self, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let board = &mut self.assistant.board;
        let Some(rev) = board.view.as_ref().map(|view| view.rev.clone()).filter(|_| !board.restoring) else { return };
        board.restoring = true;
        // O que não entrou era sobre o arquivo quebrado.
        board.queue.clear();
        board.save_error = None;
        let send = async move { api.server_send(reqwest::Method::POST, &["assistant", "look", "restore"], Some(json!({ "rev": rev })), TIMEOUT).await };
        run_no_window(&self.runtime, send, cx, move |this: &mut Self, result, cx| {
            this.assistant.board.restoring = false;
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            match result.and_then(|value| read_body("look", value)) {
                Ok(view) => this.take_look(view, cx),
                Err(error) => {
                    let changed = error.code.as_deref() == Some("look_changed");
                    this.assistant.board.save_error = Some(Self::assistant_failure(&error));
                    if changed { this.reload_look(cx); }
                }
            }
        });
        cx.notify();
    }

    /// "Desfazer" da resposta que mudou a aparência. A dona recusa quando algo mudou depois dela.
    pub(in crate::app) fn undo_look(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let undo = &mut self.assistant.board.undo;
        match undo.get(&id) {
            Some(Undo::Sending | Undo::Done) => return,
            // Ainda não se sabe se o primeiro entrou: pedir de novo o recusaria à toa.
            Some(Undo::Lost(_)) => {
                self.assistant.board.asked = true;
                self.reload_look(cx);
                return cx.notify();
            }
            _ => {}
        }
        undo.insert(id.clone(), Undo::Sending);
        let body = json!({ "id": id });
        let send = async move { api.server_send(reqwest::Method::POST, &["assistant", "look", "undo"], Some(body), TIMEOUT).await };
        run_no_window(&self.runtime, send, cx, move |this: &mut Self, result, cx| {
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            match result.and_then(|value| read_body("look", value)) {
                Ok(view) => {
                    this.assistant.board.undo.insert(id, Undo::Done);
                    this.take_look(view, cx);
                }
                Err(error) => {
                    let uncertain = error.uncertain || error.status.is_none();
                    let reason = if error.code.as_deref() == Some("look_changed") { tr_shared("assistant_look_err_undo_missing", &[]) } else { Self::assistant_failure(&error) };
                    this.assistant.board.undo.insert(id, if uncertain { Undo::Lost(reason) } else { Undo::Refused(reason) });
                    this.reload_look(cx);
                }
            }
        });
        cx.notify();
    }

    /// "Voltar ao padrão": personagem, cor, fundo, peças e a personalidade direta; o texto próprio continua guardado.
    pub(super) fn reset_look(&mut self, cx: &mut Context<Self>) { self.change_look(Change::Default, cx); }

    /// Guarda a aparência lida, para a tela sem a dona. Sai do disco o desenho que ninguém usa mais.
    fn remember_look(&mut self, cx: &mut Context<Self>) {
        static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        static GENERATION: AtomicU64 = AtomicU64::new(0);
        let Some(key) = self.assistant.owner.clone() else { return };
        let (Some(folder), Some(view)) = (folder(), self.assistant.board.view.clone()) else { return };
        let used: HashSet<String> = own_pictures(&view.look, Some(&view)).iter().map(|picture| copy_name(picture, &key)).collect();
        let kept = Remembered { key, view, api: self.assistant_owner().and_then(|m| m.api_level) };
        if self.assistant.board.remembered.as_ref() == Some(&kept) { return; }
        self.assistant.board.remembered = Some(kept.clone());
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        cx.background_executor().spawn(async move {
            if let Err(error) = appearance::save_json(Some(folder.join("view.json")), generation, &WRITTEN, &kept) {
                return crate::log_line(&format!("assistant: last look not kept: {error}"));
            }
            sweep(&folder, &used, || GENERATION.load(Ordering::Relaxed) == generation);
        }).detach();
    }

    fn drop_unused_images(&mut self, cx: &mut Context<Self>) {
        let look = self.board_look();
        self.assistant.board.drop_unused(&look, cx);
    }

    /// Fecha a folha Aparência; `false`: já estava fechada. Ela sai pintando os personagens da pessoa, que são soltos depois.
    pub(in crate::app) fn close_look_sheet(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.assistant.board.sheet) { return false; }
        self.assistant.board.leaving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::BOARD_SHEET.total()).await;
            let _ = this.update(cx, |this, cx| if !this.assistant.board.sheet { this.drop_unused_images(cx); });
        }));
        true
    }

    /// Busca o que a tela usa e ainda não tem; com a folha aberta, todos os personagens.
    pub(in crate::app) fn load_look_pictures(&mut self, cx: &mut Context<Self>) {
        let look = self.board_look();
        let background = background_picture(&look);
        let mut wanted: Vec<String> = [character_picture(&look), background.clone()].into_iter().flatten().collect();
        if self.assistant.board.sheet {
            wanted.extend(READY_CHARACTERS.into_iter().filter_map(ready_picture));
            wanted.extend(self.assistant.board.view.iter().flat_map(|view| &view.own_characters).map(own_picture));
        }
        // Sem a dona, as imagens são as da última conhecida.
        let home = self.assistant.owner.clone().or_else(|| self.assistant.board.remembered.as_ref().map(|kept| kept.key.clone())).unwrap_or_default();
        for key in wanted {
            if self.assistant.board.pictures.contains_key(&key) { continue; }
            self.assistant.board.pictures.insert(key.clone(), MediaState::Loading);
            let owner = self.assistant.owner.clone();
            let (api, size) = (self.assistant_api(), if background.as_ref() == Some(&key) { BACKGROUND_SIZE } else { CHARACTER_SIZE });
            let copy = folder().map(|folder| folder.join(copy_name(&key, &home)));
            run_no_window(&self.runtime, fetch(api, key.clone(), copy, size), cx, move |this: &mut Self, result, cx| {
                // A imagem é da dona de quando se pediu: a de mesmo nome na de agora já foi pedida a ela.
                if key.starts_with("images/") && this.assistant.owner != owner { return; }
                let picture = result.map_or_else(|error| {
                    crate::log_line(&format!("assistant: look picture {key} not loaded: {}", error.detail));
                    MediaState::Failed(Self::assistant_failure(&error))
                }, MediaState::Image);
                let look = this.board_look();
                this.assistant.board.picture_arrived(key, picture, &look, cx);
            });
        }
    }
}

pub(super) fn read_body<T: serde::de::DeserializeOwned>(what: &str, value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|error| {
        crate::log_line(&format!("assistant: {what} unreadable: {error}"));
        Failure::local("invalid_response")
    })
}

#[cfg(test)]
mod tests {
    use super::super::model::Change;
    use super::{Board, LookView, MediaState, Remembered, background_picture, character_picture, copy_name, own_pictures, ready_picture, sweep};
    use hangar_assistant_look::{Accent, Character, ImageName, Look};

    fn view(rev: &str) -> LookView {
        LookView { look: Look::default(), rev: rev.into(), error: None, characters: Vec::new(), images: Vec::new(), own_characters: Vec::new(), undo: None }
    }

    #[test]
    fn a_tap_while_the_look_is_read_again_waits_for_it() {
        let mut board = Board::default();
        board.queue.push(Change::Accent(Accent::parse("#ff7a59").expect("cor válida")), None);
        assert!(board.next_patch().is_none(), "antes da primeira leitura nada sai");
        board.view = Some(view("r1"));
        assert_eq!(board.next_patch().map(|patch| patch.rev).as_deref(), Some("r1"));
        // Outro aparelho gravou antes: relê, e o toque no meio só entra na fila.
        assert!(board.queue.overtaken());
        board.reading = true;
        board.queue.push(Change::Character(Character::parse("owl").expect("pronto")), None);
        assert!(board.next_patch().is_none());
        (board.reading, board.view) = (false, Some(view("r2")));
        let patch = board.next_patch().expect("as duas mudanças, sobre a leitura nova");
        assert_eq!((patch.rev.as_str(), patch.accent.is_some(), patch.character.is_some()), ("r2", true, true));
    }

    #[test]
    fn a_tap_over_an_old_copy_of_the_look_does_not_start_from_it() {
        let mut board = Board { remembered: Some(Remembered { key: "casa".into(), view: view("r0"), api: None }), ..Board::default() };
        assert!(board.read_look().is_none(), "só a cópia guardada em disco");
        board.view = Some(view("r1"));
        assert!(board.read_look().is_some());
        board.reading = true;
        assert!(board.read_look().is_none(), "a leitura a caminho pode trazer outra");
    }

    #[test]
    fn each_character_points_to_its_own_drawing() {
        assert_eq!(ready_picture("orb"), None, "o orbe é desenhado pelo app");
        let mut look = Look { character: Character::parse("owl").expect("pronto"), ..Look::default() };
        assert_eq!(character_picture(&look).as_deref(), Some("characters/owl"));
        let image = ImageName::parse("gato.png").expect("nome válido");
        (look.character, look.background) = (Character::own(&image), Some(image));
        assert_eq!(character_picture(&look).as_deref(), Some("images/gato.png"));
        assert_eq!(background_picture(&look).as_deref(), Some("images/gato.png"));
    }

    #[test]
    fn the_characters_of_the_person_stay_while_the_sheet_shows_them() {
        let image = |name: &str| ImageName::parse(name).expect("nome válido");
        let look = Look { character: Character::own(&image("gato.png")), background: Some(image("cidade.png")), ..Look::default() };
        let kept = LookView { own_characters: vec![image("gato.png"), image("cachorro.png")], ..view("r1") };
        let keys = |list: &[&str]| list.iter().map(|name| format!("images/{name}")).collect::<std::collections::HashSet<_>>();
        assert_eq!(own_pictures(&look, Some(&kept)), keys(&["gato.png", "cachorro.png", "cidade.png"]));
        assert_eq!(own_pictures(&look, None), keys(&["gato.png", "cidade.png"]), "fechada, só o que está em uso");
        assert!(own_pictures(&Look::default(), None).is_empty(), "o pronto não é da pessoa");
    }

    #[::gpui::test]
    fn closing_the_sheet_lets_go_of_the_pictures_only_it_showed(cx: &mut gpui::TestAppContext) {
        let image = |name: &str| ImageName::parse(name).expect("nome válido");
        let look = Look { character: Character::own(&image("gato.png")), ..Look::default() };
        let mut board = Board { view: Some(LookView { own_characters: vec![image("gato.png"), image("cachorro.png")], ..view("r1") }), sheet: true, ..Board::default() };
        for key in ["images/gato.png", "images/cachorro.png", "images/antigo.png", "characters/owl"] { board.pictures.insert(key.into(), MediaState::Loading); }
        let left = |board: &Board| { let mut keys: Vec<String> = board.pictures.keys().cloned().collect(); keys.sort(); keys };
        cx.update(|cx| board.drop_unused(&look, cx));
        assert_eq!(left(&board), ["characters/owl", "images/cachorro.png", "images/gato.png"], "aberta, ela ainda os pinta");
        board.sheet = false;
        cx.update(|cx| board.drop_unused(&look, cx));
        assert_eq!(left(&board), ["characters/owl", "images/gato.png"]);
    }

    #[::gpui::test]
    fn a_picture_that_arrives_after_the_cleanup_stays_out(cx: &mut gpui::TestAppContext) {
        let look = Look { character: Character::own(&ImageName::parse("gato.png").expect("nome válido")), ..Look::default() };
        let mut board = Board::default();
        board.pictures.insert("characters/owl".into(), MediaState::Loading);
        for key in ["images/cachorro.png", "images/gato.png", "characters/owl"] {
            cx.update(|cx| board.picture_arrived(key.into(), MediaState::Failed("não abriu".into()), &look, cx));
        }
        assert!(!board.pictures.contains_key("images/cachorro.png"), "a folha fechou antes de ele chegar");
        for key in ["images/gato.png", "characters/owl"] { assert!(matches!(board.pictures.get(key), Some(MediaState::Failed(_))), "{key}"); }
    }

    #[test]
    fn two_machines_do_not_share_the_copy_of_a_picture_with_the_same_name() {
        let (casa, vps) = (copy_name("images/foto.png", "http://casa:8765"), copy_name("images/foto.png", "http://vps:8765"));
        assert_eq!(casa, "images-http___casa_8765-foto.png");
        assert_ne!(casa, vps);
        assert_ne!(copy_name("images/b-foto.png", "http://a"), copy_name("images/foto.png", "http://a-b"), "o traço da dona não se confunde com o da imagem");
        assert_eq!(copy_name("characters/owl", "http://casa:8765"), copy_name("characters/owl", "http://vps:8765"), "o pronto é o mesmo em todas");
    }

    #[test]
    fn a_late_cleanup_leaves_the_pictures_of_the_newer_look() {
        let dir = tempfile::tempdir().expect("pasta temporária");
        for name in ["images-a.png", "images-b.png", "characters-owl", "view.json"] { std::fs::write(dir.path().join(name), b"x").expect("arquivo de teste"); }
        let left = || { let mut names: Vec<String> = std::fs::read_dir(dir.path()).expect("pasta").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); names.sort(); names };
        let used = std::collections::HashSet::from(["images-a.png".to_owned()]);
        sweep(dir.path(), &used, || false);
        assert_eq!(left().len(), 4, "outra aparência já foi guardada");
        sweep(dir.path(), &used, || true);
        assert_eq!(left(), ["characters-owl", "images-a.png", "view.json"]);
    }

    #[test]
    fn the_sheet_waits_only_while_there_is_no_look_to_show() {
        let mut board = Board::default();
        assert!(board.look_loading(Some("casa")));
        board.remembered = Some(Remembered { key: "casa".into(), view: view("r0"), api: None });
        assert!(!board.look_loading(Some("casa")), "a guardada já aparece");
        assert!(board.look_loading(Some("vps")), "a de outra máquina não serve");
        board.read_error = Some("sem resposta".into());
        assert!(!board.look_loading(Some("vps")), "a falha tem o aviso dela");
    }

    #[test]
    fn a_failed_reading_is_told_only_when_asked_or_with_nothing_to_show() {
        let failed = || "sem resposta".to_owned();
        let mut board = Board::default();
        assert_eq!(board.read_failed("casa", failed()), None);
        assert_eq!(board.read_error.take(), Some(failed()), "a primeira, sem nada na tela");
        (board.view, board.save_error) = (Some(view("r1")), Some("não gravou".into()));
        board.queue.push(Change::Accent(Accent::parse("#ff7a59").expect("cor válida")), None);
        assert_eq!(board.read_failed("casa", failed()), Some(failed()), "a automática vai ao diário");
        assert_eq!((board.read_error.as_deref(), board.save_error.as_deref()), (None, Some("não gravou")));
        board.save_error = None;
        assert_eq!(board.read_failed("casa", failed()), None);
        assert_eq!(board.read_error.take(), Some(failed()), "um toque esperava por ela");
        board.queue.clear();
        board.asked = true;
        assert_eq!(board.read_failed("casa", failed()), None);
        assert_eq!(board.read_error.take(), Some(failed()), "a pessoa pediu");
        assert_eq!(board.read_failed("casa", failed()), Some(failed()), "o pedido valeu por uma leitura");
    }
}
