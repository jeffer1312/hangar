//! Lê a saída de um comando que falhou: erro do código, máquina sem o que o projeto pede ou compilado que não serve.
//! É por texto, e por isso o que não se reconhece é sempre erro do código.

/// A linha mostra que falta algo nesta máquina.
pub fn lacks_something(line: &str) -> bool {
    line.contains("failed to run custom build command for")
        || line.contains("is not installed for the toolchain")
        || (line.contains("error: toolchain '") && line.contains("' is not installed"))
        || line.contains("target may not be installed")
        || line.contains("error: no such command:")
        || line.contains("error: linking with")
        || line.contains("error: linker ")
        || line.contains(": cannot open shared object file")
}

/// Erro que só aparece quando o que já estava compilado não combina com os fontes.
pub fn stale_build(line: &str) -> bool {
    line.contains("found possibly newer version of crate")
        || line.contains("compiled by an incompatible version of rustc")
        || line.contains("internal compiler error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_error_is_never_blamed_on_the_machine() {
        for line in ["error[E0432]: unresolved import `a`", "test a::b ... FAILED", "assertion `left == right` failed", "error: could not compile `a` (lib)"] {
            assert!(!lacks_something(line) && !stale_build(line), "{line}");
        }
        assert!(lacks_something("error: linking with `cc` failed: exit status: 1"));
        assert!(lacks_something("x: error while loading shared libraries: libfoo.so.1: cannot open shared object file: No such file"));
        assert!(stale_build("error[E0460]: found possibly newer version of crate `a` which `b` depends on"));
    }
}
