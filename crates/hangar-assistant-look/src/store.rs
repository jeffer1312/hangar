//! A pasta `~/.hangar/assistant/look/`. Toda mudança relê o arquivo sob a trava antes de gravar: a edição feita à mão
//! nunca é coberta.
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use hangar_core::clock::wall_now;
use hangar_core::fs::{atomic_write, lock_file, read_replaced, through_links};
use hangar_core::ids::{random_hex, sha256_hex};
use hangar_core::warn_limit;
use serde::{Deserialize, Serialize};

use crate::model::{Broken, Character, ImageName, Look, PERSONALITY_MAX, Patch, PersonalityText, READY_CHARACTERS, View};
use crate::picture::{self, Picture};

const LOOK: &str = "look.json";
const LAST_GOOD: &str = "last-good.json";
const PERSONALITY: &str = "personality.md";
const IMAGES: &str = "images";
const UNDO: &str = "undo";
const UNDO_MAX: usize = 10;
/// Começo do nome do fundo que o Assistente desenhou, seguido de 16 dígitos hex: só ele sai sozinho.
const GENERATED: &str = "generated-";
/// Começo do nome do personagem da pessoa, também seguido de 16 dígitos hex.
const CHARACTER: &str = "character-";
/// O `rev` do arquivo que ainda não existe.
const ABSENT: &str = "absent";

/// A aparência guardada nesta máquina. Lê e grava o disco: no async, só em tarefa bloqueante.
#[derive(Clone, Debug)]
pub struct LookStore {
    dir: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum LookError {
    #[error("O look.json não se lê: {0}")]
    Invalid(Broken),
    #[error("A aparência mudou em outro lugar. Confira antes de repetir.")]
    Changed,
    #[error("Esta mudança não pode mais ser desfeita.")]
    UndoMissing,
    #[error("A imagem não existe mais.")]
    ImageMissing,
    #[error("Use uma imagem PNG, JPEG ou WebP.")]
    ImageUnsupported,
    #[error("A imagem é grande demais: use uma de até 10 MB.")]
    ImageTooLarge,
    #[error("A imagem tem dimensões grandes demais: reduza-a antes de enviar.")]
    ImageDimensions,
    #[error("A personalidade leva até 2.000 caracteres.")]
    PersonalityTooLong,
    #[error("A pasta da aparência não pôde ser lida ou gravada: {0}")]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, LookError>;

/// O `look.json` como está no disco.
struct Loaded {
    raw: Option<Vec<u8>>,
    rev: String,
    look: std::result::Result<Look, Broken>,
}

/// Um retrato do Desfazer.
#[derive(Serialize, Deserialize)]
struct Change {
    /// Os bytes exatos do `look.json` que o Desfazer traz; `None` quando ainda não existia.
    before: Option<Vec<u8>>,
    /// O `rev` de que a mudança partiu. Numa rodada, `before` é mais antigo que ele.
    from: String,
    /// O `rev` que a mudança deixou: com outro no arquivo, algo mudou depois.
    after: String,
    group: Option<String>,
}

impl LookStore {
    #[must_use]
    pub fn new(hangar_dir: &Path) -> Self {
        Self { dir: hangar_dir.join("assistant").join("look") }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A aparência em vigor. O `look.json` que se lê passa a ser o último que funcionou.
    ///
    /// # Errors
    ///
    /// Só `Io`: o arquivo que não se lê volta em `View::error`.
    pub fn view(&self) -> Result<View> {
        let _lock = self.lock()?;
        self.refreshed()
    }

    /// Muda quando a aparência, a personalidade, a lista de imagens ou o Desfazer mudam: diz às telas que releiam.
    ///
    /// # Errors
    ///
    /// `Io`.
    pub fn stamp(&self) -> Result<String> {
        let _lock = self.lock()?;
        let loaded = self.load()?;
        if loaded.look.is_ok() {
            self.keep_last_good(loaded.raw.as_deref());
        }
        let undo = self.last_change(&loaded.rev)?.map(|(id, _)| id);
        let seen = (loaded.rev, self.personality()?.rev, self.images()?, undo);
        Ok(sha256_hex(format!("{seen:?}").as_bytes()))
    }

    /// As pastas em que uma mudança muda o `stamp`, criadas aqui porque a que não existe não se observa.
    ///
    /// # Errors
    ///
    /// Quando não se criam.
    pub fn watched_folders(&self) -> io::Result<[PathBuf; 2]> {
        let images = self.dir.join(IMAGES);
        fs::create_dir_all(&images)?;
        Ok([self.dir.clone(), images])
    }

    /// Se a mudança em `path`, dentro de `watched_folders`, pode mudar o `stamp`. Pelo nome: o sistema pode dar o caminho com os links resolvidos.
    #[must_use]
    pub fn affects_stamp(&self, path: &Path) -> bool {
        let named = |name: &str| path.file_name().is_some_and(|last| last == name);
        path.file_name() == self.dir.file_name() || [LOOK, PERSONALITY, IMAGES].into_iter().any(named) || path.parent().is_some_and(|dir| dir.ends_with(IMAGES))
    }

    /// Muda os campos que vieram. Com a mesma chave em `group`, mudanças seguidas dividem um retrato, e um Desfazer volta todas
    /// (`undo_is_partial` quando não).
    ///
    /// # Errors
    ///
    /// `Invalid` com o arquivo quebrado, `Changed` com outro `rev` no disco, `ImageMissing` e `Io`.
    pub fn patch(&self, patch: Patch, group: Option<&str>) -> Result<View> {
        let _lock = self.lock()?;
        let loaded = self.load()?;
        let look = loaded.look.map_err(LookError::Invalid)?;
        if patch.rev != loaded.rev {
            return Err(LookError::Changed);
        }
        for image in [patch.character.as_ref().and_then(Character::image), patch.background.clone().flatten()].into_iter().flatten() {
            self.existing(&image)?;
        }
        let mut next = look.clone();
        next.apply(patch);
        if next != look {
            self.commit(loaded.raw.as_deref(), &loaded.rev, &next, group)?;
        }
        self.settled()
    }

    /// Guarda o fundo que o Assistente desenhou e o põe na tela, com o `group` de `patch`.
    ///
    /// # Errors
    ///
    /// Os de `add_image`, `Invalid` com o arquivo quebrado, `Changed` quando ele muda no meio e `Io`.
    pub fn add_background(&self, bytes: Vec<u8>, group: Option<&str>) -> Result<View> {
        let picture = picture::prepare(bytes)?;
        let _lock = self.lock()?;
        let loaded = self.load()?;
        let look = loaded.look.map_err(LookError::Invalid)?;
        let background = Some(self.save_image(&picture, &format!("{GENERATED}{}", random_hex(8)))?);
        if let Err(error) = self.commit(loaded.raw.as_deref(), &loaded.rev, &Look { background, ..look }, group) {
            self.drop_unused_backgrounds();
            return Err(error);
        }
        self.settled()
    }

    /// Guarda a imagem como personagem da pessoa, recortada (`cut_character`), sem a pôr em uso.
    ///
    /// # Errors
    ///
    /// Os de `add_image`.
    pub fn add_character(&self, bytes: &[u8]) -> Result<ImageName> {
        self.save_image(&picture::cut_character(bytes)?, &character_stem())
    }

    /// Guarda um personagem que saiu de `cut_character` e o põe em uso, com Desfazer.
    ///
    /// # Errors
    ///
    /// `Invalid` com o arquivo quebrado, `Changed` com outro `rev` no disco e `Io`; só no último a mudança pode ter ficado.
    pub fn use_character(&self, bytes: Vec<u8>, rev: &str) -> Result<View> {
        let picture = Picture { bytes, extension: "png" };
        let _lock = self.lock()?;
        let loaded = self.load()?;
        let look = loaded.look.map_err(LookError::Invalid)?;
        if rev != loaded.rev {
            return Err(LookError::Changed);
        }
        let name = self.save_image(&picture, &character_stem())?;
        if let Err(error) = self.commit(loaded.raw.as_deref(), &loaded.rev, &Look { character: Character::own(&name), ..look }, None) {
            self.drop_uncited(&name)?;
            return Err(error);
        }
        self.settled()
    }

    /// Se o `group` mudou algo antes que o Desfazer `undo` não volta: a pessoa mexeu no meio, e a edição dela fica.
    ///
    /// # Errors
    ///
    /// `Io`.
    pub fn undo_is_partial(&self, group: &str, undo: &str) -> Result<bool> {
        let _lock = self.lock()?;
        for id in self.undo_ids()?.iter().filter(|id| id.as_str() < undo) {
            if self.change(id)?.is_some_and(|change| change.group.as_deref() == Some(group)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Volta a mudança `id`, que precisa ser a última.
    ///
    /// # Errors
    ///
    /// `UndoMissing`; `Changed` ou `Invalid` quando algo mudou depois dela; `Io`.
    pub fn undo(&self, id: &str) -> Result<View> {
        let _lock = self.lock()?;
        let ids = self.undo_ids()?;
        if !ids.iter().any(|known| known == id) {
            return Err(LookError::UndoMissing);
        }
        let loaded = self.load()?;
        let Some((_, change)) = self.last_change(&loaded.rev)?.filter(|(last, _)| last == id) else {
            return Err(loaded.look.map_or_else(LookError::Invalid, |_| LookError::Changed));
        };
        self.swap(&loaded.rev, change.before.as_deref())?;
        // Os órfãos depois dele partiam do arquivo que acabou de sair e prenderiam o Desfazer seguinte.
        for done in ids.iter().filter(|known| known.as_str() >= id) {
            fs::remove_file(self.undo_path(done))?;
        }
        self.settled()
    }

    /// Troca o `look.json` quebrado pelo último que funcionou, com Desfazer para a edição não se perder. O que já se lê fica como está.
    ///
    /// # Errors
    ///
    /// `Changed` com outro `rev` no disco e `Io`.
    pub fn use_last_good(&self, rev: &str) -> Result<View> {
        let _lock = self.lock()?;
        let loaded = self.load()?;
        if rev != loaded.rev {
            return Err(LookError::Changed);
        }
        if loaded.look.is_err() {
            self.commit(loaded.raw.as_deref(), &loaded.rev, &self.last_good()?, None)?;
        }
        self.settled()
    }

    /// O `personality.md`; vazio quando não existe. Editado à mão, pode passar de `PERSONALITY_MAX`.
    ///
    /// # Errors
    ///
    /// `Io`.
    pub fn personality(&self) -> Result<PersonalityText> {
        let raw = read_optional(&self.dir.join(PERSONALITY))?;
        let rev = rev_of(raw.as_deref());
        Ok(PersonalityText { text: raw.map_or_else(String::new, |raw| String::from_utf8_lossy(&raw).into_owned()), rev })
    }

    /// Grava o `personality.md`.
    ///
    /// # Errors
    ///
    /// `PersonalityTooLong`, `Changed` com outro `rev` no disco e `Io`.
    pub fn save_personality(&self, text: &str, rev: &str) -> Result<PersonalityText> {
        if text.chars().count() > PERSONALITY_MAX {
            return Err(LookError::PersonalityTooLong);
        }
        let _lock = self.lock()?;
        let path = self.dir.join(PERSONALITY);
        let before = read_optional(&path)?;
        if rev != rev_of(before.as_deref()) {
            return Err(LookError::Changed);
        }
        if before.as_deref() != Some(text.as_bytes()) {
            atomic_write(&through_links(&path), text.as_bytes())?;
        }
        self.personality()
    }

    /// Guarda a imagem com um nome sorteado.
    ///
    /// # Errors
    ///
    /// `ImageUnsupported`, `ImageTooLarge`, `ImageDimensions` e `Io`.
    pub fn add_image(&self, bytes: Vec<u8>) -> Result<ImageName> {
        self.save_image(&picture::prepare(bytes)?, &random_hex(8))
    }

    /// A imagem aberta e o caminho dela.
    ///
    /// # Errors
    ///
    /// `ImageMissing`, também para link simbólico, e `Io`.
    pub fn image(&self, name: &ImageName) -> Result<(File, PathBuf)> {
        let path = self.existing(name)?;
        Ok((File::open(&path)?, path))
    }

    /// Apaga a imagem. A que está em uso sai antes da aparência: o personagem volta ao orbe, e o fundo fica sem imagem.
    ///
    /// # Errors
    ///
    /// `ImageMissing`, `Invalid` com o `look.json` quebrado, `Changed` quando ele muda no meio e `Io`.
    pub fn delete_image(&self, name: &ImageName) -> Result<View> {
        let _lock = self.lock()?;
        let path = self.existing(name)?;
        let loaded = self.load()?;
        let look = loaded.look.map_err(LookError::Invalid)?;
        let mut next = look.clone();
        if next.character.image().as_ref() == Some(name) {
            next.character = Character::default();
        }
        if next.background.as_ref() == Some(name) {
            next.background = None;
        }
        if next != look {
            self.swap(&loaded.rev, Some(&text_of(&next)?))?;
        }
        // O Desfazer traria de volta uma imagem que não existe mais.
        for id in self.undo_ids()? {
            let before = self.change(&id)?.and_then(|change| Look::parse(&change.before?).ok());
            if before.is_some_and(|look| look.background.as_ref() == Some(name) || look.character.image().as_ref() == Some(name)) {
                fs::remove_file(self.undo_path(&id))?;
            }
        }
        fs::remove_file(path)?;
        self.refreshed()
    }

    /// A trava também cria a pasta, na primeira vez.
    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(&self.dir)?;
        lock_file(&self.dir.join("look.lock"))
    }

    fn load(&self) -> io::Result<Loaded> {
        let raw = read_optional(&self.dir.join(LOOK))?;
        let look = raw.as_deref().map_or_else(|| Ok(Look::default()), Look::parse);
        Ok(Loaded { rev: rev_of(raw.as_deref()), raw, look })
    }

    /// Com a trava na mão.
    fn refreshed(&self) -> Result<View> {
        let loaded = self.load()?;
        let (look, error) = match loaded.look {
            Ok(look) => {
                self.keep_last_good(loaded.raw.as_deref());
                (look, None)
            }
            Err(broken) => (self.last_good()?, Some(broken)),
        };
        let undo = self.last_change(&loaded.rev)?.map(|(id, _)| id);
        let images = self.images()?;
        // A ordem dos nomes é a de idade (`character_stem`).
        let own_characters = images.iter().filter(|name| has_id(name, CHARACTER)).cloned().collect();
        Ok(View { look, rev: loaded.rev, error, characters: READY_CHARACTERS.map(str::to_owned).into(), images, own_characters, undo })
    }

    /// O `refreshed` depois de uma mudança, que pode ter deixado um fundo gerado sem uso.
    fn settled(&self) -> Result<View> {
        let mut view = self.refreshed()?;
        if self.drop_unused_backgrounds() {
            view.images = self.images()?;
        }
        Ok(view)
    }

    /// Tira a imagem de uma mudança que falhou. A falha pode vir depois da gravação: a que o `look.json` já cita fica.
    fn drop_uncited(&self, name: &ImageName) -> io::Result<()> {
        if read_optional(&self.dir.join(LOOK))?.is_some_and(|text| cites(&text, name)) {
            return Ok(());
        }
        fs::remove_file(self.image_path(name))
    }

    /// Apaga o fundo gerado que nem a aparência, nem a última que funcionou, nem um Desfazer cita, e diz se algum saiu. A falha só
    /// avisa: a mudança já está feita, e a próxima tenta de novo.
    fn drop_unused_backgrounds(&self) -> bool {
        self.unused_backgrounds()
            .and_then(|unused| {
                unused.iter().try_for_each(|name| fs::remove_file(self.image_path(name)))?;
                Ok(!unused.is_empty())
            })
            .unwrap_or_else(|error| {
                if warn_limit::allow(None, "look_background_kept") {
                    tracing::warn!(code = "look_background_kept", error = %error, "o fundo gerado que ninguém usa não pôde ser apagado");
                }
                true
            })
    }

    /// Pelo texto, e não pelo `background`: o arquivo quebrado também pode citar a imagem.
    fn unused_backgrounds(&self) -> io::Result<Vec<ImageName>> {
        let mut unused: Vec<ImageName> = self.images()?.into_iter().filter(|name| has_id(name, GENERATED)).collect();
        if unused.is_empty() {
            return Ok(unused);
        }
        let mut texts = Vec::new();
        for file in [LOOK, LAST_GOOD] {
            texts.extend(read_optional(&self.dir.join(file))?);
        }
        for id in self.undo_ids()? {
            texts.extend(self.change(&id)?.and_then(|change| change.before));
        }
        unused.retain(|name| !texts.iter().any(|text| cites(text, name)));
        Ok(unused)
    }

    /// Sem nenhum que se leia, o padrão.
    fn last_good(&self) -> io::Result<Look> {
        Ok(read_optional(&self.dir.join(LAST_GOOD))?.and_then(|raw| Look::parse(&raw).ok()).unwrap_or_default())
    }

    /// Sem `look.json` em vigor, a cópia sai: a aparência desfeita não volta como a última que funcionou. A falha só avisa, porque a
    /// aparência lida vale sem a cópia.
    fn keep_last_good(&self, raw: Option<&[u8]>) {
        let path = self.dir.join(LAST_GOOD);
        let kept = read_optional(&path).and_then(|saved| match raw {
            _ if saved.as_deref() == raw => Ok(()),
            Some(raw) => atomic_write(&path, raw),
            None => fs::remove_file(&path),
        });
        if let Err(error) = kept && warn_limit::allow(None, "look_last_good_unsaved") {
            tracing::warn!(code = "look_last_good_unsaved", error = %error, "a última aparência que funcionou não pôde ser guardada");
        }
    }

    /// Troca o `look.json`, só se ele ainda é o que se leu: o editor da pessoa não conhece a trava. Grava no alvo do link simbólico,
    /// que não é observado quando fica fora da pasta.
    fn swap(&self, rev: &str, next: Option<&[u8]>) -> Result<()> {
        let path = through_links(&self.dir.join(LOOK));
        if rev_of(read_optional(&path)?.as_deref()) != rev {
            return Err(LookError::Changed);
        }
        match next {
            Some(text) => atomic_write(&path, text)?,
            None => fs::remove_file(path)?,
        }
        Ok(())
    }

    /// Guarda o retrato antes do arquivo: a queda entre os dois só deixa um órfão, nunca uma mudança sem Desfazer.
    fn commit(&self, before: Option<&[u8]>, rev: &str, next: &Look, group: Option<&str>) -> Result<()> {
        let text = text_of(next)?;
        // Na mesma rodada, o retrato novo leva o começo dela e, com a mudança gravada, toma o lugar do anterior.
        let round = self.last_change(rev)?.filter(|(_, last)| group.is_some() && last.group.as_deref() == group);
        let (replaced, before) = match round {
            Some((id, last)) => (Some(id), last.before),
            None => (None, before.map(<[u8]>::to_vec)),
        };
        let mut ids = self.undo_ids()?;
        let order = ids.last().and_then(|last| undo_order(last)).map_or(1, |order| order + 1);
        let path = self.undo_path(&format!("{order:010}-{}", random_hex(4)));
        let change = Change { before, from: rev.to_owned(), after: rev_of(Some(&text)), group: group.map(str::to_owned) };
        fs::create_dir_all(self.dir.join(UNDO))?;
        atomic_write(&path, &serde_json::to_vec(&change).map_err(io::Error::from)?)?;
        if let Err(error) = self.swap(rev, Some(&text)) {
            // O que não sair fica órfão, e `last_change` o pula.
            let _ = fs::remove_file(path);
            return Err(error);
        }
        let stale = ids.split_off(ids.partition_point(|known| replaced.as_ref().is_none_or(|first| known < first)));
        let excess = (ids.len() + 1).saturating_sub(UNDO_MAX);
        self.drop_undo(ids[..excess].iter().chain(&stale));
        Ok(())
    }

    /// Tira os retratos que a mudança dispensou. A falha só avisa: o `look.json` já foi gravado.
    fn drop_undo<'a>(&self, ids: impl Iterator<Item = &'a String>) {
        for id in ids {
            if let Err(error) = fs::remove_file(self.undo_path(id)) && warn_limit::allow(None, "look_undo_kept") {
                tracing::warn!(code = "look_undo_kept", error = %error, "um Desfazer antigo da aparência não pôde ser apagado");
            }
        }
    }

    /// O retrato que o Desfazer volta com este `rev` no arquivo. O do fim que parte dele sem tê-lo mudado é órfão de uma queda e não
    /// conta; outro que não bate é de antes de uma edição à mão, e nada anterior a ela volta.
    fn last_change(&self, rev: &str) -> io::Result<Option<(String, Change)>> {
        for id in self.undo_ids()?.into_iter().rev() {
            match self.change(&id)? {
                Some(change) if change.after == rev => return Ok(Some((id, change))),
                Some(change) if change.from != rev => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    }

    /// Da mais velha para a mais nova.
    fn undo_ids(&self) -> io::Result<Vec<String>> {
        let mut ids: Vec<String> = file_names(&self.dir.join(UNDO))?
            .into_iter()
            .filter_map(|name| name.strip_suffix(".json").filter(|id| undo_order(id).is_some()).map(str::to_owned))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// O retrato que não se lê, editado à mão, é como se não existisse.
    fn change(&self, id: &str) -> io::Result<Option<Change>> {
        Ok(read_optional(&self.undo_path(id))?.and_then(|raw| serde_json::from_slice(&raw).ok()))
    }

    fn undo_path(&self, id: &str) -> PathBuf {
        self.dir.join(UNDO).join(format!("{id}.json"))
    }

    fn save_image(&self, picture: &Picture, stem: &str) -> Result<ImageName> {
        let file = format!("{stem}.{}", picture.extension);
        let name = ImageName::parse(&file).ok_or(LookError::ImageUnsupported)?;
        fs::create_dir_all(self.dir.join(IMAGES))?;
        atomic_write(&self.image_path(&name), &picture.bytes)?;
        Ok(name)
    }

    fn images(&self) -> io::Result<Vec<ImageName>> {
        let mut images: Vec<ImageName> = file_names(&self.dir.join(IMAGES))?.iter().filter_map(|name| ImageName::parse(name)).collect();
        images.sort();
        Ok(images)
    }

    fn image_path(&self, name: &ImageName) -> PathBuf {
        self.dir.join(IMAGES).join(name.as_str())
    }

    /// O caminho da imagem, só quando é um arquivo de verdade: link simbólico mostraria o que está fora da pasta.
    fn existing(&self, name: &ImageName) -> Result<PathBuf> {
        let path = self.image_path(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => Ok(path),
            Ok(_) => Err(LookError::ImageMissing),
            Err(error) if error.kind() == ErrorKind::NotFound => Err(LookError::ImageMissing),
            Err(error) => Err(error.into()),
        }
    }
}

/// O instante abre os 16 dígitos: pela data do arquivo, uma cópia da pasta embaralharia a ordem.
fn character_stem() -> String {
    format!("{CHARACTER}{:012x}{}", (wall_now() * 1000.0) as u64, random_hex(2))
}

fn cites(text: &[u8], name: &ImageName) -> bool {
    let name = name.as_str().as_bytes();
    text.windows(name.len()).any(|part| part == name)
}

fn has_id(name: &ImageName, prefix: &str) -> bool {
    let id = name.as_str().strip_prefix(prefix).and_then(|rest| rest.split_once('.')).map(|(id, _)| id);
    id.is_some_and(|id| id.len() == 16 && id.bytes().all(|digit| digit.is_ascii_hexdigit()))
}

fn undo_order(id: &str) -> Option<u64> {
    id.split_once('-')?.0.parse().ok()
}

fn text_of(look: &Look) -> io::Result<Vec<u8>> {
    let mut text = serde_json::to_vec_pretty(look)?;
    text.push(b'\n');
    Ok(text)
}

fn rev_of(raw: Option<&[u8]>) -> String {
    raw.map_or_else(|| ABSENT.to_owned(), sha256_hex)
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read_replaced(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Os arquivos da pasta, sem seguir link simbólico; pasta ausente é vazia.
fn file_names(dir: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() && let Ok(name) = entry.file_name().into_string() {
            names.push(name);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_undo_that_cannot_be_removed_does_not_stop_the_others() {
        let home = tempfile::tempdir().unwrap();
        let store = LookStore::new(home.path());
        let rev = store.view().unwrap().rev;
        let id = store.use_character(b"desenho".to_vec(), &rev).unwrap().undo.unwrap();
        store.drop_undo(["0000000000-gone".to_owned(), id].iter());
        assert_eq!(store.view().unwrap().undo, None);
    }

    #[test]
    fn a_change_that_fails_after_the_file_was_written_keeps_the_image_in_use() {
        let home = tempfile::tempdir().unwrap();
        let store = LookStore::new(home.path());
        let rev = store.view().unwrap().rev;
        let used = store.use_character(b"desenho".to_vec(), &rev).unwrap().own_characters.remove(0);
        store.drop_uncited(&used).unwrap();
        assert!(store.image(&used).is_ok());
        let unused = store.save_image(&Picture { bytes: Vec::new(), extension: "png" }, &random_hex(8)).unwrap();
        store.drop_uncited(&unused).unwrap();
        assert!(matches!(store.image(&unused), Err(LookError::ImageMissing)));
    }
}
