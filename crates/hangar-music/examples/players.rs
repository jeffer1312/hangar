//! Lista os players do controle de mídia do sistema (MPRIS no Linux, SMTC no Windows).
//! Uso: `players` lista; `players pause` pausa os que tocam; `players pause|play <id>` comanda um.

use std::sync::Arc;

use hangar_music::system::SystemPlayers;
use hangar_music::{Command, Playback, PlayerId, SystemClock};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let Some(system) = hangar_music::system::local(Arc::new(SystemClock)) else {
        println!("sem leitor do controle de mídia nesta plataforma");
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let players = list(&*system).await;
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => {}
        ["pause"] => {
            for player in players.iter().filter(|player| player.playback == Playback::Playing) {
                send(&*system, &player.id, &Command::Pause).await;
            }
            list(&*system).await;
        }
        [action @ ("pause" | "play"), id] => {
            let command = if *action == "pause" { Command::Pause } else { Command::Play };
            send(&*system, &PlayerId((*id).to_owned()), &command).await;
            list(&*system).await;
        }
        _ => eprintln!("uso: players [pause | pause <id> | play <id>]"),
    }
}

async fn list(system: &dyn SystemPlayers) -> Vec<hangar_music::Player> {
    match system.list().await {
        Ok(players) => {
            for player in &players {
                println!("{player:#?}");
            }
            players
        }
        Err(error) => {
            eprintln!("lista: {error}");
            std::process::exit(1);
        }
    }
}

async fn send(system: &dyn SystemPlayers, id: &PlayerId, command: &Command) {
    match system.send(id, command).await {
        Ok(()) => println!("{command:?} -> {}", id.0),
        Err(error) => eprintln!("{command:?} -> {}: {error}", id.0),
    }
}
