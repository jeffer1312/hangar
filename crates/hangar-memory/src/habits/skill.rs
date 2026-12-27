//! Hábitos que falam da mesma situação viram o rascunho de uma skill, que só é gravada quando o dono aprova.
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use super::{Book, Habit, State, words};
use crate::Error;

const SHARED_WORDS: usize = 2;
const MAX_BYTES: usize = 32 * 1024;
const STOP: [&str; 33] = [
    "quando", "para", "com", "uma", "que", "dos", "das", "nos", "nas", "pelo", "pela", "antes", "depois", "sempre", "cada", "the",
    "when", "with", "and", "for", "from", "into", "that", "this", "after", "before", "always", "ser", "usar", "use", "fazer",
    "novo", "nova",
];

fn subject(habit: &Habit) -> BTreeSet<String> {
    let mut about = words(&format!("{} {}", habit.trigger, habit.action));
    about.retain(|w| !STOP.contains(&w.as_str()));
    about
}

/// Grupos de dois ou mais hábitos que valem e dividem o assunto, do maior para o menor.
pub fn groups(book: &Book, now: i64) -> Vec<Vec<String>> {
    let mut groups: Vec<(BTreeSet<String>, Vec<String>)> = Vec::new();
    for habit in book.live().filter(|h| !h.skill && h.state(now) == State::Active) {
        let about = subject(habit);
        let trigger = habit.trigger.to_lowercase();
        let same = |ids: &[String]| ids.iter().filter_map(|id| book.get(id)).any(|h| h.trigger.to_lowercase() == trigger);
        match groups.iter_mut().find(|(core, ids)| core.intersection(&about).count() >= SHARED_WORDS || same(ids)) {
            Some((core, ids)) => {
                let shared: BTreeSet<String> = core.intersection(&about).cloned().collect();
                // Só o gatilho igual juntou: o assunto do grupo continua o do primeiro.
                if shared.len() >= SHARED_WORDS { *core = shared; }
                ids.push(habit.id.clone());
            }
            None => groups.push((about, vec![habit.id.clone()])),
        }
    }
    let mut found: Vec<Vec<String>> = groups.into_iter().map(|(_, ids)| ids).filter(|ids| ids.len() > 1).collect();
    found.sort_by_key(|ids| std::cmp::Reverse(ids.len()));
    found
}

pub struct Draft { pub name: String, pub content: String }

/// # Errors
/// Menos de dois hábitos conhecidos na lista.
pub fn draft(book: &Book, ids: &[String]) -> Result<Draft, Error> {
    let habits: Vec<&Habit> = ids.iter().filter_map(|id| book.get(id)).filter(|h| !h.dismissed).collect();
    let [first, _, ..] = habits.as_slice() else { return Err(Error::NotFound) };
    let mut triggers: Vec<&str> = Vec::new();
    for habit in &habits { if !triggers.contains(&habit.trigger.as_str()) { triggers.push(&habit.trigger); } }
    let when = triggers.join("; ");
    let description = serde_json::to_string(&format!("Jeito do dono de trabalhar. Use {when}.")).map_err(|_| Error::Invalid)?;
    let mut content = format!("---\nname: {}\ndescription: {description}\n---\n\n", first.id);
    for trigger in triggers {
        content.push_str(&format!("## {trigger}\n\n"));
        for habit in habits.iter().filter(|h| h.trigger == trigger) { content.push_str(&format!("- {}\n", habit.action)); }
        content.push('\n');
    }
    Ok(Draft { name: first.id.clone(), content })
}

/// Grava em `<skills>/<name>/SKILL.md`. Skill que já existe nunca é trocada.
///
/// # Errors
/// Nome ou conteúdo inválido, skill de mesmo nome ou disco indisponível.
pub fn save(skills: &Path, name: &str, content: &str) -> Result<std::path::PathBuf, Error> {
    let named = !name.is_empty() && name.len() <= 60 && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !named || content.trim().is_empty() || content.len() > MAX_BYTES || !content.starts_with("---\n") {
        return Err(Error::Invalid);
    }
    // O nome pode ter mudado depois do rascunho, e o agente usa o do cabeçalho.
    let renamed = |(at, line): (usize, &str)| if at == 1 && line.starts_with("name:") { format!("name: {name}\n") } else { line.to_owned() };
    let content: String = content.split_inclusive('\n').enumerate().map(renamed).collect();
    let dir = skills.join(name);
    std::fs::create_dir_all(skills)?;
    std::fs::create_dir(&dir).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { Error::Conflict } else { e.into() })?;
    let path = dir.join("SKILL.md");
    std::fs::File::create_new(&path)?.write_all(content.as_bytes())?;
    Ok(path)
}
