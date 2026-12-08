//! Foto das pessoas da Empresa: a miniatura enviada pelo app, senão o endereço do perfil, senão as iniciais.
//! Uma memória só para a página Empresa, o compartilhar e os convites, guardada como global: a tela que lê a foto é
//! redesenhada quando ela chega.
use super::*;
use std::time::{Duration, Instant};
use crate::api::orgs::{OrgMember, OrgSummary};

/// Lado da miniatura enviada; o Connect guarda até 128 KiB.
pub(super) const UPLOAD_SIDE: u32 = 128;
pub(super) const UPLOAD_MAX_BYTES: usize = 128 * 1024;
/// Arquivo escolhido acima disso nem é lido: nenhuma foto de perfil precisa tanto.
pub(super) const PICK_MAX_BYTES: u64 = 40 * 1024 * 1024;
/// Lado decodificado para desenhar: o dobro do maior círculo, para tela densa.
const DRAW_PIXELS: u32 = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PhotoSource { Thumbnail { slug: String }, Url(String) }

/// Quem aparece no círculo; `slug` é a empresa pela qual a miniatura é pedida.
#[derive(Clone, Copy, Debug)]
pub(super) struct Person<'a> {
    pub slug: Option<&'a str>,
    pub account: &'a str,
    pub name: Option<&'a str>,
    pub avatar_url: Option<&'a str>,
    pub avatar_version: u64,
}

impl<'a> Person<'a> {
    pub fn member(slug: &'a str, m: &'a OrgMember) -> Self {
        Self { slug: Some(slug), account: &m.account, name: m.display_name.as_deref(), avatar_url: m.avatar_url.as_deref(), avatar_version: m.avatar_version }
    }

    /// O nome das iniciais: o de exibição, senão a conta.
    pub fn shown_name(&self) -> &'a str { hangar_api::session::shown_name(self.name, self.account) }
}

/// As fontes na ordem em que valem: a miniatura (versão acima de 0 e uma empresa para a rota), depois o endereço
/// https. Vazio desenha as iniciais.
pub(super) fn photo_sources(slug: Option<&str>, avatar_url: Option<&str>, avatar_version: u64) -> Vec<PhotoSource> {
    let mut out = Vec::new();
    if avatar_version > 0 && let Some(slug) = slug.filter(|s| !s.is_empty()) {
        out.push(PhotoSource::Thumbnail { slug: slug.to_owned() });
    }
    // Só https: o endereço vem de terceiro e é pedido sem a credencial do servidor.
    if let Some(url) = avatar_url.map(str::trim).filter(|u| url::Url::parse(u).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some())) {
        out.push(PhotoSource::Url(url.to_owned()));
    }
    out
}

/// A chave da miniatura: a conta com a versão, que só cresce (foto nova é chave nova), qualquer que seja a empresa.
fn thumbnail_key(account: &str, avatar_version: u64) -> String { format!("{account}\0v{avatar_version}") }

/// A chave da memória: a da miniatura, ou a conta com o endereço.
pub(super) fn photo_key(account: &str, source: &PhotoSource, avatar_version: u64) -> String {
    match source {
        PhotoSource::Thumbnail { .. } => thumbnail_key(account, avatar_version),
        PhotoSource::Url(url) => format!("{account}\0u{url}"),
    }
}

/// O tipo pelos primeiros bytes, só entre os três que o Connect guarda.
pub(super) fn raster_type(bytes: &[u8]) -> Option<&'static str> {
    use image::ImageFormat;
    media::sniff(bytes).filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)).map(|f| f.to_mime_type())
}

/// Bytes de foto prontos para desenhar, também a miniatura recém-enviada; `None` fora de PNG, JPEG e WebP (a foto do
/// endereço vem de terceiro, e o decodificador da casa também desenharia SVG).
pub(super) fn decode_photo(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    raster_type(bytes)?;
    media::decode(bytes, DRAW_PIXELS, DRAW_PIXELS, None)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PrepareError { Unreadable, TooBig }

/// A imagem escolhida em 128×128 (recorte central): PNG quando tem transparência e cabe no teto, senão JPEG sobre
/// branco.
pub(super) fn prepare_upload(bytes: &[u8]) -> Result<(&'static str, Vec<u8>), PrepareError> {
    use image::{ImageFormat, imageops::FilterType};
    image::guess_format(bytes).map_err(|_| PrepareError::Unreadable)?;
    let picture = media::oriented(bytes).ok_or(PrepareError::Unreadable)?;
    let square = picture.resize_to_fill(UPLOAD_SIDE, UPLOAD_SIDE, FilterType::Lanczos3).into_rgba8();
    if square.pixels().any(|p| p[3] < 255) {
        let mut out = Vec::new();
        square.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png).map_err(|_| PrepareError::Unreadable)?;
        if out.len() <= UPLOAD_MAX_BYTES { return Ok(("image/png", out)); }
    }
    let flat = image::RgbImage::from_fn(square.width(), square.height(), |x, y| {
        let [r, g, b, a] = square.get_pixel(x, y).0;
        let a = u16::from(a);
        let mix = |c: u8| ((u16::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&flat).map_err(|_| PrepareError::Unreadable)?;
    if out.len() > UPLOAD_MAX_BYTES { return Err(PrepareError::TooBig); }
    Ok(("image/jpeg", out))
}

/// As fontes de uma pessoa já com a chave da memória de cada uma.
type KeyedSources = Arc<[(PhotoSource, String)]>;

fn keyed_sources(slug: Option<&str>, account: &str, avatar_url: Option<&str>, avatar_version: u64) -> KeyedSources {
    photo_sources(slug, avatar_url, avatar_version).into_iter()
        .map(|source| { let key = photo_key(account, &source, avatar_version); (source, key) })
        .collect()
}

/// Guarda só as fontes de cada conta, para o desenho do cabeçalho não recalculá-las.
enum Members { Loading, Ready(HashMap<String, KeyedSources>, Instant), Failed(Instant) }

impl Members {
    fn ready(list: HashMap<String, KeyedSources>) -> Self { Self::Ready(list, Instant::now()) }
}

fn member_sources(slug: &str, list: &[OrgMember]) -> HashMap<String, KeyedSources> {
    let mut out = HashMap::default();
    for m in list {
        out.entry(m.account.clone())
            .or_insert_with(|| keyed_sources(Some(slug), &m.account, m.avatar_url.as_deref(), m.avatar_version));
    }
    out
}

/// Lista ou foto que falhou fica sem foto por este tempo; depois o próximo desenho pede de novo.
const MEMBERS_RETRY: Duration = Duration::from_secs(60);
/// Lista pronta vale por este tempo; depois o desenho pede outra e mostra a antiga enquanto ela não chega.
const MEMBERS_REFRESH: Duration = Duration::from_secs(5 * 60);
/// Fotos baixadas ao mesmo tempo: uma empresa grande não vira uma rajada de pedidos.
static PHOTO_FETCHES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// `failed_at`: quando cada fonte falhou pela última vez; ela só volta a ser pedida depois de `MEMBERS_RETRY`.
#[derive(Default)]
pub(super) struct OrgPhotos {
    slots: HashMap<String, media::MediaState>,
    failed_at: HashMap<String, Instant>,
    /// Por máquina e empresa, com a geração da busca que ainda vale: lista mais nova descarta a busca anterior.
    members: HashMap<String, HashMap<String, (u64, Members)>>,
    members_generation: u64,
}

impl OrgPhotos {
    /// Resultado de uma busca de foto; a falha não apaga a imagem que já está na chave (a miniatura recém-enviada).
    fn settle_photo(&mut self, key: String, result: Result<Arc<RenderImage>, String>) {
        match result {
            Ok(image) => { self.failed_at.remove(&key); self.slots.insert(key, media::MediaState::Image(image)); }
            Err(_) if matches!(self.slots.get(&key), Some(media::MediaState::Image(_))) => {}
            Err(reason) => { self.failed_at.insert(key.clone(), Instant::now()); self.slots.insert(key, media::MediaState::Failed(reason)); }
        }
    }

    /// Grava `members` para (`server`, `slug`) numa geração nova e a devolve.
    fn set_members(&mut self, server: &str, slug: &str, members: Members) -> u64 {
        self.members_generation += 1;
        let generation = self.members_generation;
        self.members.entry(server.to_owned()).or_default().insert(slug.to_owned(), (generation, members));
        generation
    }

    /// Lista velha segue valendo durante a busca, com hora nova para o desenho não disparar outra.
    fn start_members(&mut self, server: &str, slug: &str) -> u64 {
        let Some((generation, Members::Ready(_, at))) = self.members.get_mut(server).and_then(|orgs| orgs.get_mut(slug)) else {
            return self.set_members(server, slug, Members::Loading);
        };
        self.members_generation += 1;
        *generation = self.members_generation;
        *at = Instant::now();
        *generation
    }

    /// Fim da busca de `generation`; ignorada se a lista foi trocada depois dela.
    fn finish_members(&mut self, server: &str, slug: &str, generation: u64, list: Option<HashMap<String, KeyedSources>>) {
        let Some((current, members)) = self.members.get_mut(server).and_then(|orgs| orgs.get_mut(slug)) else { return };
        if *current != generation { return }
        match list {
            Some(list) => *members = Members::ready(list),
            // Falha na renovação mantém a lista que já havia.
            None if matches!(members, Members::Ready(..)) => {}
            None => *members = Members::Failed(Instant::now()),
        }
    }
}

/// Ler a entidade durante o desenho inscreve a janela nela (o GPUI anota as entidades lidas): o `notify` de quando a
/// foto ou a lista chega redesenha quem as mostra, sem `observe`.
struct Photos(Entity<OrgPhotos>);
impl Global for Photos {}

fn photos(cx: &mut App) -> Entity<OrgPhotos> {
    if let Some(photos) = cx.try_global::<Photos>() { return photos.0.clone(); }
    let photos = cx.new(|_| OrgPhotos::default());
    cx.set_global(Photos(photos.clone()));
    photos
}

/// Guarda a miniatura que acabou de subir na chave da versão nova.
pub(super) fn seed(account: &str, version: u64, image: Arc<RenderImage>, cx: &mut App) {
    let key = thumbnail_key(account, version);
    photos(cx).update(cx, |p, cx| { p.failed_at.remove(&key); p.slots.insert(key, media::MediaState::Image(image)); cx.notify(); });
}

/// A foto pronta de `person`; pede a que falta e devolve `None` enquanto não chega, sem foto ou quando todas as
/// fontes falharam: quem desenha mostra as iniciais.
pub(super) fn photo(api: &Api, runtime: &tokio::runtime::Handle, person: Person<'_>, cx: &mut App) -> Option<Arc<RenderImage>> {
    let sources = keyed_sources(person.slug, person.account, person.avatar_url, person.avatar_version);
    load(api, runtime, person.account, &sources, cx)
}

/// Nova tentativa de fonte que falhou não segura as seguintes, para a foto já mostrada por elas não sumir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotStep { Ready, Wait, Fetch { first: bool }, Skip }

/// `failed_for`: há quanto tempo a fonte falhou pela última vez.
fn slot_step(slot: Option<&media::MediaState>, failed_for: Option<Duration>) -> SlotStep {
    match slot {
        Some(media::MediaState::Image(_)) => SlotStep::Ready,
        None => SlotStep::Fetch { first: true },
        Some(media::MediaState::Loading) if failed_for.is_none() => SlotStep::Wait,
        Some(media::MediaState::Loading) => SlotStep::Skip,
        Some(media::MediaState::Failed(_)) if failed_for.is_none_or(|elapsed| elapsed >= MEMBERS_RETRY) =>
            SlotStep::Fetch { first: false },
        Some(media::MediaState::Failed(_)) => SlotStep::Skip,
    }
}

fn load(api: &Api, runtime: &tokio::runtime::Handle, account: &str, sources: &[(PhotoSource, String)], cx: &mut App) -> Option<Arc<RenderImage>> {
    let photos = photos(cx);
    let now = Instant::now();
    for (source, key) in sources {
        let (step, image) = {
            let p = photos.read(cx);
            let slot = p.slots.get(key);
            let image = match slot { Some(media::MediaState::Image(image)) => Some(image.clone()), _ => None };
            (slot_step(slot, p.failed_at.get(key).map(|at| now.duration_since(*at))), image)
        };
        match step {
            SlotStep::Ready => return image,
            SlotStep::Wait => return None,
            SlotStep::Skip => continue,
            SlotStep::Fetch { .. } => {}
        }
        // Sem avisar aqui: é desenho em andamento, e quem lê a memória é redesenhado quando a foto chega.
        photos.update(cx, |p, _| { p.slots.insert(key.clone(), media::MediaState::Loading); });
        fetch_slot(api, runtime, account, source, key, &photos, cx);
        if step == (SlotStep::Fetch { first: true }) { return None; }
    }
    None
}

/// De onde veio a foto, para o log: o endereço pode levar dados do colega no caminho, o host basta.
fn source_label(source: &PhotoSource) -> String {
    match source {
        PhotoSource::Thumbnail { .. } => "thumbnail".to_owned(),
        PhotoSource::Url(url) => url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default(),
    }
}

/// Pede uma fonte e grava o resultado na chave dela; a falha marca a hora, para a nova tentativa esperar.
fn fetch_slot(api: &Api, runtime: &tokio::runtime::Handle, account: &str, source: &PhotoSource, key: &str, photos: &Entity<OrgPhotos>, cx: &mut App) {
    let (api, account, source, key) = (api.clone(), account.to_owned(), source.clone(), key.to_owned());
    let task_account = account.clone();
    // A tela cai nas iniciais em toda falha; o motivo fica no log.
    let job = runtime.spawn(async move {
        let account = task_account;
        let _turn = PHOTO_FETCHES.acquire().await;
        let bytes = match &source {
            PhotoSource::Thumbnail { slug } => api.org_member_avatar(slug, &account).await,
            PhotoSource::Url(url) => api.org_photo_url(url).await,
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("org photo {account}: {}", error.detail);
                return Err("download failed".to_owned());
            }
        };
        let (kind, size) = (media::sniff(&bytes).map_or("unknown", |f| f.to_mime_type()), bytes.len());
        match tokio::task::spawn_blocking(move || decode_photo(&bytes)).await {
            Ok(Some(image)) => Ok(image),
            Ok(None) => {
                eprintln!("org photo {account} ({}): not drawable, type {kind}, {size} bytes", source_label(&source));
                Err(format!("not drawable: {kind}"))
            }
            Err(error) => {
                eprintln!("org photo {account} ({}): decode task failed: {error}", source_label(&source));
                Err("decode task failed".to_owned())
            }
        }
    });
    let weak = photos.downgrade();
    cx.spawn(async move |cx| {
        let image = job.await.unwrap_or_else(|error| {
            eprintln!("org photo {account}: fetch task failed: {error}");
            Err("fetch task failed".to_owned())
        });
        let _ = weak.update(cx, |p, cx| { p.settle_photo(key, image); cx.notify(); });
    }).detach();
}

/// Guarda as listas que a página Empresa acabou de ler pela máquina `server`: foto nova chega ao cabeçalho sem outra busca.
pub(super) fn seed_members(server: &str, orgs: &[OrgSummary], cx: &mut App) {
    let photos = photos(cx);
    photos.update(cx, |p, cx| {
        for org in orgs.iter().filter(|o| o.members_error.is_none()) {
            p.set_members(server, &org.slug, Members::ready(member_sources(&org.slug, &org.members)));
        }
        cx.notify();
    });
}

/// A foto do membro `account` de `slug`, pela lista lida na máquina `server`: uma busca por empresa, guardada. `None`
/// enquanto não chega, fora da lista, sem foto ou quando a lista falhou: quem desenha mostra as iniciais.
pub(super) fn member_photo(api: &Api, runtime: &tokio::runtime::Handle, server: &str, slug: &str, account: &str, cx: &mut App)
    -> Option<Arc<RenderImage>> {
    let sources = member(api, runtime, server, slug, account, cx)?;
    load(api, runtime, account, &sources, cx)
}

fn member(api: &Api, runtime: &tokio::runtime::Handle, server: &str, slug: &str, account: &str, cx: &mut App) -> Option<KeyedSources> {
    let photos = photos(cx);
    let now = Instant::now();
    let known = match photos.read(cx).members.get(server).and_then(|orgs| orgs.get(slug)) {
        Some((_, Members::Ready(list, at))) if now.duration_since(*at) < MEMBERS_REFRESH => return list.get(account).cloned(),
        Some((_, Members::Ready(list, _))) => list.get(account).cloned(),
        Some((_, Members::Loading)) => return None,
        Some((_, Members::Failed(at))) if now.duration_since(*at) < MEMBERS_RETRY => return None,
        _ => None,
    };
    let (server, slug) = (server.to_owned(), slug.to_owned());
    let generation = photos.update(cx, |p, _| p.start_members(&server, &slug));
    let (api, wanted) = (api.clone(), slug.clone());
    let job = runtime.spawn(async move { api.org_members(&wanted).await.map(|list| member_sources(&wanted, &list)) });
    let weak = photos.downgrade();
    cx.spawn(async move |cx| {
        let list = match job.await {
            Ok(Ok(list)) => Some(list),
            Ok(Err(error)) => {
                // A tela cai nas iniciais; o motivo fica no log.
                eprintln!("org members {slug}: {}", error.detail);
                None
            }
            Err(error) => {
                eprintln!("org members {slug}: fetch task failed: {error}");
                None
            }
        };
        let _ = weak.update(cx, |p, cx| { p.finish_members(&server, &slug, generation, list); cx.notify(); });
    }).detach();
    known
}

/// O círculo da pessoa: a foto, ou as iniciais do nome no mesmo tamanho.
pub(crate) fn person_photo(image: Option<Arc<RenderImage>>, name: &str, side: f32) -> Div {
    let circle = div().size(px(side)).flex_shrink_0().rounded_full().overflow_hidden();
    match image {
        Some(image) => circle.border_1().border_color(theme::border_strong())
            .child(img(image).size_full().rounded_full().object_fit(ObjectFit::Cover)),
        None => circle.bg(theme::accent_dim()).flex().items_center().justify_center().text_size(px((side * 0.4).max(9.)))
            .font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child(super::orchestration::initials(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn png(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let mut out = Vec::new();
        // Transparente é tudo zero, para o PNG ficar pequeno; opaca leva um desenho, como uma foto.
        image::RgbaImage::from_fn(w, h, |x, y| if alpha == 0 { image::Rgba([0; 4]) }
            else { image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8, alpha]) })
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn thumbnail_comes_before_the_address_and_initials_are_the_empty_list() {
        let url = "https://cdn.example.com/a.png";
        assert_eq!(photo_sources(Some("acme"), Some(url), 3),
            vec![PhotoSource::Thumbnail { slug: "acme".into() }, PhotoSource::Url(url.into())]);
        assert_eq!(photo_sources(Some("acme"), Some(url), 0), vec![PhotoSource::Url(url.into())]);
        // Sem empresa não há rota para a miniatura.
        assert_eq!(photo_sources(None, Some(url), 3), vec![PhotoSource::Url(url.into())]);
        assert_eq!(photo_sources(Some("acme"), None, 2), vec![PhotoSource::Thumbnail { slug: "acme".into() }]);
        assert!(photo_sources(Some("acme"), Some("http://cdn.example.com/a.png"), 0).is_empty());
        assert!(photo_sources(Some("acme"), Some("  "), 0).is_empty());
        assert!(photo_sources(Some("acme"), None, 0).is_empty());
    }

    #[test]
    fn a_failed_photo_is_asked_again_after_the_wait_without_hiding_the_next_source() {
        let failed = media::MediaState::Failed(String::new());
        assert_eq!(slot_step(None, None), SlotStep::Fetch { first: true });
        assert_eq!(slot_step(Some(&media::MediaState::Loading), None), SlotStep::Wait, "primeira busca segura as seguintes");
        assert_eq!(slot_step(Some(&failed), Some(Duration::from_secs(10))), SlotStep::Skip);
        assert_eq!(slot_step(Some(&failed), Some(MEMBERS_RETRY)), SlotStep::Fetch { first: false });
        assert_eq!(slot_step(Some(&media::MediaState::Loading), Some(Duration::ZERO)), SlotStep::Skip, "nova tentativa não esconde a foto seguinte");
    }

    #[test]
    fn a_failed_download_keeps_the_photo_already_in_the_slot() {
        let mut photos = OrgPhotos::default();
        let image = decode_photo(&png(4, 4, 255)).unwrap();
        photos.slots.insert("k".into(), media::MediaState::Image(image));
        photos.settle_photo("k".into(), Err("download failed".into()));
        assert!(matches!(photos.slots.get("k"), Some(media::MediaState::Image(_))), "a miniatura recém-enviada fica");
        assert!(!photos.failed_at.contains_key("k"));
        photos.settle_photo("j".into(), Err("download failed".into()));
        assert!(matches!(photos.slots.get("j"), Some(media::MediaState::Failed(_))));
    }

    fn ready_accounts(photos: &OrgPhotos) -> Option<Vec<String>> {
        match photos.members.get("server-a").and_then(|orgs| orgs.get("acme")) {
            Some((_, Members::Ready(list, _))) => Some(list.keys().cloned().collect()),
            _ => None,
        }
    }

    fn one_member(account: &str) -> HashMap<String, KeyedSources> {
        let mut list = HashMap::default();
        list.insert(account.to_owned(), keyed_sources(Some("acme"), account, None, 1));
        list
    }

    #[test]
    fn an_older_members_fetch_does_not_overwrite_the_list_seeded_after_it() {
        let mut photos = OrgPhotos::default();
        let old = photos.start_members("server-a", "acme");
        photos.set_members("server-a", "acme", Members::ready(one_member("ana")));
        photos.finish_members("server-a", "acme", old, Some(one_member("bia")));
        assert_eq!(ready_accounts(&photos), Some(vec!["ana".to_owned()]), "sucesso antigo descartado");
        photos.finish_members("server-a", "acme", old, None);
        assert_eq!(ready_accounts(&photos), Some(vec!["ana".to_owned()]), "falha antiga descartada");

        let current = photos.start_members("server-a", "acme");
        photos.finish_members("server-a", "acme", current, None);
        assert_eq!(ready_accounts(&photos), Some(vec!["ana".to_owned()]), "falha na renovação mantém a lista");
        photos.finish_members("server-a", "acme", current, Some(one_member("bia")));
        assert_eq!(ready_accounts(&photos), Some(vec!["bia".to_owned()]));
    }

    #[test]
    fn the_log_names_only_the_host_of_the_address() {
        assert_eq!(source_label(&PhotoSource::Url("https://cdn.example.com/u/ana@acme.com/a.png?t=1".into())), "cdn.example.com");
        assert_eq!(source_label(&PhotoSource::Thumbnail { slug: "acme".into() }), "thumbnail");
    }

    #[test]
    fn cache_key_is_the_account_with_the_version_whatever_the_company() {
        let a = photo_key("ana", &PhotoSource::Thumbnail { slug: "acme".into() }, 4);
        assert_eq!(a, photo_key("ana", &PhotoSource::Thumbnail { slug: "outra".into() }, 4));
        assert_ne!(a, photo_key("ana", &PhotoSource::Thumbnail { slug: "acme".into() }, 5));
        assert_ne!(a, photo_key("bia", &PhotoSource::Thumbnail { slug: "acme".into() }, 4));
        assert_ne!(a, photo_key("ana", &PhotoSource::Url("https://x/a.png".into()), 4));
    }

    #[test]
    fn only_png_jpeg_and_webp_are_drawn() {
        assert_eq!(raster_type(&png(2, 2, 255)), Some("image/png"));
        assert_eq!(raster_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(raster_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(raster_type(b"GIF89a"), None);
        assert_eq!(raster_type(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
        assert!(decode_photo(b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>").is_none());
    }

    #[test]
    fn upload_is_cropped_to_128_and_fits_the_connect_limit() {
        let (kind, bytes) = prepare_upload(&png(900, 600, 255)).unwrap();
        assert_eq!(kind, "image/jpeg", "foto sem transparência vai em JPEG");
        assert!(bytes.len() <= UPLOAD_MAX_BYTES);
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (UPLOAD_SIDE, UPLOAD_SIDE));
        assert_eq!(raster_type(&bytes), Some(kind));

        let (kind, bytes) = prepare_upload(&png(300, 300, 0)).unwrap();
        assert_eq!(kind, "image/png", "transparência que cabe no teto fica em PNG");
        assert!(bytes.len() <= UPLOAD_MAX_BYTES);
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), UPLOAD_SIDE);
    }

    #[test]
    fn upload_refuses_what_is_not_an_image() {
        assert_eq!(prepare_upload(b"not an image at all"), Err(PrepareError::Unreadable));
        assert_eq!(prepare_upload(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), Err(PrepareError::Unreadable));
    }
}
