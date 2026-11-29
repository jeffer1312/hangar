//! Escopos do projeto e exclusão local dos aliases no Git.
use super::{files, instructions_alias};
use crate::accounts::environment::AccountEnvironment;
use files::Error;
use std::{
    fs,
    io::Write,
    path::Path,
    time::Duration,
};

pub(super) use hangar_codex_instructions::projects::records;

pub(super) async fn prepare(
    env: &AccountEnvironment,
    codex: &Path,
    cwd: Option<&Path>,
) -> Result<(), Error> {
    let store = codex.join(".hangar-instrucoes");
    let scopes = hangar_codex_instructions::projects::scopes(codex, cwd, files::object)?;
    for directory in scopes {
        let source = instructions_alias::source(&directory)?;
        if source.is_some() {
            exclude(env, &directory).await?;
        }
        instructions_alias::apply(
            &directory.join("AGENTS.override.md"),
            source.as_deref(),
            &store,
            env,
        )?;
    }
    Ok(())
}

async fn exclude(env: &AccountEnvironment, directory: &Path) -> Result<(), Error> {
    let result = crate::command_capture::capture(
        vec![
            "git".into(),
            "-C".into(),
            directory.to_string_lossy().into_owned(),
            "rev-parse".into(),
            "--git-path".into(),
            "info/exclude".into(),
        ],
        env.clone(),
        Duration::from_secs(5),
    )
    .await;
    let Ok(result) = result else {
        return Ok(());
    };
    let path = crate::transcript::py::strip(&result.stdout);
    if !result.success || path.is_empty() {
        return Ok(());
    }
    let path = Path::new(path);
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        directory.join(path)
    };
    let write = || -> Result<(), std::io::Error> {
        let text = if path.exists() {
            fs::read_to_string(&path)?
        } else {
            String::new()
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines = crate::transcript::py::splitlines(&text);
        if lines.contains(&"AGENTS.override.md") {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        if !lines.is_empty() && lines.last() != Some(&"") {
            file.write_all(b"\n")?;
        }
        file.write_all(b"AGENTS.override.md\n")
    };
    write()?;
    Ok(())
}

#[cfg(all(test,unix))]
#[tokio::test]
async fn exclude_write_failure_is_visible_before_alias_publication() {
 use std::os::unix::fs::PermissionsExt;
 let dir=tempfile::tempdir().unwrap();let bin=dir.path().join("bin");fs::create_dir(&bin).unwrap();let script=bin.join("git");
 fs::write(&script,"#!/bin/sh\nprintf '.'\n").unwrap();fs::set_permissions(script,fs::Permissions::from_mode(0o700)).unwrap();
 let env=AccountEnvironment::from_pairs([("HOME",dir.path().to_string_lossy().into_owned()),("PATH",bin.to_string_lossy().into_owned())]);
 assert!(exclude(&env,dir.path()).await.is_err());assert!(!dir.path().join("AGENTS.override.md").exists());
}
