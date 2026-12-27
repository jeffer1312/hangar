//! A fala que não virou texto: fica numa linha do campo, repete, vai na mensagem como áudio ou é apagada com Desfazer.
use super::*;
use super::clips::{Clip, action, clear_button, note};
use super::keep::Found;
use crate::app::{create::new_chat_key, assistant::assistant_key};

/// Quanto tempo vale o Desfazer de uma fala apagada.
const UNDO: Duration = Duration::from_secs(10);
/// Os ids das falas achadas na abertura, longe dos `seq` dos ditados desta execução.
const FOUND_IDS: u64 = 1 << 40;

/// As falas à espera num campo.
#[derive(Default)]
pub(super) struct Waiting { pub(super) voices: Vec<Clip>, undo: Option<Clip> }

/// O campo do pedido da Bancada; nenhuma sessão tem servidor vazio.
pub(in crate::app) fn bench_key() -> SessionKey { SessionKey { server: String::new(), name: "bench-request".into(), jsonl: String::new() } }

/// O pedido que acompanha a fala mandada como anexo: o mesmo do celular, que a reconhece por ele.
pub(in crate::app) fn voice_request(seconds: Option<f64>) -> String {
    match seconds {
        Some(seconds) => tr_shared("dictation_audio_request_time", &[("time", &crate::audio::clock(seconds.round()))]),
        None => tr_shared("dictation_audio_request", &[]),
    }
}

/// Sem resposta da máquina, repetir na hora falharia igual.
pub(super) fn unanswered(error: &Failure) -> bool { error.status.is_none() && (error.uncertain || error.detail == "network_error") }

impl Clip {
    fn at(self, key: &SessionKey) -> Self {
        if let Some(kept) = &self.kept && let old = kept.record() && old.key() != *key {
            // Na mesma máquina é a mesma conversa com outro nome ou transcript.
            let life = old.life.filter(|_| old.server == key.server);
            kept.set(|record| *record = super::keep::Record { silent: old.silent, ..super::keep::Record::at(key, life) });
        }
        self
    }
}

impl Dictation {
    /// Há fala gravada no ditado em curso; o arquivo anexado é da pessoa e já está guardado com ela.
    fn has_voice(&self) -> bool { self.file_name.is_none() && !self.audio.lock().unwrap().is_empty() }

    /// Tira a fala do ditado em curso, parando a gravação. A repetida já está na linha dela.
    pub(super) fn take_voice(&mut self) -> Option<Clip> {
        if let Some(recorder) = self.recorder.take() {
            if let Some(kept) = &self.kept { kept.finish(); }
            *self.audio.lock().unwrap() = recorder.finish().unwrap_or_default();
        }
        (self.retrying.is_none() && self.has_voice()).then(|| self.new_clip())
    }

    pub(in crate::app) fn hold(&mut self, key: SessionKey, voice: Clip) {
        let voice = voice.at(&key);
        if let Some(kept) = voice.kept.as_ref().filter(|kept| kept.record().text.is_some()) { kept.set(|record| record.text = None); }
        self.waiting.entry(key).or_default().voices.push(voice);
    }

    pub(super) fn voice(&mut self, id: u64) -> Option<&mut Clip> {
        self.waiting.values_mut().flat_map(|waiting| &mut waiting.voices).find(|voice| voice.id == id)
    }

    fn take_waiting(&mut self, id: u64) -> Option<Clip> {
        self.waiting.values_mut().find_map(|waiting| {
            let index = waiting.voices.iter().position(|voice| voice.id == id)?;
            Some(waiting.voices.remove(index))
        })
    }

    /// A fala virou texto: sai da linha, e o arquivo segue com o texto.
    pub(super) fn spoken_voice(&mut self, id: u64) { self.kept = self.take_waiting(id).and_then(|voice| voice.kept); }

    /// A repetição falhou: a fala lembra onde ficou o anexo dela, e a da conversa encerrada muda para `moved`.
    fn retry_failed(&mut self, id: u64, moved: Option<SessionKey>) {
        let path = self.server_path.clone();
        if let Some(voice) = self.voice(id) { voice.server_path = path; }
        if let Some(key) = moved && let Some(voice) = self.take_waiting(id) { self.hold(key, voice); }
    }

    /// Há fala que o Enviar de `key` leva.
    pub(in crate::app) fn sendable(&self, key: &SessionKey) -> bool {
        *key != assistant_key() && self.waiting.get(key).is_some_and(|waiting| waiting.voices.iter().any(|voice| !voice.silent))
    }

    /// Os campos que guardam áudio.
    pub(in crate::app) fn field_keys(&self) -> impl Iterator<Item = &SessionKey> { self.clips.keys().chain(self.waiting.keys()).chain(self.sent.keys()) }

    pub(in crate::app) fn take_sendable(&mut self, key: &SessionKey) -> Vec<Clip> {
        if *key == assistant_key() { return Vec::new(); }
        self.waiting.get_mut(key).map(|waiting| waiting.voices.extract_if(.., |voice| !voice.silent).collect()).unwrap_or_default()
    }

    /// As falas de `from` passam a ser de `to`, com as que já estavam lá.
    pub(in crate::app) fn move_voices(&mut self, from: &SessionKey, to: &SessionKey) {
        if from == to { return; }
        let Some(moved) = self.waiting.remove(from) else { return };
        for voice in moved.voices { self.hold(to.clone(), voice); }
        if let Some(undo) = moved.undo {
            let undo = undo.at(to);
            if let Some(before) = self.waiting.entry(to.clone()).or_default().undo.replace(undo) { before.forget(); }
        }
    }

    /// Apagada pela pessoa: só o fim do Desfazer a tira do disco.
    fn discard(&mut self, key: SessionKey, voice: Clip) {
        if let Some(before) = self.waiting.entry(key).or_default().undo.replace(voice) { before.forget(); }
    }

    fn end_discard(&mut self, id: u64) {
        for waiting in self.waiting.values_mut() {
            if let Some(gone) = waiting.undo.take_if(|voice| voice.id == id) { gone.forget(); }
        }
    }

    fn restore_voice(&mut self, key: &SessionKey) {
        let Some(waiting) = self.waiting.get_mut(key) else { return };
        waiting.voices.extend(waiting.undo.take());
        waiting.voices.sort_by_key(|voice| voice.id);
    }
}

impl Hangar {
    /// Onde fica a fala do campo à vista.
    pub(super) fn voice_key(&self) -> Option<SessionKey> {
        if self.assistant_dictation() { return Some(assistant_key()); }
        if self.bench_dictation() { return Some(bench_key()); }
        self.dictation_key().or_else(|| self.composer_key())
    }

    /// A transcrição não deu texto. `false`: não há fala gravada, e a falha aparece como sempre.
    pub(super) fn keep_failed(&mut self, place: &Place, result: &Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dictation.has_voice() { return false; }
        (self.dictation.request, self.dictation.started, self.dictation.level) = (None, None, 0.);
        self.dictation.bars.clear();
        // A resposta HTTP pode citar a fala: dela só o status e o código vão ao log.
        crate::log_line(&match result {
            Ok(_) => "ditado: a transcrição não achou fala; o áudio ficou guardado".to_owned(),
            Err(error) => format!("ditado: a transcrição falhou e o áudio ficou guardado (status {:?}, código {:?})", error.status, error.code),
        });
        let silent = result.is_ok();
        let here = *place == Place::Open;
        let key = match place {
            Place::Open => self.voice_key().unwrap_or_else(new_chat_key),
            Place::Away(key) => key.clone(),
            Place::Gone => new_chat_key(),
        };
        // O "de novo" espera a subida em voo em vez de mandar o áudio outra vez.
        let upload = self.dictation.upload.as_ref().map(|upload| Upload { id: upload.id, done: upload.done.clone() });
        let id = match self.dictation.retrying {
            Some(id) => {
                self.dictation.retry_failed(id, (*place == Place::Gone).then(|| key.clone()));
                id
            }
            None => {
                let voice = self.dictation.new_clip();
                let id = voice.id;
                self.dictation.hold(key.clone(), voice);
                id
            }
        };
        if let Some(voice) = self.dictation.voice(id) && voice.silent != silent {
            voice.silent = silent;
            if let Some(kept) = &voice.kept { kept.set(|record| record.silent = silent); }
        }
        let once_more = self.dictation.retrying.is_none() && *place != Place::Gone && result.as_ref().is_err_and(|error| !unanswered(error));
        if once_more {
            self.dictation.upload = upload;
            if self.transcribe_voice(&key, id, cx) { return true; }
        }
        // Só o campo de uma pergunta mostra a falha: a linha do áudio fica no compositor, fora da vista dele.
        let asked = self.dictation.field.take().filter(|_| self.dictation.target.is_some());
        let intent = if here && self.send_waits_here(cx) { Some(self.take_send(cx)) } else { None };
        let session = self.dictation.target.as_ref().map(|target| target.key.name.clone()).unwrap_or_default();
        self.cancel_dictation();
        let shown = match result { Ok(_) => tr("dictation_empty_text"), Err(error) => Self::dictation_failure(error) };
        match place {
            Place::Away(_) => window.push_notification(Notification::warning(tr("dictation_failed_away").replace("{session}", &session)
                .replace("{error}", shown.trim_end_matches('.'))), cx),
            Place::Gone => window.push_notification(Notification::warning(tr("dictation_target_gone").replace("{session}", &session)), cx),
            // Sem serviço configurado, repetir nunca resolve: o aviso diz o que fazer.
            Place::Open if result.as_ref().is_err_and(|error| error.status == Some(503)) && asked.is_none() =>
                window.push_notification(Notification::warning(shown.clone()), cx),
            Place::Open => {}
        }
        if asked.is_some() { (self.dictation.failed_field, self.dictation.result_error) = (asked, Some(shown)); }
        match intent {
            Some(Some(intent)) => self.submit_as(intent.steer, false, intent.queue_only, window, cx),
            Some(None) => self.dictation.error = Some(tr("dictation_send_changed")),
            None => {}
        }
        self.next_voice(cx);
        cx.notify();
        true
    }

    /// Transcreve de novo a fala `id`. A repetição sozinha segue o ditado que falhou; a pedida, o campo à vista.
    fn transcribe_voice(&mut self, key: &SessionKey, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(voice) = self.dictation.waiting.get(key).and_then(|waiting| waiting.voices.iter().find(|voice| voice.id == id)).cloned() else { return false };
        if self.dictation.owner.is_none() {
            let options = voice.snapshot.clone().or_else(|| self.dictation_options(cx));
            if options.is_none() || !self.dictation_ready(cx) { return false; }
            self.dictation.snapshot = options;
            self.dictation.snapshot_style = voice.style.or_else(|| self.dictation.style(self.connection));
            (self.dictation.owner, self.dictation.target) = (self.dictation_owner(cx), self.open_dictation_target());
            self.dictation.field = self.assistant_dictation_field().or_else(|| self.bench_ask_field());
        }
        self.dictation.audio = voice.audio.clone();
        self.dictation.server_path = voice.server_path.clone();
        (self.dictation.retrying, self.dictation.home) = (Some(id), Some(key.clone()));
        self.send_again(cx);
        self.dictation.request.is_some()
    }

    fn retry_voices(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        if self.dictation.request.is_some() || self.dictation.recorder.is_some() { return; }
        let Some(waiting) = self.dictation.waiting.get(key) else { return };
        self.dictation.again = waiting.voices.iter().map(|voice| voice.id).collect();
        // Um arquivo anexado que falhou ainda ocupa o ditado.
        self.cancel_dictation();
        self.next_voice(cx);
        cx.notify();
    }

    /// Um microfone e um pedido por vez: as falas repetem em fila, no campo em que a pessoa pediu.
    pub(super) fn next_voice(&mut self, cx: &mut Context<Self>) {
        if self.dictation.again.is_empty() || self.dictation.request.is_some() || self.dictation.recorder.is_some() { return; }
        let Some(key) = self.voice_key() else { self.dictation.again.clear(); return };
        while let Some(id) = self.dictation.again.pop_front() {
            // Quem acabou de virar texto deixou o dono dele no ditado.
            (self.dictation.owner, self.dictation.target) = (None, None);
            if self.transcribe_voice(&key, id, cx) { return; }
        }
    }

    fn drop_voice(&mut self, key: &SessionKey, id: u64, cx: &mut Context<Self>) {
        if self.dictation.retrying == Some(id) { return; }
        let Some(waiting) = self.dictation.waiting.get_mut(key) else { return };
        let Some(index) = waiting.voices.iter().position(|voice| voice.id == id) else { return };
        let voice = waiting.voices.remove(index);
        self.stop_audio(&format!("dictation:{id}"));
        self.discard_voice(key.clone(), voice, cx);
    }

    pub(in crate::app) fn discard_voice(&mut self, key: SessionKey, voice: Clip, cx: &mut Context<Self>) {
        let id = voice.id;
        self.dictation.discard(key, voice);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO).await;
            let _ = this.update(cx, |this, cx| { this.dictation.end_discard(id); cx.notify(); });
        }).detach();
        cx.notify();
    }

    /// A pessoa desistiu do ditado em curso: a fala sai, com Desfazer.
    pub(super) fn discard_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.revising.is_none() && let Some(key) = self.dictation.home.clone() && let Some(voice) = self.dictation.take_voice() {
            self.discard_voice(key, voice, cx);
        }
        self.cancel_dictation();
    }

    /// O ditado perdeu a tela dele: a fala espera lá.
    pub(super) fn shelve_dictation(&mut self) {
        if self.dictation.revising.is_none() && let Some(key) = self.dictation.home.clone() && let Some(voice) = self.dictation.take_voice() {
            self.dictation.hold(key, voice);
        }
        self.cancel_dictation();
    }

    /// As falas à espera viram anexos da mensagem de `key`; `return_voices` as devolve se ela não sair.
    pub(in crate::app) fn attach_voices(&mut self, key: &SessionKey) {
        for voice in self.dictation.take_sendable(key) {
            let bytes = Arc::new(voice.bytes());
            self.attachments.entry(key.clone()).or_default().push(Attachment { id: u64::MAX - voice.id, name: "ditado.wav".into(), bytes, image: None,
                state: AttachState::Waiting, upload: None, sent: None, voice: Some(voice) });
        }
    }

    pub(super) fn return_voices(&mut self, cx: &App) {
        if !self.attachments.values().flatten().any(|attachment| attachment.voice.is_some()) { return; }
        let creating = self.opening.is_some() || self.new_chat.as_ref().is_some_and(|view| view.read(cx).creating);
        // Incerto, a mensagem ainda pode aparecer na conversa: a fala fica com ela, como os outros anexos.
        let keys: Vec<SessionKey> = self.attachments.keys().filter(|key| !self.uploading.contains_key(key) && !self.delivery.pending(key)
            && !matches!(self.delivery.outcome(key), Some(crate::delivery::SendOutcome::Uncertain))
            && !(creating && **key == new_chat_key())).cloned().collect();
        for key in keys {
            self.unattach_voices(&key, &key);
        }
    }

    /// As falas nos anexos de `from` esperam em `to`.
    pub(in crate::app) fn unattach_voices(&mut self, from: &SessionKey, to: &SessionKey) {
        let Some(list) = self.attachments.get_mut(from) else { return };
        let voices: Vec<Clip> = list.extract_if(.., |attachment| attachment.voice.is_some()).filter_map(|attachment| attachment.voice).collect();
        if list.is_empty() && !voices.is_empty() { self.attachments.remove(from); }
        for voice in voices { self.dictation.hold(to.clone(), voice); }
    }

    /// A conversa mudou de nome ou de transcript fora da tela: as falas dela vão junto. Encerrada, esperam a tela de nova
    /// conversa abrir, porque uma religação some da lista por um instante.
    pub(super) fn follow_waiting(&mut self) {
        if self.dictation.waiting.is_empty() { return; }
        let (shown, new_chat) = (self.composer_key(), new_chat_key());
        let moves: Vec<(SessionKey, SessionKey)> = self.dictation.waiting.iter().filter(|(key, _)| Some(*key) != shown.as_ref()).filter_map(|(key, waiting)| {
            let life = waiting.voices.first()?.kept.as_ref().and_then(|kept| kept.record().life);
            let now = self.found_key(&super::keep::Record::at(key, life), 0)?;
            (now != *key && (now != new_chat || shown.as_ref() == Some(&now))).then(|| (key.clone(), now))
        }).collect();
        for (from, to) in moves { self.dictation.move_voices(&from, &to); }
    }

    /// Procura as falas dos apps que fecharam e as põe no campo de cada uma, esperando a lista da máquina dela.
    pub(super) fn find_kept_voices(window: &Window, cx: &mut Context<Self>) {
        let Some(base) = appearance::dir().map(|dir| dir.join("dictation")) else { return };
        let (keep, _) = super::keep::Keep::open(base);
        cx.spawn_in(window, async move |this, cx| {
            if this.update(cx, |this, _| this.dictation.keep = Some(keep.clone())).is_err() { return; }
            let (mut found, mut ids): (Vec<Found>, _) = (Vec::new(), FOUND_IDS..);
            // O app que se atualiza ainda está de pé quando o novo abre; outro app aberto de propósito fica com as dele.
            for tick in 0u32.. {
                let mut open = false;
                if tick < 30 {
                    let keep = keep.clone();
                    match cx.background_executor().spawn(async move { keep.adopt() }).await {
                        Ok((more, left)) => { found.extend(more); open = left; }
                        Err(error) => crate::log_line(&format!("ditado: não deu para procurar falas guardadas: {error}")),
                    }
                }
                if found.is_empty() && !open { return; }
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let left = this.update_in(cx, |this, window, cx| {
                    std::mem::take(&mut found).into_iter().filter_map(|speech| this.place_found(speech, tick, &mut ids, window, cx)).collect()
                });
                match left { Ok(left) => found = left, Err(_) => return }
            }
        }).detach();
    }

    /// O campo de agora da conversa que falou: o nome e o transcript podem ter mudado, a vida não. `None`: a lista da máquina
    /// ainda não disse. Conversa encerrada: a nova conversa.
    fn found_key(&self, record: &super::keep::Record, tick: u32) -> Option<SessionKey> {
        let key = record.key();
        if key.server.is_empty() { return Some(key); }
        let machine = servers::norm(&key.server);
        if !self.is_active_key(&machine) && self.server_entry(&machine).is_none() { return Some(new_chat_key()); }
        let known = self.list_fresh(&machine) || tick > 15 && self.trusted_sessions(&machine).is_some();
        if !known { return None; }
        let list = self.sessions_of(&machine).iter().chain(self.linked.of(&key.server));
        // Antes do histórico a chave leva a vida; depois de religar a máquina a vida é outra e o transcript é o mesmo.
        let life = record.life.as_deref().or_else(|| key.jsonl.strip_prefix("opening:"));
        let session = same_session(&key, life, list.clone()).or_else(|| list.clone().find(|session| session.jsonl.as_deref() == Some(key.jsonl.as_str())));
        match session { Some(session) => SessionKey::for_open_chat(&key.server, session), None => Some(new_chat_key()) }
    }

    fn place_found(&mut self, speech: Found, tick: u32, ids: &mut std::ops::RangeFrom<u64>, window: &mut Window, cx: &mut Context<Self>) -> Option<Found> {
        let record = speech.kept.record();
        let Some(key) = self.found_key(&record, tick) else { return Some(speech) };
        let voice = Clip::found(ids.next()?, speech.audio, speech.kept, record.silent);
        match record.text.filter(|_| key != assistant_key() && key != bench_key()) {
            Some(text) => {
                let here = self.dictation_key().as_ref() == Some(&key);
                let draft = self.dictated_draft(&key, here, cx);
                let splice = self.dictation.place_clip(voice.at(&key), Some(key.clone()), &draft, draft.len()..draft.len(), text, false);
                if here { self.splice_composer(splice, window, cx); }
                else if let Some(clips) = self.dictation.clips.get(&key) { self.drafts.insert(key, clips.field.text.clone()); }
            }
            None => self.dictation.hold(key, voice),
        }
        cx.notify();
        None
    }

    /// A linha das falas de `key`: as pílulas, o que acontece com elas e o "De novo"; apagada, o Desfazer.
    pub(in crate::app) fn render_voices(&self, key: &SessionKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = self.dictation.waiting.get(key)?;
        let undo = waiting.undo.as_ref().map(|_| {
            let key = key.clone();
            note(tr_shared("dictation_audio_deleted", &[]), action("dictation-voice-undo", theme::border_strong(), theme::text(), Some(IconName::Undo2), tr_shared("comum_desfazer", &[]), cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.dictation.restore_voice(&key); cx.notify(); })))
        });
        let (many, busy) = (waiting.voices.len() > 1, self.dictation.recorder.is_some() || self.dictation.request.is_some());
        let retrying = self.dictation.retrying.is_some_and(|id| waiting.voices.iter().any(|voice| voice.id == id));
        // A conversa fechada só manda texto ao retomar.
        let goes = self.dictation.sendable(key) && !(self.selected.is_none() && self.reopen.is_some());
        let label = tr_shared(if retrying { "dictation_retrying" } else if goes { "dictation_goes_as_audio" } else { "dictation_audio_kept" }, &[]);
        let row = (!waiting.voices.is_empty()).then(|| {
            let (again, pills) = (key.clone(), waiting.voices.iter().enumerate().map(|(index, voice)| {
                let key = key.clone();
                let id = voice.id;
                self.render_clip(&voice.clone().numbered(index + 1), many, cx.listener(move |this, _, _, cx| this.drop_voice(&key, id, cx)), cx)
            }).collect::<Vec<_>>());
            div().flex().items_center().gap(px(8.)).h(px(36.)).text_size(px(14.)).text_color(theme::body_text())
                .child(div().id("dictation-voices").role(Role::Group).min_w_0().flex().items_center().gap(px(6.)).overflow_x_scroll().children(pills))
                .when(retrying, |el| el.child(chrome::Spinner::new("dictation-voice-retrying", IconName::LoaderCircle, px(14.), theme::accent())))
                .child(div().id("dictation-voice-status").role(Role::Status).aria_label(label.clone()).flex_1().min_w_0().truncate().child(label))
                .when(!retrying, |el| el.child(clear_button("dictation-voice-again", cx).flex_shrink_0().h(px(34.)).px(px(6.)).rounded(px(8.))
                    .disabled(busy || !self.dictation_ready(cx)).accessibility_label(tr("dictation_again"))
                    .child(div().flex().items_center().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::body_text()).whitespace_nowrap()
                        .child(chrome::small_icon(IconName::RotateCcw, 13., theme::body_text())).child(tr("dictation_voice_again")))
                    .on_click(cx.listener(move |this, _, _, cx| this.retry_voices(&again, cx)))))
        });
        let failed = waiting.voices.iter().find_map(|voice| self.audio_state(&voice.player()).error)
            .map(|error| div().text_sm().text_color(theme::danger_text()).child(tr("audio_failed").replace("{error}", &error)));
        (undo.is_some() || row.is_some()).then(|| div().flex().flex_col().gap(px(8.)).children(undo).children(row).children(failed).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Dictation, bench_key, voice_request};
    use super::super::keep::{Keep, Record};
    use crate::{app::assistant::assistant_key, delivery::SessionKey};
    use serde_json::json;
    use std::{path::Path, sync::{Arc, Mutex}, thread::JoinHandle};

    fn key(name: &str) -> SessionKey { SessionKey { server: "http://m/".into(), name: name.into(), jsonl: format!("/{name}.jsonl") } }

    /// O ditado de um app aberto agora, com a pasta das falas em `base`.
    fn open(base: &Path) -> (Dictation, JoinHandle<()>) {
        let (keep, worker) = Keep::open(base.into());
        let mut state = Dictation::default();
        state.keep = Some(keep);
        (state, worker)
    }

    /// Grava e para em `key`; a fala fica no ditado em curso.
    fn speak(state: &mut Dictation, key: &SessionKey) {
        state.seq += 1;
        let kept = state.keep.as_ref().unwrap().start(Record::at(key, Some("k:1".into())), Arc::new(Mutex::new(vec![1; 32_000])));
        kept.finish();
        (state.kept, state.home) = (Some(kept), Some(key.clone()));
        *state.audio.lock().unwrap() = super::super::wav(&[1; 32_000]);
    }

    /// A transcrição falhou de vez: a fala espera em `key`.
    fn fail(state: &mut Dictation, key: &SessionKey) -> u64 {
        let voice = state.take_voice().expect("há fala");
        let id = voice.id;
        state.hold(key.clone(), voice);
        state.cancel();
        id
    }

    /// Fecha o app e devolve os registros que o seguinte acha.
    fn reopen(state: Dictation, worker: JoinHandle<()>, base: &Path) -> Vec<Record> {
        drop(state);
        worker.join().unwrap();
        let (keep, worker) = Keep::open(base.into());
        let records = keep.adopt().unwrap().0.iter().map(|found| found.kept.record()).collect();
        drop(keep);
        worker.join().unwrap();
        records
    }

    #[test]
    fn failed_speech_survives_another_recording_and_the_app_closing() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let x = key("x");
        speak(&mut state, &x);
        let first = fail(&mut state, &x);
        speak(&mut state, &x);
        let second = fail(&mut state, &x);
        assert_eq!(state.waiting[&x].voices.iter().map(|voice| (voice.id, voice.seconds())).collect::<Vec<_>>(), [(first, Some(1.)), (second, Some(1.))]);
        // A terceira ainda gravava quando o app fechou.
        speak(&mut state, &x);
        assert_eq!(reopen(state, worker, base.path()).len(), 3);
    }

    #[test]
    fn speech_leaves_the_disk_only_with_the_message_or_after_the_undo() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let (x, y) = (key("x"), key("y"));
        speak(&mut state, &x);
        fail(&mut state, &x);
        for voice in state.take_sendable(&x) { voice.forget(); }
        speak(&mut state, &y);
        let voice = state.take_voice().unwrap();
        let id = voice.id;
        state.discard(y.clone(), voice);
        state.restore_voice(&y);
        assert_eq!(state.waiting[&y].voices[0].id, id, "Desfazer devolve à linha");
        state.end_discard(id);
        let voice = state.waiting.get_mut(&y).unwrap().voices.remove(0);
        state.discard(y.clone(), voice);
        state.end_discard(id);
        speak(&mut state, &x);
        state.keep_clip(Some(x.clone()), "", 0..0, json!({"text": "oi"}), false);
        state.send_clips(&x);
        state.settle_clips(&x, "oi");
        assert!(reopen(state, worker, base.path()).is_empty());
    }

    #[test]
    fn text_waiting_in_the_field_comes_back_with_its_audio() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let x = key("x");
        speak(&mut state, &x);
        state.keep_clip(Some(x.clone()), "", 0..0, json!({"text": "oi"}), false);
        state.send_clips(&x);
        let records = reopen(state, worker, base.path());
        assert_eq!(records.iter().map(|record| (record.key(), record.text.as_ref().unwrap()["text"].as_str())).collect::<Vec<_>>(), [(x, Some("oi"))]);
    }

    #[test]
    fn removed_audio_leaves_the_disk_when_its_undo_ends() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let x = key("x");
        for text in ["Um.", "Dois."] {
            speak(&mut state, &x);
            let now = state.clips.get(&x).map(|draft| draft.field.text.clone()).unwrap_or_default();
            state.keep_clip(Some(x.clone()), &now, now.len()..now.len(), json!({"text": text}), false);
        }
        let first = state.clips[&x].clips[0].id;
        let draft = state.clips.get_mut(&x).unwrap();
        draft.drop_clip(first, true);
        draft.follow("Dois. E mais.");
        let records = reopen(state, worker, base.path());
        assert_eq!(records.iter().map(|record| record.text.as_ref().unwrap()["text"].as_str()).collect::<Vec<_>>(), [Some("Dois.")]);
    }

    #[test]
    fn silence_and_the_assistant_never_go_by_themselves() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let x = key("x");
        for (key, silent) in [(x.clone(), true), (assistant_key(), false), (bench_key(), false)] {
            speak(&mut state, &key);
            let id = fail(&mut state, &key);
            state.voice(id).unwrap().silent = silent;
        }
        assert_eq!([&x, &assistant_key(), &bench_key()].map(|key| state.sendable(key)), [false, false, true]);
        assert!(state.take_sendable(&x).is_empty() && state.waiting[&x].voices.len() == 1);
        assert_eq!(reopen(state, worker, base.path()).len(), 3);
    }

    #[test]
    fn speech_follows_the_field_to_the_session_that_was_born() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let (new_chat, x) = (crate::app::create::new_chat_key(), key("x"));
        speak(&mut state, &new_chat);
        fail(&mut state, &new_chat);
        state.move_voices(&new_chat, &x);
        assert!(state.sendable(&x) && !state.sendable(&new_chat));
        // A outra sessão mudou de nome: a vida continua a dela, para a próxima mudança também a achar.
        let (y, renamed) = (key("y"), key("z"));
        speak(&mut state, &y);
        fail(&mut state, &y);
        state.move_voices(&y, &renamed);
        let records = reopen(state, worker, base.path());
        assert_eq!(records.iter().map(|record| (record.key(), record.life.as_deref())).collect::<Vec<_>>(), [(x, None), (renamed, Some("k:1"))]);
    }

    #[test]
    fn assistant_speech_whose_message_failed_waits_in_its_row() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        for text in ["Um.", "Dois."] {
            speak(&mut state, &assistant_key());
            let clip = state.new_clip().written(json!({"text": text}));
            state.assistant_spoken.push(clip);
        }
        state.return_assistant_speech("Dois. E mais.");
        assert_eq!((state.waiting[&assistant_key()].voices.len(), state.assistant_spoken.len()), (1, 1));
        let records = reopen(state, worker, base.path());
        assert_eq!(records.iter().map(|record| record.text.as_ref().and_then(|value| value["text"].as_str())).collect::<Vec<_>>(), [None, Some("Dois.")]);
    }

    #[test]
    fn retry_that_failed_after_the_session_ended_waits_in_the_new_chat() {
        let base = tempfile::tempdir().unwrap();
        let (mut state, worker) = open(base.path());
        let (x, new_chat) = (key("x"), crate::app::create::new_chat_key());
        speak(&mut state, &x);
        let id = fail(&mut state, &x);
        state.server_path = Some("/u/1-ditado.wav".into());
        state.retry_failed(id, Some(new_chat.clone()));
        assert_eq!(state.waiting[&new_chat].voices[0].server_path.as_deref(), Some("/u/1-ditado.wav"), "o anexo que subiu não sobe de novo");
        assert_eq!(reopen(state, worker, base.path()).iter().map(Record::key).collect::<Vec<_>>(), [new_chat]);
    }

    /// O pedido vai depois do caminho: o agente o recebe e a bolha mostra só o áudio.
    #[test]
    fn request_travels_with_the_audio_and_out_of_the_bubble() {
        let up = |path: &str| serde_json::from_value::<crate::api::dto::Uploaded>(json!({"path": path})).unwrap();
        let sent = crate::app::sent_upload(up("/u/1-ditado.wav"), Some(voice_request(Some(134.))));
        let message = crate::composer::compose_prompt("", &[(false, sent), (false, up("/u/2-nota.txt"))], str::to_owned);
        assert!(message.contains(&voice_request(Some(134.))) && message.contains("2:14"));
        let marked = crate::composer::parse_marked(&message).unwrap();
        assert_eq!((marked.caption.as_str(), marked.files), ("", vec![(false, "1-ditado.wav".to_owned()), (false, "2-nota.txt".to_owned())]));
    }
}
