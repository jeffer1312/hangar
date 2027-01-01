//! A pasta `~/.hangar/assistant/look/`. Toda mudança relê o arquivo sob a trava antes de gravar: a edição feita à mão
//! nunca é coberta.
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use hangar_core::fs::{atomic_write, lock_file, read_replaced};
use hangar_core::ids::{random_hex, sha256_hex};
use serde::{Deserialize, Serialize};

use crate::model::{Broken, Character, ImageName, Look, PERSONALITY_MAX, Patch, PersonalityText, READY_CHARACTERS, View};
use crate::picture::{self, MAX_IMAGE_BYTES};

const LOOK: &str = "look.json";
const LAST_GOOD: &str = "last-good.json";
const PERSONALITY: &str = "personality.md";
const PERSONALITY_BEFORE: &str = "personality.before.md";
const IMAGES: &str = "images";
const UNDO: &str = "undo";
const UNDO_MAX: usize = 10;
/// O `rev` do arquivo que ainda não existe.
const ABSENT: &str = "absent";

/// A aparência guardada nesta máquina. Lê e grava o disco: no async, só em tarefa bloqueante.
#[derive(Clone, Debug)]
pub struct LookStore {
    dir: PathBuf,
}

/// Uma imagem de `images/`, com o tipo do conteúdo.
#[derive(Debug)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub media: &'static str,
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
    /// O `look.json` de antes, como estava; `None` quando ainda não existia.
    before: Option<String>,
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

    /// Muda quando a aparência ou a personalidade mudam: diz às telas que releiam.
    ///
    /// # Errors
    ///
    /// `Io`.
    pub fn stamp(&self) -> Result<String> {
        let (look, personality) = (self.view()?.rev, self.personality()?.rev);
        Ok(sha256_hex(format!("{look} {personality}").as_bytes()))
    }

    /// Muda os campos que vieram. Com a mesma chave em `group`, mudanças seguidas dividem um retrato, e um Desfazer volta todas.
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
        self.refreshed()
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
        let change = self.change(id)?.ok_or(LookError::UndoMissing)?;
        if ids.last().is_none_or(|last| last != id) || change.after != loaded.rev {
            return Err(loaded.look.map_or_else(LookError::Invalid, |_| LookError::Changed));
        }
        match change.before {
            Some(before) => atomic_write(&self.dir.join(LOOK), before.as_bytes())?,
            None => fs::remove_file(self.dir.join(LOOK))?,
        }
        fs::remove_file(self.undo_path(id))?;
        self.refreshed()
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
        self.refreshed()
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

    /// Grava o `personality.md` e guarda o de antes ao lado.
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
            if let Some(before) = before {
                atomic_write(&self.dir.join(PERSONALITY_BEFORE), &before)?;
            }
            atomic_write(&path, text.as_bytes())?;
        }
        self.personality()
    }

    /// Guarda a imagem com um nome sorteado.
    ///
    /// # Errors
    ///
    /// `ImageUnsupported`, `ImageTooLarge` e `Io`.
    pub fn add_image(&self, bytes: Vec<u8>) -> Result<ImageName> {
        let picture = picture::prepare(bytes)?;
        let file = format!("{}.{}", random_hex(8), picture.extension);
        let name = ImageName::parse(&file).ok_or(LookError::ImageUnsupported)?;
        fs::create_dir_all(self.dir.join(IMAGES))?;
        atomic_write(&self.image_path(&name), &picture.bytes)?;
        Ok(name)
    }

    /// Os bytes da imagem, com o tipo pelo conteúdo.
    ///
    /// # Errors
    ///
    /// `ImageMissing`, também para link simbólico; `ImageTooLarge` e `ImageUnsupported` para o arquivo posto à mão; `Io`.
    pub fn image(&self, name: &ImageName) -> Result<Image> {
        let path = self.existing(name)?;
        if fs::metadata(&path)?.len() > MAX_IMAGE_BYTES as u64 {
            return Err(LookError::ImageTooLarge);
        }
        let bytes = fs::read(path)?;
        let media = picture::media(&bytes).ok_or(LookError::ImageUnsupported)?;
        Ok(Image { bytes, media })
    }

    /// Apaga a imagem. A que está em uso sai antes da aparência: o personagem volta ao orbe, e o fundo fica sem imagem.
    ///
    /// # Errors
    ///
    /// `ImageMissing`, `Invalid` com o `look.json` quebrado e `Io`.
    pub fn delete_image(&self, name: &ImageName) -> Result<View> {
        let _lock = self.lock()?;
        let path = self.existing(name)?;
        let look = self.load()?.look.map_err(LookError::Invalid)?;
        let mut next = look.clone();
        if next.character.image().as_ref() == Some(name) {
            next.character = Character::default();
        }
        if next.background.as_ref() == Some(name) {
            next.background = None;
        }
        if next != look {
            atomic_write(&self.dir.join(LOOK), &text_of(&next)?)?;
        }
        // O Desfazer traria de volta uma imagem que não existe mais.
        for id in self.undo_ids()? {
            if self.change(&id)?.and_then(|change| change.before).is_some_and(|before| before.contains(name.as_str())) {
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
                let last_good = self.dir.join(LAST_GOOD);
                if let Some(raw) = loaded.raw && read_optional(&last_good)?.as_ref() != Some(&raw) {
                    atomic_write(&last_good, &raw)?;
                }
                (look, None)
            }
            Err(broken) => (self.last_good()?, Some(broken)),
        };
        let undo = match self.undo_ids()?.pop() {
            Some(id) => self.change(&id)?.filter(|change| change.after == loaded.rev).map(|_| id),
            None => None,
        };
        Ok(View { look, rev: loaded.rev, error, characters: READY_CHARACTERS.map(str::to_owned).into(), images: self.images()?, undo })
    }

    /// Sem nenhum que se leia, o padrão.
    fn last_good(&self) -> io::Result<Look> {
        Ok(read_optional(&self.dir.join(LAST_GOOD))?.and_then(|raw| Look::parse(&raw).ok()).unwrap_or_default())
    }

    /// Guarda o retrato antes do arquivo: a queda entre os dois só deixa um retrato que não serve, nunca uma mudança sem Desfazer.
    fn commit(&self, before: Option<&[u8]>, rev: &str, next: &Look, group: Option<&str>) -> io::Result<()> {
        let text = text_of(next)?;
        self.remember(before, rev, rev_of(Some(&text)), group)?;
        atomic_write(&self.dir.join(LOOK), &text)
    }

    fn remember(&self, before: Option<&[u8]>, rev: &str, after: String, group: Option<&str>) -> io::Result<()> {
        let mut ids = self.undo_ids()?;
        if let Some(last) = ids.last() && group.is_some()
            && let Some(change) = self.change(last)?.filter(|change| change.group.as_deref() == group && change.after == rev)
        {
            return atomic_write(&self.undo_path(last), &serde_json::to_vec(&Change { after, ..change })?);
        }
        fs::create_dir_all(self.dir.join(UNDO))?;
        let next = ids.last().and_then(|last| undo_order(last)).map_or(1, |order| order + 1);
        let id = format!("{next:010}-{}", random_hex(4));
        let change = Change { before: before.map(|raw| String::from_utf8_lossy(raw).into_owned()), after, group: group.map(str::to_owned) };
        atomic_write(&self.undo_path(&id), &serde_json::to_vec(&change)?)?;
        ids.push(id);
        for old in &ids[..ids.len().saturating_sub(UNDO_MAX)] {
            fs::remove_file(self.undo_path(old))?;
        }
        Ok(())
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
