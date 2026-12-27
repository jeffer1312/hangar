//! Só para fotografar no build de debug: `HANGAR_DICTATION_DEMO=<estado>` monta o ditado da galeria na primeira conversa do
//! Claude, com textos e áudios falsos. Não abre o microfone; o áudio que "toca" é silêncio.
use super::*;

/// Os ditados do mock aprovado, com a duração em segundos.
const SPOKEN: [(&str, usize); 3] = [
    ("Confere a lista de tarefas da semana, porque ontem duas ficaram sem responsável.", 21),
    ("Depois separa as que dependem do servidor e as que são só da tela do celular.", 9),
    ("No fim, me avisa se alguma precisa de decisão minha.", 12),
];
const MAX: u64 = 10 * 60;
const STEP: Duration = Duration::from_millis(100);

/// Quanto a gravação do estado já tem; `None` nos que não gravam.
fn recorded(state: &str) -> Option<u64> {
    match state { "recording" | "limit-menu" => Some(42), "last-minute" => Some(9 * 60 + 12), _ => None }
}

impl Hangar {
    pub(in crate::app) fn dictation_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(state) = std::env::var("HANGAR_DICTATION_DEMO") else { return };
        if SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                match this.update_in(cx, |this, window, cx| this.dictation_demo_ready(window, cx)) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
            if this.update_in(cx, |this, window, cx| this.show_dictation_demo(&state, window, cx)).is_err() { return; }
            let mut menu = state == "limit-menu";
            loop {
                cx.background_executor().timer(STEP).await;
                let Ok(limit) = this.update_in(cx, |this, _, cx| this.hold_dictation_demo(&state, cx)) else { return };
                let Some(position) = limit.filter(|_| menu) else { continue };
                menu = false;
                // Fora do `update` do app: quem trata o clique o atualiza de novo.
                let _ = cx.update(|window, cx| {
                    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, modifiers, button, click_count: 1, first_mouse: false }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, modifiers, button, click_count: 1 }), cx);
                });
            }
        }).detach();
    }

    /// Abre a conversa e diz quando o microfone dela estaria pronto.
    fn dictation_demo_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.selected.is_none() {
            if let Some(session) = self.sessions.iter().find(|s| s.provider == "claude" && s.readable()).cloned() { self.select(session, window, cx); }
            return false;
        }
        self.dictation_ready(cx)
    }

    fn show_dictation_demo(&mut self, state: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.dictation.owner = self.dictation_owner(cx);
        self.dictation.target = self.open_dictation_target();
        self.dictation.snapshot = self.dictation_options(cx);
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        if recorded(state).is_some() {
            self.dictation.recorder = Some(Recorder { stream: None, failed: Default::default(), pcm: Default::default(),
                sampled: 0, last_signal: (0., 0.), last_pcm_at: None });
            self.dictation.max_seconds = MAX;
            self.dictation.bars = [0.2, 0.9, 0.35, 1., 0.5, 0.25, 0.8, 0.45, 0.95, 0.6].into_iter().collect();
            self.hold_dictation_demo(state, cx);
            cx.notify();
            return;
        }
        if state == "kept" {
            for seconds in [134, 48] {
                self.dictation.seq += 1;
                *self.dictation.audio.lock().unwrap() = wav(&vec![0; pcm_limit(seconds)]);
                let (key, voice) = (self.dictation_key().unwrap_or_else(crate::app::create::new_chat_key), self.dictation.new_clip());
                self.dictation.hold(key, voice);
            }
            cx.notify();
            return;
        }
        let stopped = state == "limit-stopped";
        if stopped { self.dictation.stopped_at = Some(MAX); }
        let spoken = if stopped { vec![(SPOKEN[0].0, MAX as usize)] } else { SPOKEN.to_vec() };
        let ids: Vec<u64> = spoken.into_iter().map(|(text, seconds)| {
            self.dictation.seq += 1;
            *self.dictation.audio.lock().unwrap() = wav(&vec![0; pcm_limit(seconds as u64)]);
            let draft = self.composer.read(cx).value().to_string();
            let value = json!({"text": text, "raw": text, "estilo_aplicado": "limpar"});
            let splice = self.dictation.keep_clip(self.dictation_key(), &draft, draft.len()..draft.len(), value, false);
            self.splice_composer(splice, window, cx);
            self.dictation.seq
        }).collect();
        match state {
            "audios" => self.play_clip(ids[1], cx),
            "remove" => {
                let edited = self.composer.read(cx).value().replace("do servidor e as", "do servidor (menos a do login) e as");
                self.composer.update(cx, |input, cx| input.set_value(edited, window, cx));
                self.follow_dictation(cx);
                self.ask_clip(Some(ids[1]), cx);
            }
            "undo" => self.drop_clip(ids[1], true, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Segura o relógio da gravação e o áudio que toca no ponto da foto. Devolve onde está o limite na pílula.
    fn hold_dictation_demo(&mut self, state: &str, cx: &mut Context<Self>) -> Option<Point<Pixels>> {
        if let Some(seconds) = recorded(state) {
            self.dictation.started = Instant::now().checked_sub(Duration::from_secs(seconds));
            // A pílula fica centrada acima do compositor, e o limite cai à direita do meio dela.
            return popup::anchor_peek(crate::tour::anchors::COMPOSER)
                .map(|composer| point(composer.center().x + px(84.), composer.origin.y - px(PILL_GAP + PILL_HEIGHT / 2.)));
        }
        if state == "audios" && let Some(player) = self.clip_draft().and_then(|draft| draft.clips.get(1)).map(Clip::player) {
            self.seek_audio(&player, 0.5, cx);
        }
        None
    }
}
