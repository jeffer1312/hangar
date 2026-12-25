//! Os modos de permissão do app e a política do Codex que cada um representa.

/// `PERMISSION_POLICIES` do `lancador.py`: (nome na tela, approval_policy, sandbox_mode).
pub static MODES:[(&str,&str,&str);3] = [
    ("Ask for approval","on-request","read-only"),
    ("Approve for me","on-request","workspace-write"),
    ("Full Access","never","danger-full-access"),
];

/// (aprovação, sandbox) do modo do app pelo nome (sem caixa nem espaço nas pontas); fora da lista, nenhum.
pub fn policy_of(mode:&str) -> Option<(&'static str,&'static str)> {
    MODES.iter().find(|(name,..)|name.eq_ignore_ascii_case(mode.trim())).map(|&(_,approval,sandbox)|(approval,sandbox))
}

/// O inverso de `policy_of`: o modo do app de uma (aprovação, sandbox); fora dos três, nenhum.
pub fn mode_of(approval:&str,sandbox:&str) -> Option<&'static str> {
    MODES.iter().find(|&&(_,a,s)|a == approval && s == sandbox).map(|&(name,..)|name)
}

/// O menos permissivo de dois modos do app (a lista vai de Ask a Full Access); fora dela, nenhum.
pub fn least(a:&str,b:&str) -> Option<&'static str> {
    let rank = |mode:&str|MODES.iter().position(|(name,..)|name.eq_ignore_ascii_case(mode.trim()));
    Some(MODES[rank(a)?.min(rank(b)?)].0)
}
