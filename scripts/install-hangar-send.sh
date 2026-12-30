#!/usr/bin/env bash
# install-hangar-send.sh — instala o hangar-send NESTA máquina e ensina o Claude local a usar.
#
# Faz três coisas (idempotente; re-rodar atualiza):
#   1. symlink ~/.local/bin/hangar-send -> scripts/hangar-send deste clone;
#   2. insere/atualiza a seção "Sessões-irmãs" no ~/.claude/CLAUDE.md global (entre marcadores),
#      pra toda sessão Claude da máquina saber listar/mandar recado/parear/criar sessões;
#   3. symlink das skills do repo (skills/*) em ~/.claude/skills/ (ex: orquestrar), e os agentes delas
#      (skills/*/agents/*.md) no Claude e em cada home do Codex.
#
# Rode uma vez por máquina, do clone local:  ./scripts/install-hangar-send.sh
set -euo pipefail

REPO="$(cd "$(dirname "$(realpath "$0")")/.." && pwd)"
# Pacote: os links gravados fora do Hangar apontam para o `current`, não para a versão (a poda a
# apaga) nem para o checkout de antes da migração, de onde o motor git ainda roda passos. Rodando
# de outra pasta, quem instala é o instalador do `current`, para código e arquivos serem da mesma versão.
if [ -d "$HOME/.hangar/current" ]; then
    if [ "$(realpath "$HOME/.hangar/current")" = "$REPO" ]; then
        REPO="$HOME/.hangar/current"
    elif grep -q '"mode": "package"' "$HOME/.hangar/migration.json" 2>/dev/null \
            && [ -f "$HOME/.hangar/current/scripts/install-hangar-send.sh" ]; then
        echo "máquina no pacote: quem instala é o $HOME/.hangar/current/scripts/install-hangar-send.sh" >&2
        exec bash "$HOME/.hangar/current/scripts/install-hangar-send.sh" "$@"
    fi
fi

mkdir -p "$HOME/.local/bin"

# No Git Bash o `ln -s` COPIA e devolve 0. Uma copia se localiza pelo PROPRIO caminho: o
# hangar-send e o hangar-preview procuram a raiz da cópia em ~/.local/ (o `.env` em
# ~/.local/backend/) — os dois quebram, e o `ok: -> ` de antes dizia que tinha linkado. Por isso a checagem e `test -L` DEPOIS do ln, e nao o codigo de saida dele.
# O corpo do shim e o mesmo que o install.ps1 escreve, pras duas fontes nao divergirem (o unico
# byte que difere e a CAIXA da letra de unidade: o .ps1 gera /C/, o bash gera /c/ — equivalentes
# aqui); o PATH na frente e o que impede o `python3` de cair no atalho da Microsoft Store.
# No Linux o `ln` linka de verdade, `test -L` e verdadeiro e este ramo nunca roda.
linkar_bin() {
    origem=$1; destino=$2; corpo_exec=$3; ex_node=${4:-}
    ln -sf "$origem" "$destino"
    if [ -L "$destino" ]; then
        echo "ok: $destino -> $origem"
        return
    fi
    {
        echo "#!/bin/sh"
        echo "# Gerado pelo instalador do hangar (install.ps1 / install-hangar-send.sh)."
        echo "PATH='$HOME/.local/bin':\$PATH; export PATH"
        # Volta de versão põe na origem o script Node antigo, cujo shebang o sh não honra: esse vai pelo node.
        [ -n "$ex_node" ] && echo "case \$(head -n 1 '$origem' 2>/dev/null) in *node*) exec node '$origem' \"\$@\" ;; esac"
        echo "exec $corpo_exec \"\$@\""
    } > "$destino"
    chmod +x "$destino"
    echo "ok: $destino (copia -> shim; o ln do Git Bash nao linka, entao chama o script do repo)"
}

linkar_bin "$REPO/scripts/hangar-send"    "$HOME/.local/bin/hangar-send"    "'$REPO/scripts/hangar-send'"
linkar_bin "$REPO/scripts/hangar-preview" "$HOME/.local/bin/hangar-preview" "'$REPO/scripts/hangar-preview'" ex-node
linkar_bin "$REPO/scripts/hangar-doctor"  "$HOME/.local/bin/hangar-doctor"  "'$REPO/scripts/hangar-doctor'"
linkar_bin "$REPO/scripts/folha"          "$HOME/.local/bin/folha"          "'$REPO/scripts/folha'" ex-node
linkar_bin "$REPO/scripts/hangar-bench"   "$HOME/.local/bin/hangar-bench"   "'$REPO/scripts/hangar-bench'"
linkar_bin "$REPO/scripts/hangar-mcp-headers.sh" "$HOME/.local/bin/hangar-mcp-headers" "'$REPO/scripts/hangar-mcp-headers.sh'"
linkar_bin "$REPO/scripts/hangar-mcp-stdio.sh" "$HOME/.local/bin/hangar-mcp-stdio" "'$REPO/scripts/hangar-mcp-stdio.sh'"
# O registro, os agentes e o bloco do CLAUDE.md são subcomandos do hangar-server desta cópia.
HANGAR_SERVER="$REPO/scripts/hangar-server-command"
# No --update do checkout (o install.sh liga HANGAR_SERVER_OLD_WARNS) o binário achado pode ser mais
# antigo que este código: subcomando que ele não conhece vira aviso e o resto segue. Fora disso o
# binário veio junto com o código, e a falta é erro. Algo pulado assim, ou uma linha `erro:` de um
# subcomando que saiu 0 (conta pulada pelo registro), faz o script sair com 3 no fim, depois de tudo:
# quem chama mostra pendência, não "atualizado".
SERVER_SKIPPED=0
srv() {
    local err rc=0
    err=$(mktemp)
    "$HANGAR_SERVER" "$@" 2>"$err" || rc=$?
    cat "$err" >&2
    if [ "$rc" = 0 ] && grep -q '^erro:' "$err"; then
        SERVER_SKIPPED=1
    elif [ "$rc" = 2 ] && [ "${HANGAR_SERVER_OLD_WARNS:-0}" = 1 ] && grep -q 'subcomando desconhecido' "$err"; then
        echo "aviso: o hangar-server desta máquina é anterior a este código (não tem '$1'); rode ./scripts/install-server-binaries.sh e ./install.sh --update de novo" >&2
        rc=0
        SERVER_SKIPPED=1
    fi
    rm -f "$err"
    return "$rc"
}
srv mcp-register --root "$REPO"

mkdir -p "$HOME/.claude/skills"
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) msys=1 ;; *) msys= ;; esac
REPO_REAL="$(realpath "$REPO" 2>/dev/null || echo "$REPO")"

whatsapp_installed() {
    local rec="$HOME/.hangar/whatsapp-service/install.json"
    [ -f "$rec" ] || return 1
    local tag bin
    tag=$(sed -n 's/.*"tag"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$rec" | head -1)
    bin=$(sed -n 's/.*"binary"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$rec" | head -1)
    bin="${bin//\\\\/\\}"
    [ -n "$tag" ] && [ -n "$bin" ] && [ -f "$bin" ]
}

orchestration_active() {
    local cfg="$HOME/.hangar/orchestration-active.json"
    [ -f "$cfg" ] || return 0
    ! grep -Eq '"enabled"[[:space:]]*:[[:space:]]*false' "$cfg"
}

skill_enabled() {
    case "$1" in
        whatsapp) whatsapp_installed ;;
        orquestrar|orquestrar-auto|provar-tela) orchestration_active ;;
        *) return 0 ;;
    esac
}

link_points_to_hangar() {
    local dst="$1" target
    if [ -L "$dst" ]; then
        target="$(readlink "$dst" 2>/dev/null || true)"
        case "$target" in
            /*) ;;
            *) target="$(realpath -m "$(dirname "$dst")/$target" 2>/dev/null || printf '%s/%s' "$(dirname "$dst")" "$target")" ;;
        esac
        case "$target" in
            "$REPO/skills/"*|"$REPO_REAL/skills/"*|"$HOME/.hangar/current/skills/"*) return 0 ;;
            *) return 1 ;;
        esac
    fi
    [ -d "$dst" ] && [ -f "$dst/.hangar-managed" ]
}

remove_skill_link() {
    local dst="$1"
    if [ -L "$dst" ]; then
        if [ -n "$msys" ]; then
            cmd //c rmdir "$(cygpath -w "$dst")" 2>/dev/null || rm -f "$dst"
        else
            rm -f "$dst"
        fi
    elif [ -d "$dst" ] && [ -f "$dst/.hangar-managed" ]; then
        rm -rf "$dst"
    fi
}

# O `ln` do Git Bash copia em vez de ligar e não troca junção que já existe: no Windows quem liga é o `mklink`, com o lugar vazio.
make_skill_link() {
    local src="$1" dst="$2"
    if [ -n "$msys" ]; then
        local target
        # O `cygpath` pode seguir o `current` até a pasta da versão, que a poda apaga: só o HOME passa por ele.
        case "$src" in
            "$HOME"/*) target="$(cygpath -w "$HOME")$(printf '%s' "${src#"$HOME"}" | tr / '\\')" ;;
            *) target="$(cygpath -w "$src")" ;;
        esac
        cmd //c mklink //J "$(cygpath -w "$dst")" "$target" >/dev/null 2>&1 && [ -L "$dst" ]
    else
        ln -sfn "$src" "$dst" 2>/dev/null
    fi
}

for skill in "$REPO"/skills/*/; do
    [ -d "$skill" ] || continue
    name=$(basename "$skill")
    dst="$HOME/.claude/skills/$name"
    if ! skill_enabled "$name"; then
        if link_points_to_hangar "$dst"; then
            remove_skill_link "$dst"
            echo "ok: ~/.claude/skills/$name removido (recurso desativado)"
        fi
        continue
    fi
    if [ -n "$msys" ] && [ -L "$dst" ]; then
        # O servidor já liga as skills ao subir. A que passa pela pasta de uma versão quebraria na poda dela.
        if [ "$dst" -ef "${skill%/}" ] && [[ "$(readlink "$dst")" != */.hangar/versions/* ]]; then
            echo "ok: ~/.claude/skills/$name -> ${skill%/} (ja ligada)"
            continue
        fi
        remove_skill_link "$dst" || true
        if [ -L "$dst" ]; then
            # Copiar agora escreveria no destino do link.
            echo "erro: nao consegui trocar o link ~/.claude/skills/$name; apague-o a mao e rode de novo" >&2
            SERVER_SKIPPED=1
            continue
        fi
    fi
    # Destino que e DIRETORIO de verdade (nao symlink) tem que sair antes: o `ln` trata diretorio
    # como "ponha o link dentro" e criaria .../orquestrar/orquestrar. Isso acontece de verdade no
    # Git Bash do Windows, onde `ln -s` COPIA em vez de linkar — a primeira instalacao deixa uma
    # copia e a segunda falha com "cannot overwrite directory". No Linux o caminho normal e
    # symlink e este ramo nem roda.
    if [ -d "$dst" ] && [ ! -L "$dst" ]; then
        rm -rf "$dst"
        echo "  (removida copia anterior de $name — sera relinkada)"
    fi
    if make_skill_link "${skill%/}" "$dst"; then
        echo "ok: ~/.claude/skills/$name -> ${skill%/}"
    else
        # Sem symlink (MSYS sem privilegio, FS que nao suporta): copia, e DIZ que copiou — quem
        # ler isso precisa saber que um `git pull` nao vai atualizar essa skill sozinho.
        cp -r "${skill%/}" "$dst"
        : > "$dst/.hangar-managed"
        echo "ok: ~/.claude/skills/$name (COPIA — symlink indisponivel; re-rode apos git pull)"
    fi
done

# Limpa symlinks/cópias órfãs de skills removidas do repositório (ex.: migrar-python-rust), sem tocar em skills pessoais.
for dst in "$HOME/.claude/skills/"*; do
    [ -L "$dst" ] || [ -d "$dst" ] || continue
    name=$(basename "$dst")
    if link_points_to_hangar "$dst" && [ ! -d "$REPO/skills/$name" ]; then
        remove_skill_link "$dst"
        echo "ok: ~/.claude/skills/$name removido (skill não existe mais no repo)"
    fi
done

# Plugin do Hangar: entra só por `--plugin-dir` (backend e wrapper do `claude`). O link antigo na
# pasta de skills sai, porque o mesmo nome nos dois lugares deixa um erro em todo `/plugin`.
plugin_dst="$HOME/.claude/skills/hangar"
# Pasta `hangar` que não é o plugin é de outra pessoa e fica.
if ! grep -qs '"name": *"hangar"' "$plugin_dst/.claude-plugin/plugin.json"; then
    if [ -e "$plugin_dst" ] || [ -L "$plugin_dst" ]; then
        echo "aviso: ~/.claude/skills/hangar nao e o plugin do Hangar; ficou, e o /plugin pode acusar nome repetido" >&2
    fi
elif [ -L "$plugin_dst" ]; then
    # Só o link sai: `rm -rf` atravessaria a junção e apagaria o destino dela.
    if { [ -n "$msys" ] && cmd //c rmdir "$(cygpath -w "$plugin_dst")"; } || { [ -z "$msys" ] && rm -f "$plugin_dst"; }; then
        echo "ok: ~/.claude/skills/hangar removido (plugin vem por --plugin-dir)"
    else
        echo "aviso: nao consegui remover o link ~/.claude/skills/hangar; apague-o a mao" >&2
    fi
elif rm -rf "$plugin_dst"; then
    echo "ok: copia antiga do plugin em ~/.claude/skills/hangar removida"
else
    echo "aviso: nao consegui remover a copia antiga em ~/.claude/skills/hangar; apague-a a mao" >&2
fi

# Agentes das skills (ex.: preparar-plano da orquestrar): link no Claude, .toml em cada home do Codex.
srv agents-install --root "$REPO"

# O texto do bloco Sessões-irmãs vem dentro do hangar-server, que também o regrava ao subir: a atualização por
# pacote o leva sem rodar este script. No checkout o texto vai pela entrada, porque o binário pode ser anterior a
# ele e recusar a entrada vazia.
block_text="$REPO/crates/hangar-registration/src/claude_md_block.md"
if [ -f "$block_text" ]; then srv claude-md-block <"$block_text"; else srv claude-md-block </dev/null; fi

# Trava de vazamento: toda máquina que instala o hangar-send liga também os hooks git versionados
# (scripts/hooks/), senão o clone novo commita nome interno sem nada recusar. O pacote não é clone.
if [ -e "$REPO/.git" ]; then "$(dirname "$(realpath "$0")")/install-hooks.sh"; fi

# Algo ficou pulado (binário antigo ou `erro:` acima): o resto rodou, e a saída 3 vira pendência nos
# instaladores, que sempre passam HANGAR_SERVER_OLD_WARNS. O passo de atualização não passa: ali uma
# conta com `.claude.json` cortado faria todo passo falhar, e as linhas `erro:` já ficam na saída dele.
[ "$SERVER_SKIPPED" = 0 ] || [ -z "${HANGAR_SERVER_OLD_WARNS:-}" ] || exit 3
