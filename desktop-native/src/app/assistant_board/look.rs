//! A aparência do Assistente neste aparelho: a leitura da máquina dona, a gravação de cada toque, os desenhos e a última
//! conhecida, guardada em disco para quando a dona está fora do ar.
use super::model::{Queue, no_change};
use super::super::*;
use super::Board;
use hangar_api::assistant::LOOK_API;
use hangar_assistant_look::{Look, Patch, READY_CHARACTERS, View as LookView};
use std::sync::atomic::{AtomicU64, Ordering};

/// Lado maior dos desenhos e do fundo na memória: o personagem ocupa até 430 px e o fundo, a janela.
const CHARACTER_SIZE: (u32, u32) = (860, 860);
const BACKGROUND_SIZE: (u32, u32) = (2560, 1600);

/// A última aparência lida, com a máquina de onde veio.
#[derive(Clone, Debug, PartialEq, serde::Serialize, Deserialize)]
pub(super) struct Remembered { pub key: String, pub label: String, pub view: LookView }

pub(super) enum Picture { Loading, Ready(Arc<RenderImage>), Failed(String) }

fn folder() -> Option<PathBuf> { Some(appearance::dir()?.join("assistant-look")) }

/// O desenho de um personagem pronto na API (`characters/robot`); o orbe é desenhado pelo app.
pub(super) fn ready_picture(id: &str) -> Option<String> { (id != READY_CHARACTERS[0]).then(|| format!("characters/{id}")) }

/// O desenho do personagem em uso.
pub(super) fn character_picture(look: &Look) -> Option<String> {
    match look.character.image() { Some(own) => Some(format!("images/{}", own.as_str())), None => ready_picture(look.character.as_str()) }
}

pub(super) fn background_picture(look: &Look) -> Option<String> { look.background.as_ref().map(|name| format!("images/{}", name.as_str())) }

/// O arquivo da cópia de um desenho. A chave só tem nome de personagem pronto ou de imagem já validado.
fn copy_name(key: &str) -> String { key.replace('/', "-") }

/// Busca o desenho na dona e guarda uma cópia; sem ela, vale a cópia da última vez.
async fn fetch(api: Option<Api>, key: String, (w, h): (u32, u32)) -> Result<Arc<RenderImage>, Failure> {
    let path: Vec<&str> = ["assistant", "look"].into_iter().chain(key.split('/')).collect();
    let fetched = match &api { Some(api) => api.server_bytes(&path, 30).await, None => Err(Failure::local("network_error")) };
    let copy = folder().map(|folder| folder.join(copy_name(&key)));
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

impl Board {
    /// A aparência lida nesta execução; antes dela, ou sem a dona, a última conhecida.
    pub(super) fn known_view(&self, owner: Option<&str>) -> Option<&LookView> {
        self.view.as_ref().or_else(|| self.remembered.as_ref().filter(|kept| owner.is_none_or(|owner| owner == kept.key)).map(|kept| &kept.view))
    }

    /// Ninguém pediu ainda a aparência da dona de agora.
    pub(in crate::app) fn unread(&self) -> bool { self.view.is_none() && !self.reading && self.read_error.is_none() }

    /// Outra dona: a aparência e o que se ia gravar eram da anterior.
    pub(in crate::app) fn reset(&mut self) {
        (self.view, self.read_error, self.save_error, self.seen_rev, self.reread, self.reading) = (None, None, None, None, false, false);
        self.queue.clear();
        self.read_seq += 1;
        self.kept.reset();
        // Os personagens prontos são os mesmos em toda máquina; o que não abriu na anterior é pedido à nova.
        self.pictures.retain(|key, picture| key.starts_with("characters/") && !matches!(picture, Picture::Failed(_)));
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

    /// Ao abrir a página e ao achar a dona: tudo o que o quadro mostra, com a gaveta aberta ou não.
    pub(in crate::app) fn load_board(&mut self, cx: &mut Context<Self>) {
        self.recall_look(cx);
        self.load_look_pictures(cx);
        if !self.assistant_supports_look() { return; }
        self.reload_look(cx);
        self.load_kept_presentations(cx);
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
            match result.and_then(read_view) {
                Ok(view) => this.take_look(view, cx),
                Err(error) => this.assistant.board.read_error = Some(Self::assistant_failure(&error)),
            }
        });
    }

    fn take_look(&mut self, view: LookView, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        (board.view, board.read_error) = (Some(view), None);
        self.remember_look(cx);
        self.drop_unused_backgrounds(cx);
        self.load_look_pictures(cx);
        // A mudança recusada espera o "Tentar de novo"; a que esperava a leitura vai agora.
        if self.assistant.board.save_error.is_none() { self.send_look(cx); }
    }

    /// Cada toque já vale na tela e entra na fila de gravação.
    pub(super) fn change_look(&mut self, patch: Patch, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        board.queue.push(patch);
        board.save_error = None;
        self.load_look_pictures(cx);
        self.send_look(cx);
        cx.notify();
    }

    fn send_look(&mut self, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let board = &mut self.assistant.board;
        // Sem a aparência lida não há `rev`: a leitura que chegar manda o que esperava.
        let Some(rev) = board.view.as_ref().map(|view| view.rev.clone()) else {
            if !board.reading { self.reload_look(cx); }
            return;
        };
        let Some(body) = board.queue.next(&rev) else { return };
        // A leitura em curso saiu antes desta mudança e a desfaria.
        board.read_seq += 1;
        board.reread |= std::mem::take(&mut board.reading);
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PATCH, &["assistant", "look"], Some(body), TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
                match result.and_then(read_view) {
                    Ok(view) => {
                        this.assistant.board.queue.saved();
                        this.take_look(view, cx);
                        let board = &mut this.assistant.board;
                        if !board.queue.sending() && std::mem::take(&mut board.reread) { this.reload_look(cx); }
                    }
                    Err(error) if error.code.as_deref() == Some("look_changed") && this.assistant.board.queue.overtaken() => this.reload_look(cx),
                    Err(error) => {
                        let board = &mut this.assistant.board;
                        board.queue.refused();
                        board.save_error = Some(Self::assistant_failure(&error));
                        // O arquivo quebrado ou trocado por outro: a releitura traz a linha do erro e o que vale agora.
                        if matches!(error.code.as_deref(), Some("look_changed" | "look_invalid")) { this.reload_look(cx); }
                    }
                }
            });
    }

    /// "Tentar de novo" da leitura ou da gravação: relê, e o que ficou por gravar vai em seguida.
    pub(super) fn retry_look(&mut self, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        (board.save_error, board.read_error) = (None, None);
        board.pictures.retain(|_, picture| !matches!(picture, Picture::Failed(_)));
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
            match result.and_then(read_view) {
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

    /// "Voltar ao padrão": personagem, cor, fundo e peças; a personalidade não é da tela.
    pub(super) fn reset_look(&mut self, cx: &mut Context<Self>) {
        let Look { character, accent, surface, background, pieces, .. } = Look::default();
        self.change_look(Patch { character: Some(character), accent: Some(accent), surface: Some(surface), background: Some(background), pieces: Some(pieces), ..no_change() }, cx);
    }

    /// Guarda a aparência lida, para a tela sem a dona. Sai do disco o desenho que ninguém usa mais.
    fn remember_look(&mut self, cx: &mut Context<Self>) {
        static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        static GENERATION: AtomicU64 = AtomicU64::new(0);
        let Some((key, label)) = self.assistant_owner().map(|m| (m.key.clone(), m.label.clone())) else { return };
        let (Some(folder), Some(view)) = (folder(), self.assistant.board.view.clone()) else { return };
        let used: HashSet<String> = [character_picture(&view.look), background_picture(&view.look)].into_iter().flatten().map(|key| copy_name(&key)).collect();
        let kept = Remembered { key, label, view };
        if self.assistant.board.remembered.as_ref() == Some(&kept) { return; }
        self.assistant.board.remembered = Some(kept.clone());
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        cx.background_executor().spawn(async move {
            if let Err(error) = appearance::save_json(Some(folder.join("view.json")), generation, &WRITTEN, &kept) {
                return crate::log_line(&format!("assistant: last look not kept: {error}"));
            }
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("images-") && !used.contains(&name) { let _ = std::fs::remove_file(entry.path()); }
            }
        }).detach();
    }

    /// O fundo que saiu de uso devolve a memória de vídeo; os personagens ficam, para a folha Aparência.
    fn drop_unused_backgrounds(&mut self, cx: &mut Context<Self>) {
        let look = self.board_look();
        let used = [character_picture(&look), background_picture(&look)];
        let old: Vec<String> = self.assistant.board.pictures.keys().filter(|key| key.starts_with("images/") && !used.iter().flatten().any(|u| u == *key)).cloned().collect();
        for key in old {
            if let Some(Picture::Ready(image)) = self.assistant.board.pictures.remove(&key) { cx.drop_image(image, None); }
        }
    }

    /// Busca o que a tela usa e ainda não tem; com a folha aberta, todos os personagens.
    pub(super) fn load_look_pictures(&mut self, cx: &mut Context<Self>) {
        let look = self.board_look();
        let background = background_picture(&look);
        let mut wanted: Vec<String> = [character_picture(&look), background.clone()].into_iter().flatten().collect();
        if self.assistant.board.sheet { wanted.extend(READY_CHARACTERS.into_iter().filter_map(ready_picture)); }
        for key in wanted {
            if self.assistant.board.pictures.contains_key(&key) { continue; }
            self.assistant.board.pictures.insert(key.clone(), Picture::Loading);
            let (api, size) = (self.assistant_api(), if background.as_ref() == Some(&key) { BACKGROUND_SIZE } else { CHARACTER_SIZE });
            run_no_window(&self.runtime, fetch(api, key.clone(), size), cx, move |this: &mut Self, result, _| {
                let picture = result.map_or_else(|error| {
                    crate::log_line(&format!("assistant: look picture {key} not loaded: {}", error.detail));
                    Picture::Failed(Self::assistant_failure(&error))
                }, Picture::Ready);
                this.assistant.board.pictures.insert(key, picture);
            });
        }
    }
}

fn read_view(value: Value) -> Result<LookView, Failure> {
    serde_json::from_value(value).map_err(|error| {
        crate::log_line(&format!("assistant: look unreadable: {error}"));
        Failure::local("invalid_response")
    })
}

#[cfg(test)]
mod tests {
    use super::{background_picture, character_picture, copy_name, ready_picture};
    use hangar_assistant_look::{Character, ImageName, Look};

    #[test]
    fn each_character_points_to_its_own_drawing() {
        assert_eq!(ready_picture("orb"), None, "o orbe é desenhado pelo app");
        let mut look = Look { character: Character::parse("owl").expect("pronto"), ..Look::default() };
        assert_eq!(character_picture(&look).as_deref(), Some("characters/owl"));
        let image = ImageName::parse("gato.png").expect("nome válido");
        (look.character, look.background) = (Character::own(&image), Some(image));
        assert_eq!(character_picture(&look).as_deref(), Some("images/gato.png"));
        assert_eq!(background_picture(&look).map(|key| copy_name(&key)).as_deref(), Some("images-gato.png"));
    }
}
