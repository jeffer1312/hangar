use hangar_api::assistant::Settings;
use hangar_assistant::assistant_here;

fn settings(enabled: bool, enabled_at: Option<&str>) -> Settings {
    Settings { enabled, beta: true, enabled_at: enabled_at.map(str::to_owned), ..Settings::default() }
}

/// Fica com o Assistente a máquina ativa que ligou primeiro (empate pelo nome); desligado em todas, ele é desta, para a
/// resposta de desligado sair daqui.
#[test]
fn the_assistant_is_here_unless_a_peer_has_it_on_first() {
    let off = settings(false, None);
    let early = settings(true, Some("2026-12-15T10:00:00Z"));
    let late = settings(true, Some("2026-12-16T10:00:00Z"));
    let peer = |settings: &Settings, name: &str| (settings.clone(), name.to_owned());
    let cases = [
        ("desligado aqui e sem peer", &off, vec![], true),
        ("desligado aqui e nos peers", &off, vec![peer(&off, "b")], true),
        ("desligado aqui, ligado num peer", &off, vec![peer(&late, "b")], false),
        ("ligado aqui primeiro", &early, vec![peer(&late, "b")], true),
        ("ligado antes no peer", &late, vec![peer(&early, "b")], false),
        ("mesma hora, o nome desempata a favor daqui", &early, vec![peer(&early, "b")], true),
        ("mesma hora, o nome desempata a favor do peer", &early, vec![peer(&early, "0")], false),
        ("peer fora do Beta não conta", &off, vec![(Settings { beta: false, ..late.clone() }, "b".into())], true),
    ];
    for (case, local, peers, here) in cases {
        assert_eq!(assistant_here(local, "a", &peers), here, "{case}");
    }
}
