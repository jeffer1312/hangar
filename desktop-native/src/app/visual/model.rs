//! Contas sem tela dos prints de antes e depois: a leitura da rota `visual`, o texto da porcentagem e dos tamanhos, o
//! endereço curto, o interruptor da conversa, a máscara arrastada e o turno de cada par na conversa.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Retângulo em pixels do print.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub(in crate::app) struct Rect { pub(in crate::app) x: u32, pub(in crate::app) y: u32, pub(in crate::app) w: u32, pub(in crate::app) h: u32 }

/// Um par de prints: o de antes da primeira edição do turno e o do fim dele.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub(in crate::app) struct Pair {
    pub(in crate::app) id: String,
    #[serde(default)] pub(in crate::app) url: String,
    /// `auto` (tirado pelo Hangar, com a diferença devolvida ao agente) ou `tool`.
    #[serde(default)] pub(in crate::app) source: String,
    /// Hora do print de antes, em ms.
    #[serde(default)] pub(in crate::app) created_at: u64,
    #[serde(default)] pub(in crate::app) width: u32,
    #[serde(default)] pub(in crate::app) height: u32,
    #[serde(default)] pub(in crate::app) before_bytes: u64,
    #[serde(default)] pub(in crate::app) after_bytes: u64,
    /// Fração da tela fora das máscaras que mudou, de 0 a 1.
    #[serde(default)] pub(in crate::app) changed: f64,
    #[serde(default)] pub(in crate::app) regions: Vec<Rect>,
    #[serde(default)] pub(in crate::app) masks: Vec<Rect>,
    /// Há a cópia em HTML de antes e de depois: a comparação em página abre (vista Página, navegador).
    #[serde(default)] pub(in crate::app) html: bool,
}

impl Pair {
    /// Muda junto com as máscaras: a imagem da diferença guardada de antes delas não serve mais.
    pub(in crate::app) fn masks_tag(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.masks.hash(&mut hasher);
        hasher.finish()
    }
}

/// `GET /api/sessions/{name}/visual`: `enabled` é o efetivo; `session`, a escolha da conversa (`None` = padrão, ligado).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub(in crate::app) struct Listing {
    #[serde(default)] pub(in crate::app) enabled: bool,
    #[serde(default)] pub(in crate::app) session: Option<bool>,
    /// Do mais novo para o mais velho.
    #[serde(default)] pub(in crate::app) pairs: Vec<Pair>,
}


impl Listing {
    /// A resposta do interruptor só vale para o estado dele: os pares dela podem ser mais velhos que os da lista atual.
    pub(in crate::app) fn take_switch(&mut self, answer: &Listing) { (self.enabled, self.session) = (answer.enabled, answer.session); }
}

/// O teto de máscaras por par no servidor.
pub(in crate::app) const MAX_MASKS: usize = 32;

/// "20:41" na hora local; hora ilegível fica vazia.
pub(in crate::app) fn clock(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()
}

/// As três imagens de um par no servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum Shot { Before, After, Diff }

impl Shot {
    pub(in crate::app) fn file(self) -> &'static str {
        match self { Shot::Before => "before.png", Shot::After => "after.png", Shot::Diff => "diff.png" }
    }
}

/// O que o PUT do interruptor da conversa leva ao trocar o estado `enabled`: desligar grava `false`; ligar volta ao
/// padrão (`None`), que é ligado.
pub(in crate::app) fn session_choice(enabled: bool) -> Option<bool> { enabled.then_some(false) }

/// "14%", "0,4%", "0%": abaixo de 1% uma casa, com a vírgula ou o ponto do idioma (`decimal`).
pub(in crate::app) fn percent(changed: f64, decimal: &str) -> String {
    let p = changed.clamp(0., 1.) * 100.;
    let tenth = (p * 10.).round() / 10.;
    if p == 0. { "0%".into() } else if tenth < 1. { format!("{:.1}%", tenth.max(0.1)).replace('.', decimal) } else { format!("{}%", p.round() as u64) }
}

/// "182 kB", "1,2 MB": unidades de 1000, como o tamanho que o navegador mostra.
pub(in crate::app) fn size_text(bytes: u64, decimal: &str) -> String {
    if bytes < 1000 { return format!("{bytes} B"); }
    if bytes < 1_000_000 { return format!("{} kB", (bytes as f64 / 1000.).round() as u64); }
    format!("{:.1} MB", bytes as f64 / 1_000_000.).replace('.', decimal)
}

/// Quanto o print de depois cresceu sobre o de antes: "+4%", "−3%", "0%"; sem o tamanho de antes, nada.
pub(in crate::app) fn growth(before: u64, after: u64) -> Option<String> {
    if before == 0 { return None; }
    let p = ((after as f64 - before as f64) / before as f64 * 100.).round() as i64;
    Some(match p { 0 => "0%".into(), p if p > 0 => format!("+{p}%"), p => format!("\u{2212}{}%", -p) })
}

/// "1280×800 · 182 kB" do print de antes.
pub(in crate::app) fn before_text(pair: &Pair, decimal: &str) -> String {
    format!("{}\u{d7}{} \u{b7} {}", pair.width, pair.height, size_text(pair.before_bytes, decimal))
}

/// "1280×800 · 190 kB · +4%" do print de depois.
pub(in crate::app) fn after_text(pair: &Pair, decimal: &str) -> String {
    let base = format!("{}\u{d7}{} \u{b7} {}", pair.width, pair.height, size_text(pair.after_bytes, decimal));
    match growth(pair.before_bytes, pair.after_bytes) { Some(g) => format!("{base} \u{b7} {g}"), None => base }
}

/// Endereço sem o esquema e sem o fragmento: "localhost:5173/pedidos".
pub(in crate::app) fn short_url(url: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(url) else { return url.to_owned() };
    let Some(host) = parsed.host_str() else { return url.to_owned() };
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let query = parsed.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{host}{port}{}{query}", parsed.path())
}

/// Só o caminho: "/pedidos". A seção estreita do painel não tem lugar para a máquina e a porta.
pub(in crate::app) fn url_path(url: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(url) else { return url.to_owned() };
    let query = parsed.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{}{query}", parsed.path())
}

/// A área arrastada de `a` a `b` (coordenadas da janela) sobre a imagem que ocupa `frame` (esquerda, topo, largura,
/// altura) e tem `image` pixels: o retângulo em pixels do print, preso à imagem. Arrasto menor que 4 pixels do print é
/// clique, e não vira máscara.
pub(in crate::app) fn mask_rect(a: (f32, f32), b: (f32, f32), frame: (f32, f32, f32, f32), image: (u32, u32)) -> Option<Rect> {
    let (left, top, w, h) = frame;
    if w <= 0. || h <= 0. || image.0 == 0 || image.1 == 0 { return None; }
    let (sx, sy) = (image.0 as f32 / w, image.1 as f32 / h);
    let x = |v: f32| ((v - left) * sx).clamp(0., image.0 as f32);
    let y = |v: f32| ((v - top) * sy).clamp(0., image.1 as f32);
    // Largura pela diferença dos extremos já arredondados: arredondar cada um à parte passava da borda da imagem.
    let (x0, x1) = (x(a.0.min(b.0)).round(), x(a.0.max(b.0)).round());
    let (y0, y1) = (y(a.1.min(b.1)).round(), y(a.1.max(b.1)).round());
    let (rw, rh) = (x1 - x0, y1 - y0);
    (rw >= 4. && rh >= 4.).then(|| Rect { x: x0 as u32, y: y0 as u32, w: rw as u32, h: rh as u32 })
}

/// O papel de um evento da conversa para achar o turno: mensagem da pessoa que chegou ao agente, mensagem do agente
/// desenhada como linha própria, ou o resto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Author { User, Agent, Other }

/// Onde vai o cartão de cada par: sob a última mensagem do agente do turno (`at`, pelo índice do evento) ou, sem ela,
/// no fim da conversa (`tail`). Os índices são da lista de pares; dentro de cada cartão, do mais velho para o mais novo.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Placement { pub(in crate::app) at: BTreeMap<usize, Vec<usize>>, pub(in crate::app) tail: Vec<usize> }

/// `events` traz o papel e a hora (segundos) de cada evento, na ordem da conversa; `created`, a hora (ms) do print de
/// antes de cada par. O turno do par começa na última mensagem da pessoa até a hora dele e vai até a seguinte. Par de
/// antes da primeira mensagem carregada é de um turno fora da janela: fica só no painel Contexto.
pub(in crate::app) fn place(events: &[(Author, Option<f64>)], created: &[u64]) -> Placement {
    // A mensagem digitada do Claude vem sem hora: o turno começa na primeira fala datada dele, e turno sem nenhuma não conta.
    let users: Vec<(usize, f64)> = events.iter().enumerate().filter(|(_, (role, _))| *role == Author::User)
        .filter_map(|(i, (_, ts))| {
            let at = ts.or_else(|| events[i + 1..].iter().take_while(|(role, _)| *role != Author::User).find_map(|(_, ts)| *ts))?;
            Some((i, at * 1000.))
        }).collect();
    let mut placement = Placement::default();
    let mut order: Vec<usize> = (0..created.len()).collect();
    order.sort_by_key(|&p| created[p]);
    for p in order {
        let Some(k) = users.iter().rposition(|(_, at)| *at <= created[p] as f64) else { continue };
        let (start, end) = (users[k].0, users.get(k + 1).map_or(events.len(), |(i, _)| *i));
        match (start + 1..end).rev().find(|&i| events[i].0 == Author::Agent) {
            Some(anchor) => placement.at.entry(anchor).or_default().push(p),
            None => placement.tail.push(p),
        }
    }
    placement
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_follows_the_contract() {
        assert_eq!(percent(0., ","), "0%");
        assert_eq!(percent(0.004, ","), "0,4%");
        assert_eq!(percent(0.004, "."), "0.4%");
        assert_eq!(percent(0.142, ","), "14%");
        assert_eq!(percent(0.0099, ","), "1%", "a casa que arredonda para 1 vira inteiro, como no celular");
        assert_eq!(percent(0.000_1, ","), "0,1%", "mudança pequena nunca aparece como zero");
        assert_eq!(percent(1.5, ","), "100%", "fora da faixa fica no teto");
    }

    #[test]
    fn sizes_and_growth_read_like_the_mock() {
        let pair = Pair { width: 1280, height: 800, before_bytes: 182_000, after_bytes: 190_000, ..Default::default() };
        assert_eq!(before_text(&pair, ","), "1280\u{d7}800 \u{b7} 182 kB");
        assert_eq!(after_text(&pair, ","), "1280\u{d7}800 \u{b7} 190 kB \u{b7} +4%");
        assert_eq!(size_text(512, ","), "512 B");
        assert_eq!(size_text(1_260_000, ","), "1,3 MB");
        assert_eq!(growth(200, 194), Some("\u{2212}3%".into()));
        assert_eq!(growth(200, 200), Some("0%".into()));
        assert_eq!(growth(0, 10), None);
    }

    #[test]
    fn urls_lose_the_scheme_and_the_panel_keeps_only_the_path() {
        assert_eq!(short_url("http://localhost:5173/pedidos"), "localhost:5173/pedidos");
        assert_eq!(short_url("https://app.local/a?b=1#c"), "app.local/a?b=1");
        assert_eq!(url_path("http://localhost:5173/pedidos/novo"), "/pedidos/novo");
        assert_eq!(url_path("http://localhost:5173"), "/");
        assert_eq!(short_url("não é endereço"), "não é endereço");
    }

    #[test]
    fn the_switch_answer_keeps_the_pairs_of_the_current_listing() {
        let masked = Pair { id: "2-0".into(), masks: vec![Rect { x: 1, y: 1, w: 5, h: 5 }], ..Default::default() };
        let mut current = Listing { enabled: true, session: None, pairs: vec![masked.clone()] };
        let answer = Listing { enabled: false, session: Some(false), pairs: vec![Pair { id: "1-0".into(), ..Default::default() }] };
        current.take_switch(&answer);
        assert!(!current.enabled && current.session == Some(false));
        assert_eq!(current.pairs, vec![masked], "o retrato atrasado não troca os pares nem tira máscaras");
    }

    #[test]
    fn turning_off_is_recorded_and_turning_on_goes_back_to_the_default() {
        assert_eq!(session_choice(true), Some(false));
        assert_eq!(session_choice(false), None);
    }

    #[test]
    fn mask_is_the_dragged_area_in_print_pixels() {
        // Imagem de 1280×800 desenhada em 640×400 a partir de (100, 50).
        let frame = (100., 50., 640., 400.);
        assert_eq!(mask_rect((200., 100.), (150., 75.), frame, (1280, 800)), Some(Rect { x: 100, y: 50, w: 100, h: 50 }));
        // Passar da borda fica preso à imagem.
        assert_eq!(mask_rect((700., 400.), (900., 600.), frame, (1280, 800)), Some(Rect { x: 1200, y: 700, w: 80, h: 100 }));
        assert_eq!(mask_rect((200., 100.), (201., 101.), frame, (1280, 800)), None, "clique não é máscara");
        assert_eq!(mask_rect((0., 0.), (10., 10.), (0., 0., 0., 0.), (1280, 800)), None);
    }

    #[test]
    fn mask_stays_inside_the_image_when_the_edges_round_apart() {
        // Começo em 1275,5 arredonda para 1276; a largura de 4,5 arredondada sozinha (5) terminaria em 1281.
        let rect = mask_rect((1275.5, 0.), (1300., 10.), (0., 0., 1280., 800.), (1280, 800)).unwrap();
        assert_eq!(rect, Rect { x: 1276, y: 0, w: 4, h: 10 });
        assert!(rect.x + rect.w <= 1280);
    }

    #[test]
    fn each_pair_goes_under_the_last_agent_message_of_its_turn() {
        use Author::*;
        let events = [(User, Some(100.)), (Agent, Some(101.)), (Other, None), (Agent, Some(105.)),
            (User, Some(200.)), (Other, Some(201.)), (User, Some(300.)), (Agent, Some(301.))];
        // Par 0 no primeiro turno, par 1 no segundo (sem mensagem do agente), par 2 no terceiro, par 3 antes da janela.
        let placed = place(&events, &[150_000, 250_000, 310_000, 50_000]);
        assert_eq!(placed.at.get(&3), Some(&vec![0]), "a última do agente no turno, não a primeira");
        assert_eq!(placed.at.get(&7), Some(&vec![2]));
        assert_eq!(placed.tail, vec![1], "turno sem resposta do agente: no fim da conversa");
        assert!(!placed.at.values().flatten().chain(&placed.tail).any(|&p| p == 3), "par de fora da janela fica só no painel");
    }

    #[test]
    fn a_message_without_time_starts_its_turn_at_its_first_dated_event() {
        use Author::*;
        let events = [(User, None), (Agent, Some(100.)), (User, None), (Agent, Some(200.)), (User, None)];
        let placed = place(&events, &[150_000, 250_000]);
        assert_eq!(placed.at.get(&1), Some(&vec![0]));
        assert_eq!(placed.at.get(&3), Some(&vec![1]), "turno sem nada datado ainda não tira o par do anterior");
    }

    #[test]
    fn pairs_of_the_same_turn_share_one_card_oldest_first() {
        use Author::*;
        let events = [(User, Some(10.)), (Agent, Some(11.))];
        // A lista vem do mais novo para o mais velho.
        let placed = place(&events, &[20_000, 15_000]);
        assert_eq!(placed.at.get(&1), Some(&vec![1, 0]));
    }

    #[test]
    fn the_listing_reads_the_contract() {
        let json = serde_json::json!({"enabled": true, "session": null, "pairs": [{"id": "1-0", "url": "http://localhost:5173/",
            "source": "auto", "created_at": 1, "width": 1280, "height": 800, "before_bytes": 1, "after_bytes": 2, "changed": 0.5,
            "regions": [{"x": 1, "y": 2, "w": 3, "h": 4}], "masks": []}]});
        let listing: Listing = serde_json::from_value(json).unwrap();
        assert!(listing.enabled && listing.session.is_none());
        assert_eq!(listing.pairs[0].regions, vec![Rect { x: 1, y: 2, w: 3, h: 4 }]);
        let masked = Pair { masks: vec![Rect { x: 1, y: 1, w: 5, h: 5 }], ..listing.pairs[0].clone() };
        assert_ne!(masked.masks_tag(), listing.pairs[0].masks_tag(), "máscara nova pede outra imagem da diferença");
    }
}
