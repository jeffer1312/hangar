//! Os áudios do rascunho: cada ditado que virou texto fica aqui até o envio, com o trecho dele no campo. Daqui saem a
//! faixa do compositor (ouvir, tirar, trocar a versão) e as marcas no texto.
use super::*;
use super::segments::{Field, Part, Splice};
use gpui_kit::component::input::TextDecoration;
use std::ops::Range;

#[cfg(debug_assertions)]
mod demo;

/// Um ditado que virou texto; sem resultado, a fala que ainda espera (`voices`).
#[derive(Clone)]
pub(in crate::app) struct Clip {
    pub(super) id: u64,
    number: usize,
    /// `None` em arquivo anexado: só o player sabe, depois de abrir.
    seconds: Option<f64>,
    pub(super) audio: Arc<Mutex<Vec<u8>>>,
    file_name: Option<String>,
    pub(super) server_path: Option<String>,
    /// A subida do áudio inteiro que pode terminar depois do texto.
    pub(super) upload: Option<u64>,
    target: Option<DictationTarget>,
    pub(super) snapshot: Option<api::DictationOptions>,
    pub(super) result: Value,
    pub(super) versions: HashMap<String, Value>,
    /// O texto é o cru, e o organizado ainda vem.
    organizing: bool,
    /// O arquivo no disco deste computador.
    pub(super) kept: Option<Kept>,
    pub(super) style: Option<&'static str>,
    /// A transcrição não achou fala.
    pub(super) silent: bool,
}

impl Clip {
    /// Fala de uma execução anterior do app.
    pub(super) fn found(id: u64, audio: Vec<u8>, kept: Kept, silent: bool) -> Self {
        let seconds = audio.len().saturating_sub(44) as f64 / pcm_limit(1) as f64;
        Self { id, number: 0, seconds: Some(seconds), audio: Arc::new(Mutex::new(audio)), file_name: None, server_path: None, upload: None, target: None,
            snapshot: None, result: Value::Null, versions: HashMap::new(), organizing: false, kept: Some(kept), style: None, silent }
    }

    pub(in crate::app) fn bytes(&self) -> Vec<u8> { self.audio.lock().unwrap().clone() }
    pub(in crate::app) fn seconds(&self) -> Option<f64> { self.seconds }

    pub(super) fn numbered(self, number: usize) -> Self { Self { number, ..self } }

    /// A mensagem chegou ou a pessoa apagou: o arquivo sai do disco.
    pub(in crate::app) fn forget(&self) { if let Some(kept) = &self.kept { kept.delete(); } }

    /// O texto que já está no campo, guardado com o áudio.
    fn keep_text(&self, value: &Value) { if let Some(kept) = &self.kept { kept.set(|record| record.text = Some(value.clone())); } }

    /// O texto dela já está num campo.
    pub(super) fn written(self, value: Value) -> Self {
        self.keep_text(&value);
        Self { result: value, ..self }
    }

    fn text(&self) -> &str { spoken_text(&self.result) }
    fn applied(&self) -> &str { self.result.get("estilo_aplicado").and_then(Value::as_str).unwrap_or("cru") }
    fn versioned(&self) -> bool { self.file_name.is_none() && self.snapshot.as_ref().is_some_and(|options| options.mode != "none") }
    pub(super) fn player(&self) -> String { format!("dictation:{}", self.id) }

    /// O áudio nos anexos da sessão. Pelo nome só enquanto o transcript é o do destino, como em `dictation_saved_file`;
    /// depois de `/clear`, pelo caminho inteiro, que o disco desta máquina abre (`release_audio`).
    fn saved(&self, open: Option<&SessionKey>) -> Option<Source> {
        let (target, path) = (self.target.as_ref()?, self.server_path.as_deref()?);
        if Some(&target.key) == open { return file_of(path).map(|name| Source::Upload(name.to_owned())); }
        std::path::Path::new(path).is_absolute().then(|| Source::Cited(path.to_owned()))
    }

    /// Guarda a versão que veio e o cru dela, para trocar sem novo pedido; arquivo anexado não tem versões.
    pub(super) fn remember_versions(&mut self, value: &Value) {
        if self.file_name.is_some() { return; }
        let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim();
        let raw = value.get("raw").and_then(Value::as_str).unwrap_or(text);
        let applied = value.get("estilo_aplicado").and_then(Value::as_str).unwrap_or("cru");
        if self.result.get("raw") != value.get("raw") { self.versions.clear(); }
        let mut raw_version = value.clone();
        raw_version["text"] = json!(raw);
        raw_version["raw"] = json!(raw);
        raw_version["estilo_aplicado"] = json!("cru");
        if let Some(fields) = raw_version.as_object_mut() {
            fields.remove("aviso");
            fields.remove("organization_code");
            if let Some(warning) = fields.get("aviso_transcricao").cloned() {
                fields.insert("aviso".into(), warning);
            }
        }
        self.versions.insert("cru".into(), raw_version);
        if applied != "cru" {
            self.versions.insert(applied.to_owned(), value.clone());
        }
    }
}

/// O que o "Desfazer" devolve, e a frase ao lado dele.
struct Undo { field: Field, clips: Vec<Clip>, label: String }

/// Os áudios de um rascunho.
#[derive(Default)]
pub(super) struct ClipDraft {
    pub(super) field: Field,
    pub(super) clips: Vec<Clip>,
    /// O último número dado: tirar um áudio não renumera os outros.
    numbered: usize,
    /// O áudio com a confirmação de tirar aberta.
    asking: Option<u64>,
    undo: Option<Undo>,
    /// A última gravação parou sozinha no limite, de tantos segundos.
    stopped_at: Option<u64>,
    /// O último áudio ouvido: é dele a versão que o menu troca.
    heard: Option<u64>,
}

/// Trecho marcado no campo: tocando, o que sai e o que fica ao tirar o áudio.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark { Playing, Leaves, Stays }

impl ClipDraft {
    fn clip(&self, id: u64) -> Option<&Clip> { self.clips.iter().find(|clip| clip.id == id) }
    fn many(&self) -> bool { self.clips.len() > 1 }

    /// O campo mudou por fora do ditado. A mudança encerra o "Desfazer".
    pub(super) fn follow(&mut self, text: &str) -> bool {
        let changed = self.field.edit(text);
        if changed { self.end_undo(); }
        changed
    }

    /// O "Desfazer" acabou: o áudio que só ele guardava sai do disco.
    fn end_undo(&mut self) {
        let Some(undo) = self.undo.take() else { return };
        for clip in undo.clips.iter().filter(|clip| self.clip(clip.id).is_none()) { clip.forget(); }
    }

    /// A mensagem chegou: nenhum áudio dela volta.
    fn forget(&self) { for clip in self.clips.iter().chain(self.undo.iter().flat_map(|undo| &undo.clips)) { clip.forget(); } }

    fn add(&mut self, clip: Clip, at: Range<usize>) -> Splice {
        self.numbered += 1;
        let clip = Clip { number: self.numbered, ..clip };
        let splice = self.field.insert(clip.id, at, clip.text());
        self.end_undo();
        (self.asking, self.heard) = (None, None);
        self.clips.push(clip);
        splice
    }

    /// O texto do trecho ainda é o que veio do ditado. Outro ditado dentro dele pode ter repetido as mesmas palavras.
    fn untouched(&self, clip: &Clip) -> bool {
        self.field.segment(clip.id).is_some_and(|segment| segment.typed.is_empty() && self.field.text[segment.range.clone()] == *clip.text())
    }

    /// O áudio de quem o menu mostra e troca a versão: o último ouvido, senão o mais novo.
    fn versioned(&self) -> Option<&Clip> {
        self.heard.and_then(|id| self.clip(id)).filter(|clip| clip.versioned()).or_else(|| self.clips.iter().rev().find(|clip| clip.versioned()))
    }

    /// Põe outra versão no lugar da atual. `Ok(None)`: o áudio saiu enquanto ela vinha.
    fn swap_version(&mut self, id: u64, value: Value) -> Result<Option<Splice>, String> {
        let Some(index) = self.clips.iter().position(|clip| clip.id == id) else { return Ok(None) };
        if spoken_text(&value).is_empty() { return Err(tr("dictation_empty_text")); }
        if !self.untouched(&self.clips[index]) { return Err(tr("dictation_draft_changed")); }
        let clip = &mut self.clips[index];
        let before = clip.text().to_owned();
        clip.remember_versions(&value);
        clip.result = value;
        let clip = clip.clone();
        clip.keep_text(&clip.result);
        // O organizado chega sozinho: não pode levar o "Desfazer" de outro áudio. Ele só sai se lá este trecho era outro.
        match &mut self.undo {
            Some(undo) if undo.field.segment(id).is_some_and(|segment| undo.field.text[segment.range.clone()] == before) => {
                undo.field.replace(id, clip.text());
                if let Some(kept) = undo.clips.iter_mut().find(|kept| kept.id == id) { *kept = clip.clone(); }
            }
            _ => self.end_undo(),
        }
        Ok(self.field.replace(id, clip.text()))
    }

    /// Tira o áudio e, com `text`, o que veio da fala dele no campo.
    pub(super) fn drop_clip(&mut self, id: u64, text: bool) -> Option<Splice> {
        let number = self.clip(id)?.number.to_string();
        let label = match (text, self.many()) {
            (true, true) => tr_shared("dictation_removed_both_n", &[("n", &number)]),
            (true, false) => tr_shared("dictation_removed_both", &[]),
            (false, true) => tr_shared("dictation_removed_audio_n", &[("n", &number)]),
            (false, false) => tr_shared("dictation_removed_audio", &[]),
        };
        self.end_undo();
        self.undo = Some(Undo { field: self.field.clone(), clips: self.clips.clone(), label });
        (self.asking, self.stopped_at) = (None, None);
        self.clips.retain(|clip| clip.id != id);
        let mut left = self.field.clone();
        let splice = left.remove(id);
        // Só o áudio: o trecho deixa de ser de alguém, e o texto fica como está.
        if text { self.field = left; splice } else { self.field.forget(id); None }
    }

    /// Devolve o áudio tirado e o texto dele, com a troca a fazer no campo.
    fn restore(&mut self) -> Option<Splice> {
        let undo = self.undo.take()?;
        let now = std::mem::replace(&mut self.field, undo.field);
        self.clips = undo.clips;
        (now.text != self.field.text).then(|| self.field.splice_from(&now.text))
    }

    fn marks(&self, playing: impl Fn(&Clip) -> bool) -> Vec<(Range<usize>, Mark)> {
        if let Some(segment) = self.asking.and_then(|id| self.field.segment(id)) {
            return segment.parts().into_iter().map(|(part, range)| (range, if part == Part::Spoken { Mark::Leaves } else { Mark::Stays })).collect();
        }
        self.clips.iter().find(|clip| playing(clip)).and_then(|clip| self.field.segment(clip.id))
            .map(|segment| vec![(segment.range.clone(), Mark::Playing)]).unwrap_or_default()
    }
}

/// Onde `part` está em `text` a partir de `from`, sem casar no meio de uma palavra.
fn find_whole(text: &str, from: usize, part: &str) -> Option<usize> {
    text[from..].match_indices(part).map(|(at, _)| from + at).find(|at| {
        !text[..*at].ends_with(|c: char| !c.is_whitespace()) && !text[at + part.len()..].starts_with(|c: char| !c.is_whitespace())
    })
}

/// Onde fica uma posição do campo depois que `old` virou um texto de `new` bytes: a de dentro do trecho vai para o fim dele.
fn moved(at: usize, old: &Range<usize>, new: usize) -> usize {
    if at <= old.start { at } else { at.max(old.end) - old.end + old.start + new }
}

fn spoken_text(value: &Value) -> &str { value.get("text").and_then(Value::as_str).unwrap_or("").trim() }

impl Dictation {
    /// O ditado em curso virou texto: vai para os áudios do rascunho `key`, no lugar `at` do texto `text`. Sem chave
    /// (o campo não guarda rascunho agora) o texto entra e o áudio não fica. `organizing`: é o cru, e o organizado ainda vem.
    pub(super) fn keep_clip(&mut self, key: Option<SessionKey>, text: &str, at: Range<usize>, value: Value, organizing: bool) -> Splice {
        let clip = self.new_clip();
        self.place_clip(clip, key, text, at, value, organizing)
    }

    /// O áudio do ditado em curso, com o que é preciso para o transcrever de novo.
    pub(super) fn new_clip(&mut self) -> Clip {
        let audio = std::mem::take(&mut self.audio);
        let file_name = self.file_name.take();
        let pcm = audio.lock().unwrap().len().saturating_sub(44);
        Clip { id: self.seq, number: 0, seconds: (file_name.is_none() && pcm > 0).then(|| pcm as f64 / pcm_limit(1) as f64), audio, file_name,
            server_path: self.server_path.take(), upload: self.upload.take().map(|upload| upload.id), target: self.target.clone(),
            snapshot: self.snapshot.clone(), result: Value::Null, versions: HashMap::new(), organizing: false,
            kept: self.kept.take(), style: self.snapshot_style, silent: false }
    }

    pub(super) fn place_clip(&mut self, mut clip: Clip, key: Option<SessionKey>, text: &str, at: Range<usize>, value: Value, organizing: bool) -> Splice {
        clip.organizing = organizing;
        // Sem rascunho para o áudio (mensagem da fila em edição), ele fica só nos anexos da sessão.
        if key.is_some() { clip.keep_text(&value); } else { clip.forget(); }
        clip.remember_versions(&value);
        clip.result = value;
        let stopped_at = self.stopped_at.take();
        let mut spare = ClipDraft::default();
        let draft = match key { Some(key) => self.clips.entry(key).or_default(), None => &mut spare };
        draft.follow(text);
        draft.stopped_at = stopped_at;
        draft.add(clip, at)
    }

    /// Algum trecho do rascunho `key` ainda vai trocar o cru pelo organizado. O que a pessoa editou não troca mais.
    pub(super) fn organizing(&self, key: &SessionKey) -> bool {
        self.clips.get(key).is_some_and(|draft| draft.clips.iter().any(|clip| clip.organizing && draft.untouched(clip)))
    }

    /// O organizado do ditado `id` chegou: quem ainda guarda o áudio (rascunho, "Desfazer", mensagem em voo) fica com a
    /// versão, sem mexer em texto nenhum. Devolve o rascunho em que ele está.
    fn organized(&mut self, id: u64, value: &Value) -> Option<SessionKey> {
        for clip in self.every_clip().filter(|clip| clip.id == id) {
            clip.organizing = false;
            clip.remember_versions(value);
            if let Some(raw) = clip.versions.get("cru").cloned() { clip.result = raw; }
            clip.keep_text(value);
        }
        self.clips.iter().find(|(_, draft)| draft.clip(id).is_some()).map(|(key, _)| key.clone())
    }

    /// Os áudios de `from` passam a ser de `to`, com o rascunho.
    pub(in crate::app) fn move_clips(&mut self, from: &SessionKey, to: &SessionKey) {
        if let Some(draft) = self.clips.remove(from) { self.clips.insert(to.clone(), draft); }
    }

    /// Os que saíram com um envio de `from` ainda sem resposta: ela chega pela chave `to`.
    pub(in crate::app) fn move_sent(&mut self, from: &SessionKey, to: &SessionKey) {
        let Some(mut sent) = self.sent.remove(from) else { return };
        sent.extend(self.sent.remove(to).unwrap_or_default());
        self.sent.insert(to.clone(), sent);
    }

    /// O texto do rascunho `from` foi somado no fim do de `to`, que agora é `text`: os áudios vão junto.
    pub(in crate::app) fn adopt_clips(&mut self, from: &SessionKey, to: &SessionKey, text: &str) {
        let Some(moved) = self.clips.remove(from) else { return };
        let mut parts = Vec::new();
        if let Some(here) = self.clips.remove(to) {
            let at = text.starts_with(&here.field.text).then_some(0);
            parts.push((here, at));
        }
        let at = text.strip_suffix(moved.field.text.as_str()).map(str::len);
        parts.push((moved, at));
        self.join_drafts(to, text, parts);
    }

    /// Junta em `to`, cujo rascunho é `text`, os áudios de cada parte. Com a parte vem o lugar do texto dela em `text`: os
    /// ditados podem começar igual, e a comparação dos textos não diria qual é qual.
    fn join_drafts(&mut self, to: &SessionKey, text: &str, parts: Vec<(ClipDraft, Option<usize>)>) {
        let mut all = ClipDraft::default();
        all.field.place(text, 0);
        for (mut part, at) in parts {
            part.end_undo();
            match at { Some(at) => part.field.place(text, at), None => { part.follow(text); } }
            let before = all.numbered;
            all.clips.extend(part.clips.into_iter().map(|clip| Clip { number: clip.number + before, ..clip }));
            all.numbered += part.numbered;
            all.stopped_at = all.stopped_at.or(part.stopped_at);
            all.field.join(part.field);
        }
        self.clips.insert(to.clone(), all);
    }

    /// O texto saiu do campo no Enter: os áudios esperam a resposta do envio com ele.
    pub(in crate::app) fn send_clips(&mut self, key: &SessionKey) {
        if let Some(draft) = self.clips.remove(key) { self.sent.entry(key.clone()).or_default().push(draft); }
    }

    /// Entregue: os áudios do texto `field` não voltam mais; os de outro, ainda esperando a vez, ficam.
    pub(in crate::app) fn settle_clips(&mut self, key: &SessionKey, field: &str) {
        let Some(sent) = self.sent.get_mut(key) else { return };
        if let Some(index) = sent.iter().position(|draft| draft.field.text == field) { sent.remove(index).forget(); }
        if sent.is_empty() { self.sent.remove(key); }
    }

    /// O envio não saiu e o texto voltou: `text` é o rascunho de `to` agora, o que voltou, na ordem dos envios, antes do que
    /// foi escrito depois. Os áudios de um envio cujo texto não voltou continuam esperando a resposta dele.
    pub(in crate::app) fn return_clips(&mut self, from: &SessionKey, to: &SessionKey, text: &str) {
        let (mut parts, mut waiting, mut read) = (Vec::new(), Vec::new(), 0);
        for mut draft in self.sent.remove(from).unwrap_or_default() {
            let trimmed = draft.field.text.trim().to_owned();
            // Sem texto, só o áudio: volta com o primeiro envio que voltar.
            let place = if trimmed.is_empty() { Some(read) } else { find_whole(text, read, &trimmed) };
            let Some(at) = place else { waiting.push(draft); continue };
            read = at + trimmed.len();
            // Uma ponta por vez: a comparação só enxerga uma mudança.
            draft.follow(&draft.field.text.trim_end().to_owned());
            draft.follow(&trimmed);
            parts.push((draft, Some(at)));
        }
        if !waiting.is_empty() { self.sent.insert(from.clone(), waiting); }
        if parts.is_empty() { return; }
        if let Some(newer) = self.clips.remove(to) {
            let at = text.strip_suffix(newer.field.text.as_str()).map(str::len);
            parts.push((newer, at));
        }
        self.join_drafts(to, text, parts);
    }

    /// A conversa nova nasceu: os áudios que saíram com a primeira mensagem não voltam mais para a tela sem sessão. A que não
    /// chegou e não teve campo para onde voltar deixa a fala à espera.
    pub(in crate::app) fn forget_sent(&mut self, key: &SessionKey, delivered: bool) {
        for draft in self.sent.remove(key).unwrap_or_default() {
            if delivered { draft.forget(); continue; }
            for clip in draft.clips { self.hold(key.clone(), Clip { result: Value::Null, ..clip }); }
        }
    }

    /// A mensagem do Assistente falhou e o campo já tem outro texto: a fala que não está nele volta à linha.
    pub(in crate::app) fn return_assistant_speech(&mut self, field: &str) {
        for clip in self.assistant_spoken.extract_if(.., |clip| !field.contains(clip.text())).collect::<Vec<_>>() {
            self.hold(crate::app::assistant::assistant_key(), Clip { result: Value::Null, ..clip });
        }
    }

    /// O texto de `key` foi entregue por fora do campo dele: os áudios acabam junto. Os de outros envios em voo ficam.
    pub(in crate::app) fn drop_clips(&mut self, key: &SessionKey) { if let Some(draft) = self.clips.remove(key) { draft.forget(); } }

    /// Todos os guardados, inclusive os que um "Desfazer" ou um envio que falhou ainda devolvem.
    pub(super) fn every_clip(&mut self) -> impl Iterator<Item = &mut Clip> {
        self.clips.values_mut().chain(self.sent.values_mut().flatten())
            .flat_map(|draft| draft.clips.iter_mut().chain(draft.undo.iter_mut().flat_map(|undo| undo.clips.iter_mut())))
    }
}

impl Hangar {
    /// O rascunho que o campo mostra agora. Nenhum com a mensagem da fila em edição ou a abertura em curso: o texto na tela
    /// não é dele.
    pub(super) fn dictation_key(&self) -> Option<SessionKey> {
        if self.queue_edit_active() { return None; }
        if self.selected.is_some() { return self.composer_key(); }
        self.opening.is_none().then(|| self.view_draft_key())
    }

    /// Uma gravação nova começou: o aviso da anterior, a confirmação e o "Desfazer" saem.
    pub(super) fn start_clip(&mut self) {
        if let Some(draft) = self.clip_draft() { draft.end_undo(); (draft.stopped_at, draft.asking) = (None, None); }
    }

    fn clip_draft(&mut self) -> Option<&mut ClipDraft> {
        let key = self.dictation_key()?;
        self.dictation.clips.get_mut(&key)
    }

    /// Os trechos seguem o texto do campo, de onde quer que a mudança venha.
    pub(in crate::app) fn follow_dictation(&mut self, cx: &mut Context<Self>) {
        let mut shown = self.follow_clips(cx);
        if self.dictation.send_pending() {
            let organizing = self.dictation_key().is_some_and(|key| self.dictation.organizing(&key));
            let (owner, draft) = (self.dictation_owner(cx), self.composer.read(cx).value());
            shown |= self.dictation.drop_changed_send(&owner, &draft, organizing);
        }
        // A prévia é desenhada na raiz, fora da área de baixo.
        if shown { if self.in_tab_preview { cx.notify(); } else { self.redraw(panes::Area::Bottom, cx); } }
    }

    /// Diz se a mudança tirou algo que a faixa dos áudios mostrava.
    fn follow_clips(&mut self, cx: &App) -> bool {
        if self.dictation.clips.is_empty() { return false; }
        let Some(key) = self.dictation_key() else { return false };
        let Some(draft) = self.dictation.clips.get_mut(&key) else { return false };
        let shown = draft.asking.is_some() || draft.undo.is_some();
        if !draft.follow(&self.composer.read(cx).value()) { return false; }
        if draft.clips.is_empty() { self.dictation.clips.remove(&key); }
        shown
    }

    /// Uma troca do ditado no campo: não abre a lista de menções nem conta como digitação.
    pub(super) fn splice_composer(&mut self, (range, text): Splice, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            // Com um acento pela metade, o `replace` trocaria ele em vez do trecho.
            if input.marked_text_range(window, cx).is_some() { input.unmark_text(window, cx); }
            input.set_selected_range(range, cx);
            input.replace(text, window, cx);
        });
        // Consome a mudança programática antes do observador de @menção.
        self.refresh_mention(cx);
        self.mention.close();
    }

    fn play_clip(&mut self, id: u64, cx: &mut Context<Self>) {
        let voice = self.dictation.voice(id).cloned();
        let Some(clip) = voice.or_else(|| {
            let draft = self.clip_draft()?;
            let clip = draft.clip(id).cloned()?;
            draft.heard = Some(id);
            Some(clip)
        }) else { return };
        let player = clip.player();
        // Já aberto no player: o clique só alterna, sem copiar o áudio de novo.
        if self.audio_state(&player).duration.is_some() { return self.toggle_audio(player, "", async { Ok(Vec::new()) }, cx); }
        let saved = clip.saved(self.selected_key().as_ref());
        self.toggle_dictated(player, &clip.audio, clip.file_name, saved, cx);
    }

    /// Toca ou pausa um áudio ditado: a cópia em memória ou, sem ela, a dos anexos da sessão (`saved`).
    pub(super) fn toggle_dictated(&mut self, player: String, audio: &Mutex<Vec<u8>>, name: Option<String>, saved: Option<Source>, cx: &mut Context<Self>) {
        let audio = audio.lock().unwrap().clone();
        if !audio.is_empty() { return self.toggle_audio(player, name.as_deref().unwrap_or("ditado.wav"), async move { Ok(audio) }, cx); }
        let (Some(api), Some(key), Some(source)) = (self.session_api(), self.selected_key(), saved) else { return };
        let (Source::Upload(file) | Source::Cited(file)) = &source else { return };
        let (uploads, file) = (self.uploads_for(&key), file.clone());
        self.toggle_audio(player, &file, async move {
            uploads.fetch(&api, &key.name, &source).await.map_err(|error| Self::saved_audio_failure(&error))
        }, cx);
    }

    /// Solta a cópia em memória dos áudios que viraram texto e já estão no disco desta máquina. Os de outra ficam com ela:
    /// lá, o `/clear` troca a pasta que o servidor lê e o player não acharia mais o arquivo.
    pub(in crate::app) fn release_audio(&mut self) {
        let saved: Vec<_> = self.dictation.every_clip().filter_map(|clip| {
            let on_disk = clip.server_path.as_deref().is_some_and(|path| std::path::Path::new(path).is_absolute());
            (on_disk && !clip.audio.lock().unwrap().is_empty()).then(|| Some((clip.target.as_ref()?.key.clone(), clip.audio.clone())))?
        }).collect();
        for (key, audio) in saved {
            if matches!(self.uploads_for(&key), disk::Uploads::Local { .. }) { *audio.lock().unwrap() = Vec::new(); }
        }
    }

    fn ask_clip(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        let Some(draft) = self.clip_draft() else { return };
        draft.asking = id;
        cx.notify();
    }

    /// Esc com a confirmação aberta é o Cancelar dela.
    pub(in crate::app) fn close_clip_ask(&mut self, cx: &mut Context<Self>) -> bool {
        let asking = self.clip_draft().is_some_and(|draft| draft.asking.take().is_some());
        if asking { cx.notify(); }
        asking
    }

    fn drop_clip(&mut self, id: u64, text: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_dictation(cx);
        let Some(draft) = self.clip_draft() else { return };
        let splice = draft.drop_clip(id, text);
        self.stop_audio(&format!("dictation:{id}"));
        if let Some(splice) = splice { self.splice_composer(splice, window, cx); }
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn undo_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_dictation(cx);
        let Some(splice) = self.clip_draft().and_then(ClipDraft::restore) else { cx.notify(); return };
        self.splice_composer(splice, window, cx);
        cx.notify();
    }

    /// Troca a versão de um ditado: só o trecho dele muda. A guardada entra na hora; outra é pedida ao servidor.
    fn change_version(&mut self, id: u64, style: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation.request.is_some() || self.dictation.recorder.is_some() { return; }
        self.follow_dictation(cx);
        let Some(key) = self.dictation_key() else { return };
        let Some(draft) = self.dictation.clips.get(&key) else { return };
        let Some(clip) = draft.clip(id).filter(|clip| clip.versioned() && !clip.organizing) else { return };
        if !draft.untouched(clip) { window.push_notification(Notification::warning(tr("dictation_draft_changed")), cx); return; }
        if let Some(value) = clip.versions.get(style).cloned() {
            self.finish_version(key, id, true, Ok(value), window, cx);
            cx.notify();
            return;
        }
        let raw = clip.result.get("raw").and_then(Value::as_str).unwrap_or("").to_owned();
        if raw.is_empty() { return; }
        let references = clip.result.get("recent_messages").cloned();
        let options = clip.snapshot.clone().unwrap_or_default();
        // O pedido é deste campo; um ditado que falhou em outra conversa volta a ser o em curso quando ele acabar.
        let (owner, target) = (self.dictation_owner(cx), self.open_dictation_target());
        let before = (std::mem::replace(&mut self.dictation.owner, owner), std::mem::replace(&mut self.dictation.target, target));
        let Some((api, session)) = self.dictation_request(cx) else { (self.dictation.owner, self.dictation.target) = before; return };
        let before = (before.0, before.1, self.dictation.result_error.take());
        self.dictation.revising = Some(Revising { id, before });
        self.dictation.seq += 1;
        self.dictation.cleaning = true;
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.dictation.seq);
        self.dictation.request = Some(self.runtime.spawn(async move {
            let result = reorganize(&api, &raw, style, session.as_deref(), &options, references).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Dictation(seq, None, result) }).await;
        }));
        cx.notify();
    }

    /// A versão pedida chegou, com o campo de `key` na tela (`here`) ou guardado.
    pub(super) fn finish_version(&mut self, key: SessionKey, id: u64, here: bool, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.dictated_draft(&key, here, cx);
        let Some(draft) = self.dictation.clips.get_mut(&key) else { return };
        draft.follow(&text);
        let done = result.map_err(|error| organization_failure(&error)).and_then(|value| {
            let warning = organization_warning(&value);
            Ok((draft.swap_version(id, value)?, warning))
        });
        let (splice, warning) = match done {
            Ok((Some(splice), warning)) => (splice, warning),
            Ok((None, _)) => return,
            Err(message) => { window.push_notification(Notification::warning(message), cx); return; }
        };
        let next = draft.field.text.clone();
        if next == text {
            // Organização que falhou: o cru já está lá.
        } else if here {
            // A pessoa pode estar escrevendo em outro ponto: o cursor e a seleção seguem o texto dela.
            let (old, new) = (splice.0.clone(), splice.1.len());
            let selections = self.composer.read(cx).selections().into_iter()
                .map(|(range, reversed)| (moved(range.start, &old, new)..moved(range.end, &old, new), reversed)).collect();
            self.splice_composer(splice, window, cx);
            self.composer.update(cx, |input, cx| input.set_selections(selections, cx));
        } else if let Some(saved) = self.draft_under_edit(&key) { *saved = next; } else { self.drafts.insert(key, next); }
        if let Some(warning) = warning { window.push_notification(Notification::warning(warning), cx); }
    }

    /// O texto do rascunho `key`: o do campo (`here`) ou o guardado.
    pub(super) fn dictated_draft(&mut self, key: &SessionKey, here: bool, cx: &App) -> String {
        if here { return self.composer.read(cx).value().to_string(); }
        self.draft_under_edit(key).cloned().or_else(|| self.drafts.get(key).cloned()).unwrap_or_default()
    }

    /// O organizado do ditado `id`, cujo cru já entrou. Quem diz onde ele cai é o áudio no rascunho: tirado ou enviado, a
    /// resposta não mexe em texto nenhum.
    pub(in crate::app) fn receive_organized(&mut self, id: u64, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.dictation.organized(id, &value) {
            let owner = key.clone();
            self.with_bound_conversation(&owner, cx, |this, cx| this.finish_organized(key, id, value, window, cx));
        } else if self.dictation.seq == id && self.dictation.processing() {
            // O cru não entrou (`receive_raw`): vai direto o organizado.
            self.in_dictation_slot(cx, |this, cx| this.receive_dictation(id, None, Ok(value), false, window, cx));
        }
        cx.notify();
    }

    fn finish_organized(&mut self, key: SessionKey, id: u64, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.dictation_key().as_ref() == Some(&key);
        let auto_send = self.dictation.seq == id && std::mem::take(&mut self.dictation.auto_send);
        let requested = here && self.send_waits_here(cx);
        let intent = if requested { self.take_send(cx) } else { None };
        let text = self.dictated_draft(&key, here, cx);
        let Some(draft) = self.dictation.clips.get_mut(&key) else { return };
        draft.follow(&text);
        let Some(clip) = draft.clip(id) else { return };
        let (untouched, alone) = (draft.untouched(clip), text.trim() == clip.text());
        let warning = organization_warning(&value);
        let warned = warning.is_some();
        if untouched {
            self.finish_version(key, id, here, Ok(value), window, cx);
        } else if let Some(warning) = warning {
            window.push_notification(Notification::warning(warning), cx);
        }
        if let Some(intent) = intent {
            self.submit_as(intent.steer, false, intent.queue_only, window, cx);
        } else if requested {
            self.dictation.error = Some(tr("dictation_send_changed"));
        } else if auto_send && here && alone && !warned && self.dictation_attachments().is_empty() {
            self.start_dictation_countdown(window, cx);
        }
    }

    /// Marca no campo o trecho do áudio que toca ou o que a confirmação de tirar vai levar.
    pub(in crate::app) fn mark_dictation(&mut self, cx: &mut Context<Self>) {
        self.follow_dictation(cx);
        let marks = self.dictation_key().and_then(|key| self.dictation.clips.get(&key))
            .map(|draft| draft.marks(|clip| self.audio_state(&clip.player()).playing)).unwrap_or_default();
        if marks.is_empty() && self.composer.read(cx).decorations().is_empty() { return; }
        let marks = marks.into_iter().map(|(range, mark)| TextDecoration::new(range, match mark {
            Mark::Playing => HighlightStyle { background_color: Some(theme::accent().opacity(0.24)), ..Default::default() },
            Mark::Leaves => HighlightStyle { color: Some(theme::danger_text()), background_color: Some(theme::danger().opacity(0.24)),
                strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..Default::default() },
            Mark::Stays => HighlightStyle { color: Some(theme::success_text()), background_color: Some(theme::success().opacity(0.2)), ..Default::default() },
        })).collect();
        self.composer.update(cx, |input, cx| input.set_decorations(marks, cx));
    }

    /// A faixa dos áudios do rascunho aberto; com a confirmação de tirar aberta, ela no lugar.
    pub(super) fn render_clips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.dictation.clips.get(&self.dictation_key()?)?;
        if let Some(clip) = draft.asking.and_then(|id| draft.clip(id)) { return Some(self.render_clip_ask(draft, clip, cx)); }
        let busy = self.dictation.recorder.is_some() || self.dictation.request.is_some();
        let notice = if let Some(undo) = &draft.undo {
            Some(note(undo.label.clone(), action("dictation-undo", theme::border_strong(), theme::text(), Some(IconName::Undo2), tr_shared("comum_desfazer", &[]), cx)
                .on_click(cx.listener(|this, _, window, cx| this.undo_clip(window, cx)))))
        } else {
            draft.stopped_at.filter(|_| !busy).map(|seconds| note(
                tr_shared("dictation_limit_stopped", &[("time", &crate::audio::clock(seconds as f64))]),
                action("dictation-continue", theme::border_strong(), theme::text(), Some(IconName::Mic), tr_shared("dictation_continue", &[]), cx)
                    .disabled(!self.dictation_ready(cx)).on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)))))
        };
        let many = draft.many();
        let row = (!draft.clips.is_empty()).then(|| div().flex().items_center().gap(px(6.)).h(px(36.))
            .child(div().id("dictation-clips").role(Role::Group).flex_1().min_w_0().flex().items_center().gap(px(6.)).overflow_x_scroll()
                .children(draft.clips.iter().map(|clip| {
                    let id = clip.id;
                    self.render_clip(clip, many, cx.listener(move |this, _, _, cx| this.ask_clip(Some(id), cx)), cx)
                }).collect::<Vec<_>>()))
            .children(draft.versioned().map(|clip| self.render_versions(clip, many, busy, cx))));
        let failed = draft.clips.iter().find_map(|clip| self.audio_state(&clip.player()).error)
            .map(|error| div().text_sm().text_color(theme::danger_text()).child(tr("audio_failed").replace("{error}", &error)));
        (notice.is_some() || row.is_some()).then(|| div().flex().flex_col().gap(px(8.)).children(notice).children(row).children(failed).into_any_element())
    }

    pub(super) fn render_clip(&self, clip: &Clip, many: bool, remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let id = clip.id;
        let state = self.audio_state(&clip.player());
        let playable = !clip.audio.lock().unwrap().is_empty() || clip.saved(self.selected_key().as_ref()).is_some();
        let named = |label: String| if many { format!("{label} {}", clip.number) } else { label };
        let base = theme::composer_bg().blend(theme::hover());
        let share = state.duration.filter(|duration| *duration > 0.).map_or(0., |duration| (state.elapsed / duration).clamp(0., 1.) as f32);
        let play = clear_button(SharedString::from(format!("dictation-play-{id}")), cx)
            .h_full().pl(px(10.)).pr(px(4.)).rounded_full().disabled(!playable).loading(state.loading)
            .accessibility_label(named(tr(if state.playing { "audio_pause" } else { "audio_play" })))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(14.)).text_color(theme::text()).font_features(chrome::tabular())
                .child(chrome::small_icon(if state.playing { IconName::Pause } else { IconName::Play }, 13., theme::accent()))
                .when(many, |el| el.child(div().text_color(theme::faint()).child(clip.number.to_string())))
                .when_some(clip.seconds.or(state.duration), |el, seconds| el.child(crate::audio::clock(seconds))))
            .on_click(cx.listener(move |this, _, _, cx| this.play_clip(id, cx)));
        let locked = self.dictation.retrying == Some(id);
        let remove = clear_button(SharedString::from(format!("dictation-remove-{id}")), cx).disabled(locked).on_click(remove).h_full().pl(px(4.)).pr(px(10.)).rounded_full()
            .accessibility_label(remove_title(clip, many)).child(chrome::small_icon(IconName::Close, 13., theme::muted()));
        // O recorte da GPUI é retangular: o andamento é o próprio fundo da pílula, partido em duas cores onde o áudio está.
        div().id(SharedString::from(format!("dictation-clip-{id}"))).flex_shrink_0().h(px(34.)).flex().items_center().rounded_full().border_1()
            .map(|el| if state.playing {
                let done = theme::composer_bg().blend(theme::accent().opacity(0.3));
                el.border_color(theme::accent()).bg(linear_gradient(90., linear_color_stop(done, share), linear_color_stop(base, share + 0.001)))
            } else { el.border_color(transparent_black()).bg(base) })
            .child(play).child(remove).into_any_element()
    }

    /// A versão do texto num menu só, no fim da linha. Com vários áudios, o título diz de qual.
    fn render_versions(&self, clip: &Clip, many: bool, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let (id, applied) = (clip.id, clip.applied().to_owned());
        let title = if many { format!("{} {}", tr("dictation_versions"), clip.number) } else { tr("dictation_versions") };
        let this = cx.entity().downgrade();
        let state = if clip.organizing { tr("dictation_cleaning") } else { style_label(&applied) };
        clear_button("dictation-version", cx).flex_shrink_0().h(px(34.)).px(px(6.)).rounded(px(8.)).disabled(busy || clip.organizing).loading(clip.organizing)
            .accessibility_label(format!("{title}: {state}"))
            .child(div().flex().items_center().gap(px(4.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::body_text()).whitespace_nowrap()
                .child(style_label(&applied)).child(chrome::small_icon(IconName::ChevronDown, 13., theme::body_text())))
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                ["cru", "limpar", "prosa", "briefing"].into_iter().fold(super::super::sidebar::menu_style(menu).label(title.clone()), |menu, version| {
                    let this = this.clone();
                    menu.item(PopupMenuItem::new(style_label(version)).checked(version == applied).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.change_version(id, version, window, cx));
                    }))
                })
            }).into_any_element()
    }

    fn render_clip_ask(&self, draft: &ClipDraft, clip: &Clip, cx: &mut Context<Self>) -> AnyElement {
        let id = clip.id;
        let title = remove_title(clip, draft.many());
        let segment = draft.field.segment(id);
        let typed = segment.is_some_and(|segment| segment.typed.iter().any(|span| !draft.field.text[span.clone()].trim().is_empty()));
        let hint = tr_shared(match (segment.is_some(), typed) {
            (false, _) => "dictation_remove_text_stays", (true, true) => "dictation_remove_typed", (true, false) => "dictation_remove_spoken",
        }, &[]);
        div().id("dictation-remove-ask").role(Role::Group).aria_label(title.clone()).rounded(px(14.)).bg(theme::hover()).px(px(12.)).py(px(10.))
            .flex().flex_col().gap(px(3.)).text_size(px(14.)).line_height(px(20.))
            .child(div().font_weight(FontWeight::BOLD).text_color(theme::text()).child(title))
            .child(div().text_color(theme::body_text()).child(hint))
            .child(div().mt(px(7.)).flex().flex_wrap().items_center().gap(px(6.))
                .when(segment.is_some(), |el| el.child(action("dictation-remove-both", theme::danger().opacity(0.24), theme::danger_text(), Some(IconName::Trash),
                    tr_shared("dictation_remove_both", &[]), cx).on_click(cx.listener(move |this, _, window, cx| this.drop_clip(id, true, window, cx)))))
                .child(action("dictation-remove-audio", theme::border_strong(), theme::text(), None, tr_shared("dictation_remove_audio_only", &[]), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.drop_clip(id, false, window, cx))))
                .child(action("dictation-remove-cancel", transparent_black(), theme::muted(), None, tr("cancel"), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.ask_clip(None, cx)))))
            .into_any_element()
    }
}

fn remove_title(clip: &Clip, many: bool) -> String {
    if many { tr_shared("dictation_remove_audio_n", &[("n", &clip.number.to_string())]) } else { tr_shared("dictation_remove_audio", &[]) }
}

pub(super) fn clear_button(id: impl Into<ElementId>, cx: &App) -> Button {
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover())).p_0()
}

/// Botão em pílula das ações do ditado, na cor dada.
pub(super) fn action(id: &'static str, fill: Hsla, ink: Hsla, icon: Option<IconName>, label: String, cx: &App) -> Button {
    let lit = fill.blend(theme::hover());
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(lit).active(lit))
        // A variante sozinha pinta o repouso a 20% da cor.
        .bg(fill).flex_shrink_0().h(px(32.)).px(px(13.)).rounded_full()
        .child(div().flex().items_center().gap(px(6.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(ink).whitespace_nowrap()
            .children(icon.map(|icon| chrome::small_icon(icon, 13., ink))).child(label))
}

/// Aviso com um botão, acima da linha dos áudios.
pub(super) fn note(text: String, button: Button) -> Div {
    div().flex().items_center().justify_between().gap(px(10.)).rounded(px(12.)).bg(theme::hover()).py(px(8.)).pl(px(12.)).pr(px(8.))
        .text_size(px(14.)).line_height(px(20.)).text_color(theme::body_text())
        .child(div().id("dictation-note").role(Role::Status).min_w_0().child(text)).child(button)
}

#[cfg(test)]
mod tests {
    use super::{Clip, Dictation, Mark, moved};
    use super::super::SendPreparation;
    use crate::{delivery::SessionKey, i18n::tr};
    use serde_json::json;

    fn key(name: &str) -> SessionKey { SessionKey { server: "http://m/".into(), name: name.into(), jsonl: "/a.jsonl".into() } }

    /// Um ditado que virou texto no fim do rascunho; devolve o id dele.
    fn dictate(state: &mut Dictation, key: &SessionKey, text: &str) -> u64 {
        state.seq += 1;
        *state.audio.lock().unwrap() = vec![0; 44 + 32_000 * 9];
        state.snapshot = Some(crate::api::DictationOptions { mode: "harness".into(), ..Default::default() });
        let now = state.clips.get(key).map(|draft| draft.field.text.clone()).unwrap_or_default();
        state.keep_clip(Some(key.clone()), &now, now.len()..now.len(), json!({"text": text, "raw": format!("é {text}"), "estilo_aplicado": "limpar"}), false);
        state.seq
    }

    /// O cru de um ditado no fim do rascunho, com o organizado ainda por vir.
    fn dictate_raw(state: &mut Dictation, key: &SessionKey, text: &str) -> u64 {
        state.seq += 1;
        state.snapshot = Some(crate::api::DictationOptions { mode: "harness".into(), ..Default::default() });
        let now = state.clips.get(key).map(|draft| draft.field.text.clone()).unwrap_or_default();
        state.keep_clip(Some(key.clone()), &now, now.len()..now.len(), json!({"text": text, "raw": text, "estilo_aplicado": "cru"}), true);
        state.seq
    }

    fn organized(text: &str, raw: &str) -> serde_json::Value { json!({"text": text, "raw": raw, "estilo_aplicado": "prosa"}) }

    fn numbers(clips: &[Clip]) -> Vec<usize> { clips.iter().map(|clip| clip.number).collect() }

    #[test]
    fn each_dictation_keeps_its_own_audio_and_number() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let first = dictate(&mut state, &x, "Um.");
        let second = dictate(&mut state, &x, "Dois.");
        dictate(&mut state, &x, "Três.");
        let draft = state.clips.get_mut(&x).unwrap();
        assert_eq!((draft.field.text.as_str(), numbers(&draft.clips)), ("Um. Dois. Três.", vec![1, 2, 3]));
        assert_eq!(draft.clips[0].seconds, Some(9.));
        assert!(draft.drop_clip(second, true).is_some());
        assert_eq!((draft.field.text.as_str(), numbers(&draft.clips)), ("Um. Três.", vec![1, 3]), "tirar não renumera");
        assert!(draft.restore().is_some());
        assert_eq!((draft.field.text.as_str(), numbers(&draft.clips)), ("Um. Dois. Três.", vec![1, 2, 3]));
        assert_eq!(draft.drop_clip(first, false), None, "só o áudio não mexe no campo");
        assert_eq!((draft.field.text.as_str(), numbers(&draft.clips)), ("Um. Dois. Três.", vec![2, 3]));
        assert!(draft.follow("Um. Dois. Três!") && draft.restore().is_none(), "o Desfazer vale até a próxima mudança");
        assert_eq!(numbers(&draft.clips), [2, 3]);
        assert!(state.audio.lock().unwrap().is_empty() && state.server_path.is_none(), "o próximo ditado começa vazio");
    }

    #[test]
    fn version_changes_only_its_own_untouched_segment() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let first = dictate(&mut state, &x, "Um.");
        let second = dictate(&mut state, &x, "Dois.");
        let draft = state.clips.get_mut(&x).unwrap();
        let raw = draft.clips[0].versions["cru"].clone();
        assert!(draft.swap_version(first, raw.clone()).unwrap().is_some());
        assert_eq!((draft.field.text.as_str(), draft.clips[0].applied()), ("é Um. Dois.", "cru"));
        draft.follow("é bem Um. Dois.");
        assert_eq!(draft.swap_version(first, raw.clone()), Err(tr("dictation_draft_changed")));
        assert_eq!((draft.field.text.as_str(), draft.clips[0].applied()), ("é bem Um. Dois.", "cru"));
        assert!(draft.swap_version(second, json!({"text": "2.", "raw": "é Dois.", "estilo_aplicado": "prosa"})).unwrap().is_some(), "o vizinho editado não prende este");
        assert_eq!(draft.field.text, "é bem Um. 2.");
        assert_eq!(draft.swap_version(99, raw), Ok(None), "tirado enquanto a versão vinha");
        assert_eq!(draft.versioned().map(|clip| clip.id), Some(second), "sem nenhum ouvido, a versão é do mais novo");
        draft.heard = Some(first);
        assert_eq!(draft.versioned().map(|clip| clip.id), Some(first));
    }

    #[test]
    fn organized_text_replaces_the_raw_one_and_leaves_what_was_typed_around_it() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let id = dictate_raw(&mut state, &x, "ela trava");
        assert!(state.organizing(&x));
        for typed in ["Oi: ela trava", "Oi: ela trava e some"] { state.clips.get_mut(&x).unwrap().follow(typed); }
        let value = organized("Ela trava muito.", "ela trava");
        assert_eq!(state.organized(id, &value), Some(x.clone()));
        let draft = state.clips.get_mut(&x).unwrap();
        assert_eq!(draft.field.text, "Oi: ela trava e some", "guardar a versão não mexe no texto");
        let (old, new) = draft.swap_version(id, value).unwrap().unwrap();
        assert_eq!((draft.field.text.as_str(), draft.clips[0].applied()), ("Oi: Ela trava muito. e some", "prosa"));
        assert_eq!([2, 13, 20, 7].map(|at| moved(at, &old, new.len())), [2, 20, 27, 20], "antes, fim do trecho, depois e dentro dele");
        assert!(!state.organizing(&x));
    }

    #[test]
    fn organized_text_never_enters_an_edited_segment_but_stays_as_a_version() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let id = dictate_raw(&mut state, &x, "ela trava");
        state.clips.get_mut(&x).unwrap().follow("ela não trava");
        assert!(!state.organizing(&x), "o Enviar não tem o que esperar");
        state.organized(id, &organized("Ela trava.", "ela trava"));
        let draft = &state.clips[&x];
        assert!(!draft.untouched(&draft.clips[0]) && !draft.clips[0].organizing);
        assert_eq!((draft.field.text.as_str(), draft.clips[0].applied()), ("ela não trava", "cru"));
        assert_eq!(draft.clips[0].versions["prosa"]["text"], "Ela trava.");
    }

    #[test]
    fn send_waits_for_the_organized_text_unless_the_segment_was_edited() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let owner = Some((1, "http://m/".to_owned(), "x".to_owned()));
        let id = dictate_raw(&mut state, &x, "ela trava");
        let waits = state.organizing(&x);
        assert_eq!(state.prepare_send(owner.clone(), "ela trava".into(), vec![], false, false, waits), SendPreparation::Wait);
        state.organized(id, &organized("Ela trava.", "ela trava"));
        assert!(state.complete_send(&owner, "ela trava", &[]).is_some() && !state.organizing(&x), "o organizado solta o envio");
        dictate_raw(&mut state, &x, "e some");
        let waits = state.organizing(&x);
        state.prepare_send(owner.clone(), "ela trava e some".into(), vec![], false, false, waits);
        state.clips.get_mut(&x).unwrap().follow("ela trava e nunca some");
        let waits = state.organizing(&x);
        assert_eq!(state.prepare_send(owner, "ela trava e nunca some".into(), vec![], false, false, waits), SendPreparation::Ready);
        assert!(!state.send_pending(), "o pedido antigo não sobra para o próximo resultado");
    }

    #[test]
    fn late_organized_text_reaches_only_its_own_dictation() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let first = dictate_raw(&mut state, &x, "um");
        let second = dictate_raw(&mut state, &x, "dois");
        let value = organized("Um.", "um");
        state.organized(first, &value);
        let draft = state.clips.get_mut(&x).unwrap();
        draft.drop_clip(second, true);
        assert!(draft.swap_version(first, value).unwrap().is_some());
        assert_eq!(draft.field.text, "Um.");
        assert!(draft.restore().is_some(), "o Desfazer do outro áudio continua valendo");
        assert_eq!(draft.field.text, "Um. dois");
        assert!(state.organizing(&x), "o segundo ainda espera o dele");
        state.send_clips(&x);
        assert_eq!(state.organized(second, &organized("Dois.", "dois")), None, "o que já saiu não muda");
        state.return_clips(&x, &x, "Um. dois");
        let back = &state.clips[&x];
        assert_eq!((back.field.text.as_str(), back.clips[1].versions["prosa"]["text"].as_str()), ("Um. dois", Some("Dois.")));
    }

    #[test]
    fn version_refuses_a_segment_with_another_dictation_inside() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let first = dictate(&mut state, &x, "a b c");
        state.seq += 1;
        let inner = state.seq;
        state.keep_clip(Some(x.clone()), "a b c", 2..3, json!({"text": "b"}), false);
        let draft = state.clips.get_mut(&x).unwrap();
        assert_eq!(draft.swap_version(first, json!({"text": "a"})), Err(tr("dictation_draft_changed")));
        assert_eq!((draft.field.text.as_str(), draft.field.segment(inner).unwrap().range.clone()), ("a b c", 2..3));
    }

    #[test]
    fn marks_follow_the_player_and_split_what_leaves_from_what_stays() {
        let (mut state, x) = (Dictation::default(), key("x"));
        dictate(&mut state, &x, "Um.");
        let second = dictate(&mut state, &x, "Olha a lista.");
        let draft = state.clips.get_mut(&x).unwrap();
        assert!(draft.marks(|_| false).is_empty());
        assert_eq!(draft.marks(|clip| clip.id == second), vec![(4..17, Mark::Playing)]);
        draft.follow("Um. Olha bem a lista.");
        draft.asking = Some(second);
        let marks: Vec<_> = draft.marks(|_| true).into_iter().map(|(range, mark)| (&draft.field.text[range], mark)).collect();
        assert_eq!(marks, [("Olha ", Mark::Leaves), ("bem ", Mark::Stays), ("a lista.", Mark::Leaves)]);
    }

    #[test]
    fn clips_leave_with_the_message_and_come_back_when_it_fails() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let first = dictate(&mut state, &x, "Um.");
        state.send_clips(&x);
        assert!(state.clips.is_empty());
        let newer = dictate(&mut state, &x, "Dois.");
        state.settle_clips(&x, "outra mensagem");
        state.return_clips(&x, &x, "Um.\nDois.");
        let draft = &state.clips[&x];
        assert_eq!(numbers(&draft.clips), [1, 2]);
        for (id, text) in [(first, "Um."), (newer, "Dois.")] { assert_eq!(&draft.field.text[draft.field.segment(id).unwrap().range.clone()], text); }
        state.send_clips(&x);
        state.settle_clips(&x, "Um.\nDois.");
        state.return_clips(&x, &x, "Um.\nDois.");
        assert!(state.clips.is_empty(), "entregue, não volta");
    }

    #[test]
    fn a_second_message_in_line_keeps_the_audio_of_the_first() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let ids: Vec<u64> = ["Um.", "Um. Dois.", "Três."].map(|text| { let id = dictate(&mut state, &x, text); state.send_clips(&x); id }).into();
        state.settle_clips(&x, "Três.");
        state.return_clips(&x, &x, "Um.\nUm. Dois.");
        let draft = &state.clips[&x];
        assert_eq!(numbers(&draft.clips), [1, 2]);
        assert_eq!([ids[0], ids[1]].map(|id| draft.field.segment(id).unwrap().range.clone()), [0..3, 4..13]);
        assert!(state.sent.is_empty());
    }

    #[test]
    fn a_message_in_flight_keeps_its_audio_when_the_transcript_changes() {
        let (mut state, x) = (Dictation::default(), key("x"));
        let next = SessionKey { jsonl: "/b.jsonl".into(), ..x.clone() };
        dictate(&mut state, &x, "Um.");
        state.send_clips(&x);
        state.move_sent(&x, &next);
        state.return_clips(&next, &next, "Um.");
        assert_eq!(numbers(&state.clips[&next].clips), [1]);
    }

    #[test]
    fn text_moved_to_the_end_of_another_draft_takes_its_audio() {
        let (mut state, closed, live) = (Dictation::default(), key("closed"), key("live"));
        let moved = dictate(&mut state, &closed, "Um.");
        let here = dictate(&mut state, &live, "Um. Dois.");
        state.adopt_clips(&closed, &live, "Um. Dois.\n\nUm.");
        let draft = &state.clips[&live];
        assert_eq!([here, moved].map(|id| draft.field.segment(id).unwrap().range.clone()), [0..9, 11..14]);
        assert!(!state.clips.contains_key(&closed));
    }

    #[test]
    fn draft_keeps_its_clips_in_another_session_and_through_a_new_transcript() {
        let (mut state, x, y) = (Dictation::default(), key("x"), key("y"));
        let id = dictate(&mut state, &x, "Um.");
        dictate(&mut state, &y, "Dois.");
        assert_eq!((state.clips[&x].clips.len(), state.clips[&y].clips.len()), (1, 1));
        let next = SessionKey { jsonl: "/b.jsonl".into(), ..x.clone() };
        state.move_clips(&x, &next);
        assert!(!state.clips.contains_key(&x));
        assert!(state.clips[&next].untouched(state.clips[&next].clip(id).unwrap()));
    }
}
