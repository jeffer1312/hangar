# Galeria de telas do desktop nativo (`galeria.sh`)

`desktop-native/tools/galeria.sh <tela>` compila o `hangar-native` uma vez (via `scripts/cargo-pinned`),
abre cada estado da tela com dados falsos num monitor sem foco (`silent; noinitialfocus; nodim`, sem puxar o
mouse nem o teclado), captura um print PNG e um vídeo curto da animação em cor fiel (`libx264rgb` → `yuv420p`
BT.709), gera um vídeo compilado `<tela>-galeria.mp4` e monta folhas de comparação mock × app com o comando
`folha`.

Regra vigente: [`docs/decisoes/frontend.md`](../../docs/decisoes/frontend.md#mock-de-tela-nativa-é-a-folha-da-galeria-19122026).

## Como rodar

```bash
# Rodada completa (build incremental + PNGs + vídeos + folhas + vídeo compilado)
desktop-native/tools/galeria.sh instalador

# Sem recompilar (usa o binário já pronto)
desktop-native/tools/galeria.sh instalador --no-build

# Apenas alguns estados, sem vídeo
desktop-native/tools/galeria.sh instalador --no-build --no-video --states install,slow,error

# Comparando contra outra pasta de mocks ou HTML inicial
desktop-native/tools/galeria.sh instalador --mock desktop-native/mocks/instalador
```

Saída padrão em `/tmp/galeria/<tela>/`:
- `<estado>.png` — captura real do app (`1280×760` lógico)
- `<estado>.mp4` — vídeo curto da animação (`GALERIA_VIDEO_SECS`, padrão `1.8` s)
- `<tela>-galeria.mp4` — vídeo único juntando todos os estados com legenda
- `folha-comparacao-NN.png` — grade 2×2 lado a lado (mock à esquerda, app à direita)
- `folha-extras-NN.png` — estados sem par no mock
- `folha-app-NN.png` — visão geral dos estados do app

## Variáveis de ambiente úteis

| Variável | Padrão | Uso |
|---|---|---|
| `GALERIA_MONITOR` | primeiro monitor sem foco com `sdrSaturation == 1` | Força o monitor onde as janelas abrem |
| `GALERIA_VIDEO_SECS` | `1.8` | Duração de cada vídeo curto em segundos |
| `GALERIA_WIDTH` / `GALERIA_HEIGHT` | `1280` / `760` | Tamanho lógico da janela |

## Como acrescentar outra tela

1. **Exponha os estados com dados falsos** no app (ou via fixture `desktop-native/tools/*_fixture.py`,
   `HANGAR_NATIVE_UI_MAP` + `tools/ui_map.sh` para clicar até o estado desejado, ou variável de ambiente em
   `#[cfg(debug_assertions)]` como `HANGAR_SETUP_DEMO`).
2. **Crie uma função `run_<tela>()`** em `desktop-native/tools/galeria.sh` que:
   - liste os estados (`specs`) com tempo de assentamento e variáveis/fixture necessários;
   - localize os prints de referência em `desktop-native/mocks/<tela>/<estado>.png` (ou `--mock <html|pasta>`);
   - chame `setup_hypr_stage` e `capture_app_state <estado> "<ENV>" <settle_ms>` para cada estado selecionado;
   - monte as folhas com `folha` em lotes de 4 imagens (2 pares mock × app por folha, grade 2×2) e o vídeo
     compilado `<tela>-galeria.mp4`.
3. **Registre a tela no `case "$SCREEN"`** no fim de `galeria.sh` e no texto de `usage()`.
4. **Salve os prints aprovados** em `desktop-native/mocks/<tela>/<estado>.png` após a aprovação visual.
   Em PRs futuros que alterarem essa tela, rode `desktop-native/tools/galeria.sh <tela>` e inclua a folha
   mock × app na descrição do PR.
