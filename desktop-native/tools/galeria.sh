#!/usr/bin/env bash
# Galeria de estados de uma tela do hangar-native:
#   desktop-native/tools/galeria.sh <tela> [--no-build] [--no-video] [--states s1,s2] [--out <pasta>] [--mock <html|pasta>]
#
# Compila o app uma vez (scripts/cargo-pinned), abre cada estado com dados falsos
# (HANGAR_SETUP_DEMO, setup-fake-bootstrap.sh, fixtures *_fixture.py, HANGAR_NATIVE_UI_MAP),
# tira print PNG e vídeo curto da animação, e monta as folhas (lado a lado com o mock quando houver)
# usando o comando `folha`. Saída padrão em /tmp/galeria/<tela>/.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd -P)
source "$SCRIPT_DIR/ui_map.sh"

usage() {
    cat <<'EOF'
Uso: desktop-native/tools/galeria.sh <tela> [opções]

Telas disponíveis:
  instalador       Assistente de instalação (todos os estados + comparação com o mock)
  assistant-cards  Painel "Esperando você" do Assistente (grupos, cartões, seleção, Desfazer e vazio)
  assistant-board  Quadro do Assistente: orbe, robô com a folha Aparência, teal com capivara, imagem de fundo, claro, vazio, erro, dona fora do ar, a personalidade própria, a mudança com Desfazer, a Agenda sem conta, cada passo do "Criar o meu" personagem, um próprio em uso e a novidade (sidebar_fixture.py)
  computer-steps   Cartão do Computer Use na conversa: rodando, muitas etapas, acabou, parou e a novidade
  costs            Custos com o limite semanal e a página desde a renovação de uma conta (costs_fixture.py)
  new-chat         Caixa de nova conversa da Central: pronta, branch já aberta e os menus de pasta, branch e conta (new_chat_fixture.py)
  sidebar          Lista de sessões (Conversas e Barra lateral), editor das linhas e a cena ao vivo (sidebar_fixture.py)
  main-machine     Máquina principal: escolha, marcadas, enviando, pronto, falha, ao vivo, a página com o que falta decidir e com a última mudança, e a tela de decidir em cada passo (sidebar_fixture.py)
  outside-apps     Hangar em outros apps: escolha, passos, autorizar, mais de um pedido, conectado, a página sem app, com um em uso, com um que ficou noutra máquina e com o que ele fez, os avisos da máquina principal, e a novidade (sidebar_fixture.py)
  sheet            Moldura da janela: folha única e com divisórias, na Central e na conversa, em painéis colados, soltos e abas (sidebar_fixture.py)
  work-blocks      Conversa com o trabalho do agente em blocos e a faixa atrás da caixa de mensagem: claro, escuros, Claude, solta, rodando e grupo (sidebar_fixture.py)
  composer-footer  Rodapé da conversa e caixa de mensagem: normal, com tudo ligado, estreito, sem git, escuro e o cartão de contexto (sidebar_fixture.py)
  side-panel       Painel lateral: revisão pronta e bloqueada, ticket, sessão parada, estreito, escuro, Claude e o menu de ações (sidebar_fixture.py)
  music-player     Player do PC: cartão, faixa, escondido, o ajuste na Aparência e a novidade (sidebar_fixture.py)
  dictation        Ditado: pílula com o limite, áudios do rascunho, tirar, Desfazer, parada no limite e áudio guardado (sidebar_fixture.py)
  transcription-models  Modelos da transcrição na página Voz: lista, medindo, chave recusada, serviço sem lista e sem internet (sidebar_fixture.py)
  voice            Cartão da voz: quem fala (Codex, Google, Google sem login), o que ela lembra sem a Memória, o que foi feito e o aviso do que não foi; e a orbe em cada estado, no painel da direita e na lista (sidebar_fixture.py)

Opções:
  --no-build          Pula o `scripts/cargo-pinned build` e usa o binário já compilado
  --no-video          Não grava vídeo curto (gera só PNGs e folhas)
  --states a,b,c      Captura apenas os estados listados (separados por vírgula)
  --out <pasta>       Pasta de saída (padrão: /tmp/galeria/<tela>)
  --mock <caminho>    HTML do mock ou pasta com prints mock-<estado>.png / <estado>.png
  -h, --help          Mostra esta ajuda

Variáveis de ambiente:
  GALERIA_MONITOR     Monitor alvo (padrão: primeiro monitor com scale 1)
  GALERIA_VIDEO_SECS  Duração do vídeo curto em segundos (padrão: 1.8)
  GALERIA_WIDTH       Largura da janela (padrão: 1280; dictation: 964, a do mock)
  GALERIA_HEIGHT      Altura da janela (padrão: 760; dictation: 480; transcription-models e voice: 860; main-machine e outside-apps: 960)
  GALERIA_LOOK        Pasta de configuração do app de onde copiar o tema (new-chat, sidebar, dictation, transcription-models e voice)
EOF
}

SCREEN=""
DO_BUILD=1
DO_VIDEO=1
ONLY_STATES=""
OUT_DIR=""
MOCK_SRC=""

while (($# > 0)); do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --no-build) DO_BUILD=0 ;;
        --no-video) DO_VIDEO=0 ;;
        --states) ONLY_STATES=${2:?--states precisa da lista}; shift ;;
        --out) OUT_DIR=${2:?--out precisa da pasta}; shift ;;
        --mock) MOCK_SRC=${2:?--mock precisa do caminho}; shift ;;
        -*) echo "galeria: opção desconhecida: $1" >&2; usage >&2; exit 2 ;;
        *)
            if [[ -z $SCREEN ]]; then SCREEN=$1
            else echo "galeria: argumento extra: $1" >&2; usage >&2; exit 2; fi ;;
    esac
    shift
done

[[ -n $SCREEN ]] || { usage >&2; exit 2; }

OUT_DIR=${OUT_DIR:-/tmp/galeria/$SCREEN}
WIN_W=${GALERIA_WIDTH:-1280}
WIN_H=${GALERIA_HEIGHT:-760}
VIDEO_SECS=${GALERIA_VIDEO_SECS:-1.8}

need() {
    command -v "$1" >/dev/null 2>&1 || { echo "galeria: comando obrigatório ausente: $1" >&2; exit 1; }
}
need hyprctl
need grim
need jq
need folha
if ((DO_VIDEO)); then need wf-recorder; fi

mkdir -p "$OUT_DIR"
rm -f "$OUT_DIR"/folha-*.png "$OUT_DIR"/folha-*.txt

T_START=$(date +%s%3N)
T_BUILD_MS=0
T_MOCK_MS=0
T_CAP_MS=0
T_SHEET_MS=0

# 1. Compilação única pelo scripts/cargo-pinned
if ((DO_BUILD)); then
    echo "galeria: compilando hangar-native via scripts/cargo-pinned..."
    t0=$(date +%s%3N)
    (cd "$REPO_ROOT" && scripts/cargo-pinned build --manifest-path ../desktop-native/Cargo.toml)
    t1=$(date +%s%3N)
    T_BUILD_MS=$((t1 - t0))
fi

BINARY=""
for cand in \
    "$REPO_ROOT/crates/target/debug/hangar-native" \
    "${CARGO_TARGET_DIR:-$HOME/.cache/cargo/target}/debug/hangar-native"; do
    if [[ -x $cand ]]; then BINARY=$cand; break; fi
done
[[ -n $BINARY ]] || { echo "galeria: binário hangar-native não encontrado; rode sem --no-build" >&2; exit 1; }

# Descobre Chromium (Playwright ou sistema) para renderizar mock HTML quando fornecido.
find_chrome() {
    local c
    for c in chromium google-chrome google-chrome-stable; do
        if command -v "$c" >/dev/null 2>&1; then command -v "$c"; return 0; fi
    done
    c=$(ls -1d "$HOME"/.cache/ms-playwright/chromium-*/chrome-linux*/chrome 2>/dev/null | sort -V | tail -n 1 || true)
    if [[ -n $c && -x $c ]]; then echo "$c"; return 0; fi
    return 1
}

# Renderiza um estado específico do mock HTML autocontido em exatamente WIN_W x WIN_H.
render_mock_html_state() {
    local html=$1 mock_key=$2 dest=$3 chrome=$4
    local tmp_html="$OUT_DIR/.mock-${mock_key}.html"
    local budget=1200
    [[ $mock_key == "cn1" ]] && budget=450
    [[ $mock_key == "fim" ]] && budget=1800
    python3 - "$html" "$mock_key" "$tmp_html" "$WIN_W" "$WIN_H" <<'PY'
import sys, pathlib
src, key, out, w, h = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
html = pathlib.Path(src).read_text(encoding="utf-8")
inject = f"""
<style>
html,body{{margin:0!important;padding:0!important;overflow:hidden!important;background:#07080a!important;width:{w}px!important;height:{h}px!important}}
.bar{{display:none!important}}
.fr{{width:{w}px!important;height:{h}px!important;border:0!important;border-radius:0!important;aspect-ratio:auto!important}}
#stage{{width:{w}px!important;height:{h}px!important;transform:none!important}}
</style>
<script>
(function(){{
  const k = {key!r};
  if (typeof LIVE !== 'undefined' && LIVE) {{ clearInterval(LIVE); LIVE = null; }}
  const st = document.getElementById('stage');
  if (k === 'inst' && typeof inst === 'function') {{
    st.innerHTML = '<div class="app ray">' + inst() + '</div>';
  }} else if (typeof go === 'function') {{
    go(k);
  }}
  if (typeof fit === 'function') fit();
  st.style.transform = 'none';
}})();
</script>
"""
pathlib.Path(out).write_text(html + inject, encoding="utf-8")
PY
    "$chrome" \
        --headless=new \
        --no-sandbox \
        --disable-gpu-sandbox \
        --hide-scrollbars \
        --force-device-scale-factor=1 \
        --window-size="${WIN_W},${WIN_H}" \
        --virtual-time-budget="$budget" \
        --screenshot="$dest" \
        "file://${tmp_html}" >/dev/null 2>&1 || echo "galeria: aviso: o Chromium falhou no print do mock '$mock_key'" >&2
    rm -f "$tmp_html"
    [[ -s $dest ]] || echo "galeria: aviso: o mock '$mock_key' não gerou print; o estado fica sem comparação" >&2
}

# Prepara monitor secundário (sem foco) no Hyprland para nunca puxar o mouse nem o teclado do usuário.
STAGE_MON=""
STAGE_WS=""
ACTIVE_PID=""
REC_PID=""
FIXTURE_PID=""
TMP_ROOT=$(mktemp -d /tmp/galeria-work-XXXXXX)
HYPR_LUA=0

hypr_detect() {
    # Sem a configuração em Lua, o eval só avisa na saída e termina com 0.
    local reply
    if reply=$(hyprctl eval 'return true' 2>&1) && [[ $reply != *"only supported"* ]]; then HYPR_LUA=1; fi
}

hypr_exec_floating_silent() {
    local ws=$1 w=$2 h=$3 cmd=$4
    local spec="[workspace ${ws} silent; float; no_initial_focus; no_dim; size ${w} ${h}; center] ${cmd}"
    if ((HYPR_LUA)); then
        local escaped
        escaped=$(python3 -c 'import sys, json; print(json.dumps(sys.argv[1]))' "$spec")
        hyprctl eval "hl.dispatch(hl.dsp.exec_cmd(${escaped}))" >/dev/null
    else
        hyprctl dispatch exec "$spec" >/dev/null
    fi
}

cleanup() {
    if [[ -n $REC_PID ]] && kill -0 "$REC_PID" 2>/dev/null; then
        kill -INT "$REC_PID" 2>/dev/null || true
        wait "$REC_PID" 2>/dev/null || true
    fi
    if [[ -n $ACTIVE_PID ]] && kill -0 "$ACTIVE_PID" 2>/dev/null; then
        kill "$ACTIVE_PID" 2>/dev/null || true
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            kill -0 "$ACTIVE_PID" 2>/dev/null || break
            sleep 0.1
        done
        kill -9 "$ACTIVE_PID" 2>/dev/null || true
    fi
    if [[ -n $FIXTURE_PID ]]; then kill "$FIXTURE_PID" 2>/dev/null || true; fi
    rm -rf "$TMP_ROOT"
}
trap cleanup EXIT INT TERM

setup_hypr_stage() {
    hypr_detect
    local mons
    mons=$(hyprctl monitors -j)
    if [[ -n ${GALERIA_MONITOR:-} ]]; then
        STAGE_MON=$GALERIA_MONITOR
    else
        # Prefere monitor sem foco e com sdrSaturation == 1 (evita distorção de saturação e nunca pega o mouse do usuário).
        STAGE_MON=$(jq -r '
            ([.[] | select(.focused == false and (.sdrSaturation // 1) == 1 and .scale == 1)] | first.name)
            // ([.[] | select(.focused == false and (.sdrSaturation // 1) == 1)] | first.name)
            // ([.[] | select(.focused == false)] | first.name)
            // (.[0].name)
        ' <<<"$mons")
    fi
    # Usa o workspace já visível naquele monitor: não chama focusmonitor nem focus workspace.
    STAGE_WS=$(jq -r --arg mon "$STAGE_MON" '.[] | select(.name == $mon) | .activeWorkspace.id' <<<"$mons")
    echo "galeria: capturando no monitor $STAGE_MON (workspace $STAGE_WS, sem roubar foco/mouse)"
}

# Abre o hangar-native isolado em XDG_CONFIG_HOME temporário, espera renderizar, grava vídeo curto e tira PNG.
capture_app_state() {
    # wait_id: peça que só existe com o estado montado (vazio = basta o primeiro quadro).
    local state=$1 env_extra=$2 settle_ms=${3:-450} wait_id=${4:-}
    local cfg="$TMP_ROOT/cfg-$state"
    local map="$TMP_ROOT/uimap-$state.json"
    local log="$TMP_ROOT/stderr-$state.log"
    local png="$OUT_DIR/$state.png"
    local mp4="$OUT_DIR/$state.mp4"
    mkdir -p "$cfg"

    local before_pids
    before_pids=$(hyprctl clients -j | jq -c '[.[] | select(.class == "com.hangar.native") | .pid]')

    local cmd="sh -c \"XDG_CONFIG_HOME='$cfg' HANGAR_NATIVE_UI_MAP='$map' $env_extra '$BINARY' 2>'$log'\""
    hypr_exec_floating_silent "$STAGE_WS" "$WIN_W" "$WIN_H" "$cmd"

    # Espera a nova janela aparecer no workspace do monitor secundário e captura seu PID + geometria.
    local client="" deadline=$((SECONDS + 20))
    while ((SECONDS < deadline)); do
        client=$(hyprctl clients -j | jq -c --argjson ws "$STAGE_WS" --argjson before "$before_pids" '
            map(select(.workspace.id == $ws and .class == "com.hangar.native" and (.pid as $p | $before | index($p) | not))) | last // empty
        ')
        if [[ -n $client ]]; then break; fi
        if grep -q "panicked at" "$log" 2>/dev/null; then break; fi
        sleep 0.1
    done
    if [[ -z $client ]]; then
        echo "galeria: janela do estado '$state' não abriu no monitor $STAGE_MON (workspace $STAGE_WS)" >&2
        if [[ -s $log ]]; then tail -n 20 "$log" >&2; fi
        return 1
    fi

    ACTIVE_PID=$(jq -r '.pid' <<<"$client")
    export UI_MAP="$map"
    export UI_MAP_PID="$ACTIVE_PID"

    # Aguarda primeiro quadro no UI map (garante que GPUI terminou o primeiro paint).
    local map_deadline=$((SECONDS + 15))
    while ((SECONDS < map_deadline)); do
        if [[ -s $map ]] && jq -e '.seq >= 1' "$map" >/dev/null 2>&1; then break; fi
        sleep 0.05
    done

    if [[ -n $wait_id ]]; then ui_map_wait "$wait_id" 20 || echo "galeria: aviso: '$state' pode não ter montado" >&2; fi

    # Relê geometria final (o compositor pode ter centralizado/ajustado após mapear).
    client=$(hyprctl clients -j | jq -c --argjson pid "$ACTIVE_PID" 'map(select(.pid == $pid)) | first // empty')
    local wx wy ww wh geom
    read -r wx wy ww wh < <(jq -r '"\(.at[0]) \(.at[1]) \(.size[0]) \(.size[1])"' <<<"$client")
    geom="${wx},${wy} ${ww}x${wh}"

    # Vídeo curto da animação em RGB lossless (evita lavagem cinza de yuvj420p do wf-recorder) e depois BT.709 fiel.
    if ((DO_VIDEO)); then
        sleep "${PREVIEW_WAIT:-0}"
        local raw_vid="$TMP_ROOT/raw-$state.mkv"
        rm -f "$mp4" "$raw_vid"
        wf-recorder -g "$geom" -c libx264rgb -p crf=0 -p preset=ultrafast -f "$raw_vid" >/dev/null 2>&1 &
        REC_PID=$!
        # A cena ao vivo da barra só começa a mudar depois de 4 s.
        if [[ $SCREEN/$state == sidebar/ao-vivo && -z ${GALERIA_VIDEO_SECS:-} ]]; then sleep 16
        elif [[ $SCREEN/$state == main-machine/*live && -z ${GALERIA_VIDEO_SECS:-} ]]; then sleep 20
        else sleep "$VIDEO_SECS"; fi
        kill -INT "$REC_PID" 2>/dev/null || true
        wait "$REC_PID" 2>/dev/null || true
        REC_PID=""
        if [[ -s $raw_vid ]]; then
            ffmpeg -y -v error -i "$raw_vid" \
                -vf "scale=in_range=full:out_range=tv:out_color_matrix=bt709,format=yuv420p" \
                -c:v libx264 -preset veryfast -crf 18 \
                -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv \
                -movflags +faststart -an "$mp4"
            rm -f "$raw_vid"
        fi
    else
        python3 -c "import time; time.sleep(${settle_ms}/1000.0)"
    fi

    # Se o estado tem animação de entrada mais longa (ex.: celebração), garante conclusão antes do PNG.
    if ((settle_ms > 500)); then
        ui_map_settle 250 5 >/dev/null 2>&1 || true
    fi

    grim -g "$geom" "$png"

    kill "$ACTIVE_PID" 2>/dev/null || true
    for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
        kill -0 "$ACTIVE_PID" 2>/dev/null || break
        sleep 0.1
    done
    kill -9 "$ACTIVE_PID" 2>/dev/null || true
    ACTIVE_PID=""
}

state_selected() {
    local s=$1
    [[ -z $ONLY_STATES ]] && return 0
    [[ ",$ONLY_STATES," == *",$s,"* ]]
}

# ==============================================================================
# Definição das telas
# ==============================================================================
run_instalador() {
    # Formato: "estado_app:chave_mock:settle_ms:fake_scenario"
    # chave_mock vazia = estado sem par direto no mock HTML (vai na folha de extras).
    local specs=(
        "q1:q1:500:ok"
        "q2:q2:500:ok"
        "q3:q3:500:ok"
        "install:inst:600:ok"
        "slow:slow:500:ok"
        "error:err:500:erro"
        "connect:cn0:500:ok"
        "connect-linking:cn1:500:ok"
        "connect-ready:cn2:500:ok"
        "tailscale:ts:500:tailscale"
        "phone:cel:500:ok"
        "done-pending:fim:1100:pendencia"
        "ja-instalado::500:erro"
        "phone-pending::500:ok"
        "done::1100:ok"
    )

    local mock_html=""
    local mock_dir=""
    if [[ -n $MOCK_SRC ]]; then
        if [[ -f $MOCK_SRC ]]; then mock_html=$MOCK_SRC
        elif [[ -d $MOCK_SRC ]]; then mock_dir=$MOCK_SRC
        else echo "galeria: --mock não existe: $MOCK_SRC" >&2; exit 2; fi
    elif [[ -d "$REPO_ROOT/desktop-native/mocks/instalador" ]]; then
        # Regra do repositório: prints aprovados versionados têm prioridade; HTML entra só por --mock explícito.
        mock_dir="$REPO_ROOT/desktop-native/mocks/instalador"
    fi

    # Passo A: invalida mocks anteriores na saída (mudança de --mock, pasta ou dimensões) e gera/copia os atuais.
    local t0 t1
    t0=$(date +%s%3N)
    mkdir -p "$OUT_DIR"
    if [[ -n $mock_dir && $(cd -- "$mock_dir" && pwd -P) == $(cd -- "$OUT_DIR" && pwd -P) ]]; then
        echo "galeria: --mock e --out são a mesma pasta; a limpeza apagaria os prints de referência" >&2
        exit 2
    fi
    rm -f "$OUT_DIR"/mock-*.png
    local chrome=""
    if [[ -n $mock_html ]]; then
        chrome=$(find_chrome || true)
        if [[ -n $chrome ]]; then
            echo "galeria: gerando prints de referência do mock HTML..."
            for spec in "${specs[@]}"; do
                IFS=: read -r st mkey _ _ <<<"$spec"
                state_selected "$st" || continue
                [[ -n $mkey ]] || continue
                render_mock_html_state "$mock_html" "$mkey" "$OUT_DIR/mock-${st}.png" "$chrome"
            done
        else
            echo "galeria: aviso: Chromium não encontrado; pulando prints do mock HTML" >&2
        fi
    elif [[ -n $mock_dir ]]; then
        for spec in "${specs[@]}"; do
            IFS=: read -r st _ _ _ <<<"$spec"
            state_selected "$st" || continue
            # Aceita os dois formatos anunciados na ajuda, priorizando `<estado>.png` sobre `mock-<estado>.png`.
            if [[ -f "$mock_dir/${st}.png" ]]; then
                cp "$mock_dir/${st}.png" "$OUT_DIR/mock-${st}.png"
            elif [[ -f "$mock_dir/mock-${st}.png" ]]; then
                cp "$mock_dir/mock-${st}.png" "$OUT_DIR/mock-${st}.png"
            else
                echo "galeria: aviso: sem print aprovado para '$st' em $mock_dir; o estado fica sem comparação" >&2
            fi
        done
    fi
    t1=$(date +%s%3N)
    T_MOCK_MS=$((t1 - t0))

    # Passo B: captura todos os estados reais no hangar-native.
    t0=$(date +%s%3N)
    setup_hypr_stage
    local fake_bs="$SCRIPT_DIR/setup-fake-bootstrap.sh"
    local paired=()
    local extras=()
    local all_app=()
    local selected_states=()

    for spec in "${specs[@]}"; do
        IFS=: read -r st mkey settle sc <<<"$spec"
        state_selected "$st" || continue
        selected_states+=("$st")
        echo "galeria: capturando estado '$st'..."
        capture_app_state "$st" "HANGAR_SETUP_DEMO='$st' HANGAR_SETUP_BOOTSTRAP='$fake_bs' FAKE_SCENARIO='$sc'" "$settle"
        all_app+=("$OUT_DIR/$st.png")
        if [[ -s "$OUT_DIR/mock-${st}.png" ]]; then
            paired+=("$OUT_DIR/mock-${st}.png" "$OUT_DIR/$st.png")
        else
            extras+=("$OUT_DIR/$st.png")
        fi
    done
    t1=$(date +%s%3N)
    T_CAP_MS=$((t1 - t0))

    # Passo C: monta as folhas com `folha`.
    # 4 imagens por folha (2 pares mock × app) -> `folha` cria grade 2x2 (mock à esquerda, app à direita).
    t0=$(date +%s%3N)
    local sheets=()
    local i=0 idx=1
    while ((i < ${#paired[@]})); do
        local batch=("${paired[@]:i:4}")
        local generated
        generated=$(folha "${batch[@]}" -o "$OUT_DIR")
        local dest="$OUT_DIR/folha-comparacao-$(printf '%02d' "$idx").png"
        mv "$generated" "$dest"
        sheets+=("$dest")
        i=$((i + 4))
        idx=$((idx + 1))
    done

    if ((${#extras[@]} > 0)); then
        local gen_extra
        gen_extra=$(folha "${extras[@]}" -o "$OUT_DIR")
        local k=1
        while IFS= read -r f; do
            [[ -n $f ]] || continue
            local dest="$OUT_DIR/folha-extras-$(printf '%02d' "$k").png"
            mv "$f" "$dest"
            sheets+=("$dest")
            k=$((k + 1))
        done <<<"$gen_extra"
    fi

    # Folha só do app (útil para visão geral rápida de todas as telas)
    if ((${#all_app[@]} > 0)); then
        local gen_app
        gen_app=$(folha "${all_app[@]}" -o "$OUT_DIR")
        local k=1
        while IFS= read -r f; do
            [[ -n $f ]] || continue
            local dest="$OUT_DIR/folha-app-$(printf '%02d' "$k").png"
            mv "$f" "$dest"
            sheets+=("$dest")
            k=$((k + 1))
        done <<<"$gen_app"
    fi
    t1=$(date +%s%3N)
    T_SHEET_MS=$((t1 - t0))

    # Passo D: quando gravou vídeos curtos, junta apenas os estados selecionados nesta rodada num vídeo compilado.
    local compiled_video=""
    compiled_video=$(compile_gallery_video "${selected_states[@]}")

    local total_ms=$(($(date +%s%3N) - T_START))
    echo ""
    echo "=== Galeria '$SCREEN' concluída ==="
    echo "Pasta: $OUT_DIR"
    LC_ALL=C printf "Tempos: build=%.1fs | mock=%.1fs | captura=%.1fs | folhas=%.1fs | TOTAL=%.1fs\n" \
        "$(LC_ALL=C awk "BEGIN{print $T_BUILD_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_MOCK_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_CAP_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_SHEET_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $total_ms/1000}")"
    if [[ -n $compiled_video && -s $compiled_video ]]; then
        echo "Vídeo compilado:"
        echo "  $compiled_video"
    fi
    echo "Folhas:"
    for s in "${sheets[@]}"; do echo "  $s"; done
}

run_assistant_cards() {
    run_preview_screen \
        "waiting:assistant-cards-waiting:3600" \
        "open:assistant-cards:3600" \
        "selected:assistant-cards-selected:3600" \
        "undo:assistant-cards-undo:3600" \
        "empty:assistant-cards-empty:3600"
}

run_assistant_board() {
    # A prévia da novidade só abre um tempo depois de o app subir.
    local PREVIEW_WAIT=3
    local fixture_args=() specs=() st open height
    for st in orbe aparencia capivara fundo claro vazio erro fora-do-ar personalidade mudou agenda criar criar-foto criar-descrever criar-desenhando criar-pronto criar-falhou proprio; do
        open=assistant height=""
        case $st in
            aparencia | personalidade | proprio) open=assistant#look ;;
            criar-foto) open=assistant#create:photo ;;
            criar-descrever) open=assistant#create:describe ;;
            criar*) open=assistant#create ;;
        esac
        # A personalidade é o fim da folha, que na altura de fábrica só aparece rolando.
        [[ $st != personalidade || -n ${GALERIA_HEIGHT:-} ]] || height=1000
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-assistente-$st' HANGAR_NATIVE_KEEP_MOTION=1 HANGAR_NATIVE_OPEN=$open|5000||$height")
    done
    specs+=("novidade|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-assistente-orbe' HANGAR_NATIVE_KEEP_MOTION=1 HANGAR_NATIVE_PREVIEW=assistente-do-seu-jeito|3500")
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_computer_steps() {
    run_preview_screen \
        "run:computer-run-live:3600" \
        "long:computer-run-long:3600" \
        "done:computer-run-done:3600" \
        "fail:computer-run-stopped:3600" \
        "novidade:computer-steps:3600"
}

# Captura uma tela que o próprio app monta por HANGAR_NATIVE_PREVIEW. Cada estado: "estado_app:preview_name:settle_ms".
run_preview_screen() {
    local specs=("$@")
    # O app só abre a prévia 3 s depois de subir; antes disso o vídeo gravaria a tela vazia.
    local PREVIEW_WAIT=3

    local mock_dir=""
    if [[ -n $MOCK_SRC ]]; then
        if [[ -d $MOCK_SRC ]]; then mock_dir=$MOCK_SRC
        else echo "galeria: --mock precisa ser pasta para $SCREEN: $MOCK_SRC" >&2; exit 2; fi
    elif [[ -d "$REPO_ROOT/desktop-native/mocks/$SCREEN" ]]; then
        mock_dir="$REPO_ROOT/desktop-native/mocks/$SCREEN"
    fi

    local t0 t1
    t0=$(date +%s%3N)
    mkdir -p "$OUT_DIR"
    if [[ -n $mock_dir && $(cd -- "$mock_dir" && pwd -P) == $(cd -- "$OUT_DIR" && pwd -P) ]]; then
        echo "galeria: --mock e --out são a mesma pasta" >&2
        exit 2
    fi
    rm -f "$OUT_DIR"/mock-*.png
    if [[ -n $mock_dir ]]; then
        for spec in "${specs[@]}"; do
            IFS=: read -r st _ _ <<<"$spec"
            state_selected "$st" || continue
            if [[ -f "$mock_dir/${st}.png" ]]; then
                cp "$mock_dir/${st}.png" "$OUT_DIR/mock-${st}.png"
            elif [[ -f "$mock_dir/mock-${st}.png" ]]; then
                cp "$mock_dir/mock-${st}.png" "$OUT_DIR/mock-${st}.png"
            fi
        done
    fi
    t1=$(date +%s%3N)
    T_MOCK_MS=$((t1 - t0))

    t0=$(date +%s%3N)
    setup_hypr_stage
    local paired=() extras=() all_app=() selected_states=()
    for spec in "${specs[@]}"; do
        IFS=: read -r st preview settle <<<"$spec"
        state_selected "$st" || continue
        selected_states+=("$st")
        echo "galeria: capturando estado '$st'..."
        capture_app_state "$st" "HANGAR_NATIVE_PREVIEW='$preview'" "$settle"
        all_app+=("$OUT_DIR/$st.png")
        if [[ -s "$OUT_DIR/mock-${st}.png" ]]; then
            paired+=("$OUT_DIR/mock-${st}.png" "$OUT_DIR/$st.png")
        else
            extras+=("$OUT_DIR/$st.png")
        fi
    done
    t1=$(date +%s%3N)
    T_CAP_MS=$((t1 - t0))

    t0=$(date +%s%3N)
    local sheets=()
    local i=0 idx=1
    while ((i < ${#paired[@]})); do
        local batch=("${paired[@]:i:4}")
        local generated
        generated=$(folha "${batch[@]}" -o "$OUT_DIR")
        local dest="$OUT_DIR/folha-comparacao-$(printf '%02d' "$idx").png"
        mv "$generated" "$dest"
        sheets+=("$dest")
        i=$((i + 4))
        idx=$((idx + 1))
    done
    if ((${#all_app[@]} > 0)); then
        local gen_app
        gen_app=$(folha "${all_app[@]}" -o "$OUT_DIR")
        local k=1
        while IFS= read -r f; do
            [[ -n $f ]] || continue
            local dest="$OUT_DIR/folha-app-$(printf '%02d' "$k").png"
            mv "$f" "$dest"
            sheets+=("$dest")
            k=$((k + 1))
        done <<<"$gen_app"
    fi
    t1=$(date +%s%3N)
    T_SHEET_MS=$((t1 - t0))

    local compiled_video=""
    compiled_video=$(compile_gallery_video "${selected_states[@]}")

    local total_ms=$(($(date +%s%3N) - T_START))
    echo ""
    echo "=== Galeria '$SCREEN' concluída ==="
    echo "Pasta: $OUT_DIR"
    LC_ALL=C printf "Tempos: build=%.1fs | mock=%.1fs | captura=%.1fs | folhas=%.1fs | TOTAL=%.1fs\n" \
        "$(LC_ALL=C awk "BEGIN{print $T_BUILD_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_MOCK_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_CAP_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $T_SHEET_MS/1000}")" \
        "$(LC_ALL=C awk "BEGIN{print $total_ms/1000}")"
    if [[ -n $compiled_video && -s $compiled_video ]]; then
        echo "Vídeo compilado:"
        echo "  $compiled_video"
    fi
    echo "Folhas:"
    for s in "${sheets[@]}"; do echo "  $s"; done
}

run_costs() {
    # Formato: "estado_app|variáveis do app|settle_ms"
    local specs=(
        "renovacao|HANGAR_NATIVE_OPEN=costs-renewal|3500"
        "semana|HANGAR_NATIVE_OPEN=costs-renewal HANGAR_NATIVE_COSTS_SCROLL=520|3500"
        "semana-tokens|HANGAR_NATIVE_OPEN=costs-renewal HANGAR_NATIVE_COSTS_SCROLL=520 HANGAR_NATIVE_COSTS_WEEK=tokens|3500"
        "semana-media|HANGAR_NATIVE_OPEN=costs-renewal HANGAR_NATIVE_COSTS_SCROLL=520 HANGAR_NATIVE_COSTS_WEEK=media|3500"
        "periodo|HANGAR_NATIVE_OPEN=costs|3000"
        "quem|HANGAR_NATIVE_OPEN=costs HANGAR_NATIVE_COSTS_SCROLL=1500|3000"
        "limite-contas|HANGAR_NATIVE_OPEN=costs HANGAR_NATIVE_COSTS_SCROLL=fim HANGAR_NATIVE_COSTS_WEEK=limite|3500"
        "novidade|HANGAR_NATIVE_PREVIEW=custos-desde-renovacao HANGAR_NATIVE_REDUCE_MOTION=1|6000"
    )
    local fixture_args=()
    run_fixture_screen costs_fixture.py "${specs[@]}"
}

run_new_chat() {
    local fixture_args=() specs=() st
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    for st in ready copy taken folder branch account; do specs+=("$st|HANGAR_NATIVE_OPEN=new-chat:$st|4000"); done
    run_fixture_screen new_chat_fixture.py "${specs[@]}"
}

run_sidebar() {
    # Cada estado abre a pasta de configuração dele, escrita pela fixture.
    local fixture_args=() specs=() st
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    config_of() { printf "XDG_CONFIG_HOME='%s'" "$TMP_ROOT/$SCREEN-fixture/config-$1"; }
    for st in conversas-padrao conversas conversas-esperando conversas-compacta conversas-faixa conversas-completa lateral-padrao lateral lateral-esperando ao-vivo; do
        specs+=("$st|$(config_of "$st")|3500")
    done
    specs+=("conversas-lupa|$(config_of conversas) HANGAR_NATIVE_OPEN=list-search|3500")
    specs+=("editor|$(config_of conversas) HANGAR_NATIVE_OPEN=row-editor:code,appearance|3500")
    specs+=("editor-lista|$(config_of conversas) HANGAR_NATIVE_OPEN=row-editor:list|3500")
    specs+=("editor-arrastar|$(config_of conversas) HANGAR_NATIVE_OPEN=row-editor:arrange|3500")
    specs+=("editor-abas|$(config_of abas) HANGAR_NATIVE_OPEN=row-editor:code,appearance|3500")
    specs+=("novidade|$(config_of conversas) HANGAR_NATIVE_PREVIEW=arvore-das-sessoes|3500")
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_outside_apps() {
    local PREVIEW_WAIT=2.5
    # O mock é a janela de 1280 × 960: na padrão, o palco do diálogo encolhe.
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=960
    local fixture_args=() specs=() st
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    # A prévia abre 3 s depois de o app subir.
    for st in choose steps allow many done intro page stray history choose-main off missing; do
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-conversas' HANGAR_NATIVE_PREVIEW=outside-apps-$st|4200")
    done
    specs+=("news|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-conversas' HANGAR_NATIVE_PREVIEW=apps-de-fora|4200")
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_sheet() {
    # A prévia da novidade abre 3 s depois de o app subir.
    local PREVIEW_WAIT=3
    # Sem foco as animações param; o vídeo precisa do logo e da bolinha andando.
    [[ -n ${GALERIA_WIDTH:-} ]] || WIN_W=1600
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=950
    [[ -n ${GALERIA_VIDEO_SECS:-} ]] || VIDEO_SECS=5
    local fixture_args=() specs=() st open
    for st in folha-{colada,solta,abas,conversa,conversa-solta,claude,escuro} divisorias{,-solta,-conversa,-escuro}; do
        open=""
        [[ $st != *conversa* ]] || open=" HANGAR_NATIVE_OPEN=session:migrar-npm-para-bun"
        specs+=("${st#folha-}|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-$st' HANGAR_NATIVE_KEEP_MOTION=1$open|3500")
    done
    specs+=("ajuste|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-folha-colada' HANGAR_NATIVE_OPEN=settings:appearance#settings_theme|3500")
    specs+=("novidade|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-folha-colada' HANGAR_NATIVE_KEEP_MOTION=1 HANGAR_NATIVE_PREVIEW=folha-unica|3500")
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_work_blocks() {
    [[ -n ${GALERIA_WIDTH:-} ]] || WIN_W=1280
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=950
    [[ -n ${GALERIA_VIDEO_SECS:-} ]] || VIDEO_SECS=5
    local fixture_args=() specs=() st open
    for st in claro escuro claude dark solta rodando grupo; do
        open=conferir-ci-e-pacotes-da-main
        [[ $st != grupo ]] || open=ABC-12-coordenadora
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-trabalho-$st' HANGAR_NATIVE_KEEP_MOTION=1 HANGAR_NATIVE_OPEN=session:$open|3500")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_composer_footer() {
    [[ -n ${GALERIA_WIDTH:-} ]] || WIN_W=1280
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=760
    local fixture_args=() specs=() st card
    for st in normal tudo estreito sem-git escuro contexto{,-acabando,-vencido,-escuro}; do
        card=""
        [[ $st != contexto* ]] || card="#context"
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-rodape-$st' HANGAR_NATIVE_OPEN=session:conferir-ci-e-pacotes-da-main$card|4500")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_side_panel() {
    # O painel tem 516 px: a janela cabe a lista, a conversa e o painel inteiro.
    [[ -n ${GALERIA_WIDTH:-} ]] || WIN_W=1500
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=880
    local fixture_args=() specs=() st menu
    for st in pr bloqueado ticket parada estreito estreito-bloqueado escuro escuro-bloqueado claude falha acoes acoes-estreito minimo leitura; do
        menu=""
        [[ $st != acoes* ]] || menu="#actions"
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-painel-$st' HANGAR_NATIVE_OPEN=session:conferir-ci-e-pacotes-da-main$menu|4500")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_music_player() {
    # A prévia da novidade abre 3 s depois de o app subir.
    local PREVIEW_WAIT=3
    local fixture_args=() specs=() st
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    for st in card strip hidden; do specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-musica-$st'|3500"); done
    specs+=("ajuste|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-musica-strip' HANGAR_NATIVE_OPEN=settings:appearance#settings_music_player|3500")
    specs+=("novidade|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-musica-card' HANGAR_NATIVE_PREVIEW=player-do-pc|3500")
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_main_machine() {
    local PREVIEW_WAIT=2.5
    # O mock é a janela de 1280 × 960: na padrão, o palco do diálogo encolhe.
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=960
    local fixture_args=() specs=() st
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    # A prévia abre 3 s depois de o app subir.
    for st in choose selected sending done failed live page last decide decide-{open,item,summary,old,doing,finished,partial,undoing,undone,unreturned,live}; do
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-conversas' HANGAR_NATIVE_PREVIEW=main-machine-$st|4200")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_dictation() {
    # O mock é a janela sem a lista de sessões: com a navegação em abas, ela tem a mesma largura de conversa e painel.
    [[ -n ${GALERIA_WIDTH:-} ]] || WIN_W=964
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=480
    local fixture_args=() specs=() pair
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    for pair in recording:dictation-limit last-minute:dictation-limit-more limit-menu:popup-menu audios:dictation-clips \
        remove:dictation-remove-ask undo:dictation-undo limit-stopped:dictation-continue kept:dictation-voices; do
        specs+=("${pair%%:*}|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-ditado' HANGAR_DICTATION_DEMO=${pair%%:*}|1500|${pair#*:}")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_transcription_models() {
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=860
    local fixture_args=() specs=() pair
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    for pair in list:transcription-models measuring:transcription-models-measuring key-rejected:api-key-form-error \
        no-list:transcription-models-measure offline:transcription-models-stale; do
        specs+=("${pair%%:*}|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-models-${pair%%:*}' HANGAR_NATIVE_OPEN=settings:voice HANGAR_TRANSCRIPTION_MODELS_DEMO=${pair%%:*}|1500|${pair#*:}")
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

run_voice() {
    [[ -n ${GALERIA_HEIGHT:-} ]] || WIN_H=860
    local fixture_args=() specs=() entry st demo wait_id
    [[ -z ${GALERIA_LOOK:-} ]] || fixture_args=(--look "$GALERIA_LOOK")
    for entry in codex:settings:voice-providers google:settings:voice-memory-open sign-in:settings:voice-google-sign-in terms:settings:voice-google-terms \
        memory-file:settings:voice-memory-forget-0 done:done:voice-done unfulfilled:unfulfilled:voice-unfulfilled; do
        IFS=: read -r st demo wait_id <<<"$entry"
        specs+=("$st|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-voice-$st' HANGAR_VOICE_DEMO=$demo|1500|$wait_id")
    done
    for st in side list; do
        for demo in connecting idle listening thinking speaking acting done unfulfilled muted paused error; do
            specs+=("orbe-$st-$demo|XDG_CONFIG_HOME='$TMP_ROOT/$SCREEN-fixture/config-voice-orb-$st' HANGAR_NATIVE_KEEP_MOTION=1 HANGAR_NATIVE_OPEN=session:conferir-ci-e-pacotes-da-main HANGAR_VOICE_DEMO=orb-$demo|3000|voice-orb")
        done
    done
    run_fixture_screen sidebar_fixture.py "${specs[@]}"
}

# Captura uma tela servida por dados falsos: o script da fixture (com os `fixture_args` de quem chama) e os estados
# ("estado|variáveis do app|settle_ms|id a esperar|altura da janela", os dois últimos opcionais).
run_fixture_screen() {
    local fixture=$1
    shift
    local specs=("$@")
    local fixture_dir="$TMP_ROOT/$SCREEN-fixture"
    mkdir -p "$fixture_dir"
    python3 -I "$SCRIPT_DIR/$fixture" --dir "$fixture_dir" "${fixture_args[@]}" >"$fixture_dir/out.json" &
    FIXTURE_PID=$!
    local deadline=$((SECONDS + 10))
    until [[ -s "$fixture_dir/out.json" ]]; do
        ((SECONDS < deadline)) || { echo "galeria: $fixture não subiu" >&2; return 1; }
        sleep 0.1
    done

    local mock_dir=""
    if [[ -n $MOCK_SRC ]]; then
        if [[ -d $MOCK_SRC ]]; then mock_dir=$MOCK_SRC
        else echo "galeria: --mock precisa ser pasta para $SCREEN: $MOCK_SRC" >&2; return 2; fi
    elif [[ -d "$REPO_ROOT/desktop-native/mocks/$SCREEN" ]]; then
        mock_dir="$REPO_ROOT/desktop-native/mocks/$SCREEN"
    fi

    local t0 t1
    t0=$(date +%s%3N)
    setup_hypr_stage
    local all_app=() selected_states=() paired=()
    for spec in "${specs[@]}"; do
        IFS='|' read -r st app_env settle wait_id height <<<"$spec"
        state_selected "$st" || continue
        selected_states+=("$st")
        echo "galeria: capturando estado '$st'..."
        WIN_H=${height:-$WIN_H} capture_app_state "$st" "XDG_CONFIG_HOME='$fixture_dir/config' $app_env" "$settle" "$wait_id"
        all_app+=("$OUT_DIR/$st.png")
        if [[ -n $mock_dir && -f "$mock_dir/$st.png" ]]; then
            cp "$mock_dir/$st.png" "$OUT_DIR/mock-$st.png"
            paired+=("$OUT_DIR/mock-$st.png" "$OUT_DIR/$st.png")
        elif [[ -n $mock_dir ]]; then
            echo "galeria: sem mock para '$st' em $mock_dir; fica só na folha do app" >&2
        fi
    done
    t1=$(date +%s%3N)
    T_CAP_MS=$((t1 - t0))

    t0=$(date +%s%3N)
    local sheets=()
    local i=0
    while ((i < ${#paired[@]})); do
        local generated
        generated=$(folha "${paired[@]:i:4}" -o "$OUT_DIR")
        local dest="$OUT_DIR/folha-comparacao-$(printf '%02d' $((i / 4 + 1))).png"
        mv "$generated" "$dest"
        sheets+=("$dest")
        i=$((i + 4))
    done
    if ((${#all_app[@]} > 0)); then
        local generated k=1
        generated=$(folha "${all_app[@]}" -o "$OUT_DIR")
        while IFS= read -r f; do
            [[ -n $f ]] || continue
            local dest="$OUT_DIR/folha-app-$(printf '%02d' "$k").png"
            mv "$f" "$dest"
            sheets+=("$dest")
            k=$((k + 1))
        done <<<"$generated"
    fi
    t1=$(date +%s%3N)
    T_SHEET_MS=$((t1 - t0))
    compile_gallery_video "${selected_states[@]}" >/dev/null || true

    echo ""
    echo "=== Galeria '$SCREEN' concluída ==="
    echo "Pasta: $OUT_DIR"
    echo "Folhas:"
    for s in "${sheets[@]}"; do echo "  $s"; done
}

compile_gallery_video() {
    local states=("$@")
    if ((DO_VIDEO && ${#states[@]} > 0)) && command -v ffmpeg >/dev/null 2>&1; then
        local dest="$OUT_DIR/${SCREEN}-galeria.mp4"
        python3 - "$OUT_DIR" "$dest" "${states[@]}" <<'PY' || return $?
import sys, pathlib, subprocess
out_dir = pathlib.Path(sys.argv[1])
dest = pathlib.Path(sys.argv[2])
states = sys.argv[3:]
w, h = 1280, 760
segs = []
for st in states:
    src = out_dir / f"{st}.mp4"
    if not src.exists():
        continue
    seg = out_dir / f".seg-{st}.mp4"
    esc = st.replace(":", "\\:").replace("'", "\\'")
    subprocess.run([
        "ffmpeg", "-y", "-v", "error", "-i", str(src),
        "-vf", f"scale={w}:{h}:force_original_aspect_ratio=decrease:in_color_matrix=bt709:out_color_matrix=bt709:in_range=tv:out_range=tv,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=#121013,fps=30,drawbox=x=12:y=12:w=260:h=34:color=black@0.75:t=fill,drawtext=text='{esc}':x=22:y=20:fontsize=18:fontcolor=white,format=yuv420p",
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "18",
        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv",
        "-an", str(seg),
    ], check=True)
    segs.append(seg)
if segs:
    lst = out_dir / ".concat.txt"
    lst.write_text("\n".join(f"file '{s}'" for s in segs) + "\n")
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "concat", "-safe", "0", "-i", str(lst),
        "-c", "copy", "-movflags", "+faststart", str(dest)], check=True)
    lst.unlink(missing_ok=True)
    for s in segs:
        s.unlink(missing_ok=True)
PY
        echo "$dest"
    fi
}

case "$SCREEN" in
    instalador) run_instalador ;;
    assistant-cards) run_assistant_cards ;;
    assistant-board) run_assistant_board ;;
    computer-steps) run_computer_steps ;;
    costs) run_costs ;;
    new-chat) run_new_chat ;;
    sidebar) run_sidebar ;;
    main-machine) run_main_machine ;;
    outside-apps) run_outside_apps ;;
    sheet) run_sheet ;;
    work-blocks) run_work_blocks ;;
    composer-footer) run_composer_footer ;;
    side-panel) run_side_panel ;;
    music-player) run_music_player ;;
    dictation) run_dictation ;;
    transcription-models) run_transcription_models ;;
    voice) run_voice ;;
    *)
        echo "galeria: tela desconhecida '$SCREEN' (disponíveis: instalador, assistant-cards, assistant-board, computer-steps, costs, new-chat, sidebar, sheet, work-blocks, composer-footer, side-panel, main-machine, outside-apps, music-player, dictation, transcription-models, voice)" >&2
        exit 2 ;;
esac
