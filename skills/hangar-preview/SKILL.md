---
name: hangar-preview
description: |
  Navegador embutido da sessão (`hangar-preview` / MCP `browser_*` e `visual_check`). Use sempre para ver, ler,
  clicar, testar, ler console, tirar screenshot ou comparar antes e depois de mudanças de front com diff de pixels
  (inclusive em subagente e mesmo sem mencionar preview/navegador). agent-browser só com autorização do usuário,
  pedida antes de cada uso, mesmo com o app desktop fechado. Não usar para gravar vídeo nem para túnel de porta do
  celular (PreviewSheet).
allowed-tools: Bash(hangar-preview:*)
---

# hangar-preview — navegador embutido da sessão

Com o MCP `hangar` na sessão, prefira as tools (sem Bash; `erro:` volta como erro da tool e `shot`
retorna imagem + caminho): `browser_open`=`open`, `browser`=`<verbo>`, `browser_batch`=`batch`,
`browser_goal`=`objetivo`, `browser_check`=`confere`, `visual_check` = comparação visual antes/depois com diff de pixels.

No CLI: saída `ok: ...` ou `erro: ...` (exit 1 em `erro:` ou falha de transporte); `snapshot`,
`text`, `console` e `network` vêm em várias linhas.

## Escolha da leitura / ação

- **`text`** — texto visível (`innerText`, mais barato; inclui iframes do mesmo site e informa
  quantos de outro site ficaram fora).
- **`snapshot --refs`** — linhas acionáveis com refs e estados (para decidir onde clicar).
- **`form [seletor]`** — os campos, um por linha: ref, rótulo, tipo, `[required]`, `[invalid: mensagem]`, valor,
  grupo e opções do `<select>` (senha só diz `[preenchido]` ou `[vazio]`). Antes de preencher e para saber por
  que o envio foi barrado.
- **`query <seletor> [--fields nome=h2,url=a@href] [--limit n]`** — lista ou tabela em JSON, uma linha por item:
  tabela com os nomes das colunas, o resto com `text` e `href`. Só o que está à vista; 50 linhas, até 500. Use no
  lugar de `eval` com `querySelectorAll`.
- **`snapshot [--max <chars>]`** — árvore completa (corta em 24k caracteres com aviso).
- **`shot [arq.png]`** — layout/cor/alinhamento (padrão `~/.hangar/nav/shots/<sessao>/<ms>.png`;
  com `layout` numérico sai nas dimensões pedidas; para ver o fim role com `eval 'scrollTo(0, 9999)'`).
  Leia o PNG e **cite o caminho absoluto cru na resposta (sem crase)** para o app mobile exibir.
- **`folha`** — monta grade (até 6) dos `shot` sem nome desde a última folha (requer ImageMagick).
  **3+ telas: leia a folha** (custa o contexto de 1 imagem).
- **`objetivo`** — sequência de várias ações numa tela desconhecida (Jev).
- **`confere "<estado>"`** — verifica se a tela já mostra o estado (use antes do `shot` ou para
  confirmar uma ação; Jev).
- **`visual_check`** (MCP) — comparação visual antes/depois com diff de pixels (`state: "before"`
  **antes** de editar o front, `state: "after"` depois; `url` opcional). Como `after` recarrega a
  página e restaura só a rolagem, use para telas/URLs que sobrevivem ao reload (abrir a tela antes da
  edição, comparar várias telas ou em agentes sem captura automática; para estados transitórios como
  modais abertos, use `shot`). No Claude, com o interruptor da conversa ligado e página local aberta,
  editar sem chamar `visual_check` tira o par automaticamente no fim do turno (também no Code Mode;
  edição por comando de shell, como `sed`, não dispara). Pedido "compara a tela" = `before` com a
  `url`, a mudança, `after`; o `after` pode ser chamado de novo no mesmo turno. O `after` devolve
  em `compare` o caminho da comparação em HTML (página inteira, o que mudou marcado), que o dono abre
  pelo cartão e o agente abre com `browser_open`. Tool ausente nos primeiros segundos da sessão: o MCP
  ainda está conectando; procure de novo. Com o par pronto, mostre-o ao dono por `html_render` com
  `before_after` (as duas imagens por caminho absoluto; vale para qualquer tela, não só site).
- **`batch`** — várias ações com refs já conhecidas (linhas no stdin; para no 1º erro; ignora
  vazias e `#`; `fill`, `type`, `eval` e `wait` tomam o resto da linha como 1 arg sem aspas).

## Fluxo básico e alvos

1. O CLI acha o navegador da sua sessão sozinho (sidecar sem terminal, tmux com terminal).
   `open <url>` (nasce em 1280×800 mesmo fora da tela; passa ao tamanho do painel quando o usuário
   abre a sessão) → agir/ler → `close` (**feche ao terminar**; deixe aberto só se continuar usando
   ou se o usuário for testar, informando isso). Num turno que editou arquivo com página local aberta,
   não feche antes de o turno acabar: o print de depois sai dessa página no fim do turno.
   Mockup: `open <arquivo.html>` direto, sem servidor local; mudou o arquivo, `open` de novo.
2. Com navegador já aberto, prefira `goto <url>` (sem navegador aberto, ele abre), `back` (`Alt+ArrowLeft` não volta) ou `reload`
   (`open` traz o painel à frente se a sessão estiver na tela).
3. O painel só aparece na tela do usuário quando ele abre a sessão: diga sempre que a página está
   aberta no navegador da sessão, nunca que apareceu na tela dele.

**Alvos** de `click`, `fill` e `hover` (todos rolam até o elemento antes de agir):
- **ref** (`@e1`) do último `snapshot` (ideal com elementos parecidos);
- **texto visível** (`click Salvar`, `fill "E-mail" ana@x.com`; casa exato antes de parcial; mais
  de um visível retorna erro com a lista);
- **seletor CSS** (`css=#extrato`, `#extrato`, `[aria-label=Buscar]`).

**Validade de refs:** navegação e re-render que desmonte o nó (ex.: clique que altera lista React) derrubam a ref
(`erro: ref @eN nao existe`); a resposta da ação já traz a nova em `=` ou em `página nova:`. Só `snapshot`
renumera do 1; `form` e a resposta das ações continuam a numeração.

## Verbos e regras

- **Ações que já voltam assentadas** (DOM + rede parados; se navegou, retorna a URL carregada; se
  não assentou, avisa): `click <alvo>` (`ok:` só sai com o evento entregue à página; em
  `erro: ... o evento nao chegou na pagina`, tire `shot` e repita), `press <tecla>` (`Enter`,
  `Tab`, `Escape`, `ArrowDown`...), `goto`, `back`, `reload`. `open`, `goto`, `back` e `reload` esperam a página
  se montar (carga, rede e DOM parados, até 10 s depois da carga); o que não assentou vem numa nota, não em erro.
- **O que a ação mudou:** `click`, `fill`, `type` e `press` respondem em `mudou:` os campos, botões, títulos e
  avisos que apareceram (`+`), mudaram (`~`, com o valor de antes), saíram (`-`) ou foram redesenhados iguais
  (`=`, use a ref nova); se a página trocou, `página nova:` traz o que há nela. Não peça `snapshot` só para ver o
  efeito. `(nada mudou…)` depois de um clique: veja `console` ou `shot` antes de repetir. Texto corrido não
  entra: leia com `text`.
- **Digitação / hover:** `fill <alvo> <texto>` (substitui via eventos reais; React ok),
  `type <texto>` (campo focado), `hover <alvo>`.
- **Inspeção:** `url`, `estado` (`pausado` | `livre`), `list` (sessões com navegador vivo),
  `console [--limpar]` (logs com prévia, erros/rejeições com arquivo:linha, diálogos, downloads
  concluídos ou recusados), `downloads` (ver abaixo), `network` (`MÉTODO status url` / `FALHOU`; as últimas
  respostas desde que o navegador abriu; em página de `--cdp`, desde o primeiro verbo).
- **`eval '<js>'`** — somente estado fora do DOM (`localStorage`, globais); aceita expressão ou
  declarações e espera navegação se o JS navegar. Para clicar, preencher ou navegar, use
  `click`/`fill`/`goto`. Nunca mande conteúdo de arquivo por `eval`: comando acima de 128 KB volta
  `erro: comando de N KB passa do limite`.
- **`upload <alvo> <arquivo...>`** (só no app nativo) — entrega arquivos à página: `alvo` é o
  `input[type=file]` ou o botão que abre o seletor ("Carregar do computador", que chama
  `input.click()`: o app clica, pega o seletor e o preenche); sem alvo, o seletor que a página
  acabou de abrir (o `click` que abre um avisa; só no Linux: no Windows o `click` abre a caixa do
  sistema na tela da pessoa, então passe sempre o alvo). Só vai arquivo citado na conversa (o próprio comando é a
  citação), fora do `.git`, e nunca chave, credencial, `.env`, `~/.ssh`, `~/.config` ou configuração do Hangar e dos agentes; relativo vale contra o seu cwd; no `batch`, caminho com espaço não
  funciona. Sessão de outra máquina: o app copia antes, com teto de 25 s.
- **`dialog accept [texto] | dialog dismiss`** — responde `alert`/`confirm`/`prompt`. Com diálogo
  aberto, só `dialog`, `url`, `estado`, `console` e `network` funcionam. Leia o texto antes de
  aceitar (`confirm` pode apagar/descartar).
- **`tema <claro|escuro|sistema>`** (persiste entre navegações) e
  **`layout [mobile|desktop|<largura> <altura>]`** (emula viewport sem mexer na janela).
- **`login [site]`** — use quando a página pede login e você precisa entrar como o usuário. Pede
  na tela dele os cookies do Chrome para o site (padrão: site atual; espera até 110 s; retorna
  `ok: <n> cookies...` ou `erro:` — recusa e 0 cookies também são `erro:`; nunca devolve valor de
  cookie). **Chame uma única vez por necessidade, nunca em laço.**
- **Abas** (até 8 por sessão): `tab list` (uma por linha, `*` na ativa), `tab new <url>` (abre no fim e
  vira a ativa), `tab <id>`, `tab close [id]` (sem id, a ativa; fechar a última fecha o navegador).
  A aba ativa é uma só, a mesma que o usuário vê no painel: `tab <id>` troca a tela dele. Para mexer
  numa página sem tirar a outra da frente, `--aba <id>` (no MCP, o campo `aba`) age naquela aba sem
  trocar a ativa. Link `_blank` ou `window.open` vira aba nova no fim; com 8 abertas, abre na ativa.
  Com mais de uma aba, o `shot` diz `(aba N de M)`; o `url` devolve só o endereço (no Electron ele também leva o sufixo). Aba criada fora da tela no Electron pode
  vir com `innerWidth` 0 → aplique `layout 1280 800`.
- **Downloads:** o arquivo que a página baixa vai para a pasta Downloads do usuário (nome repetido
  ganha `(1)`). `downloads` lista os desta sessão, um por linha: `<estado> <caminho ou nome>  <tamanho>  <url>`
  (sem nenhum: `nenhum download nesta sessao`); o `console` ganha uma linha a cada conclusão. Use o
  caminho devolvido para abrir ou citar o arquivo. Página da conversa (`html_render`) não baixa.
- **`--sessao <nome>`** — opera o navegador de outra sessão somente a pedido explícito do usuário.

## Esperar (`wait`, nunca `sleep`)

Após ação assentada, use `wait` apenas para uma condição específica (inclusive confirmar efeito;
padrão 15 s, `--timeout <ms>` até 40 s):
- `wait --idle` (zero requisição em voo, fora a que espera há mais de 14 s, + 500 ms ocioso + `readyState === 'complete'`; leva ≥500 ms
  em página de `--cdp`, não vê requisição iniciada antes do primeiro verbo);
- `wait --ready` (página montada, como o `open` espera; não falha, a nota diz o que faltou);
- `wait --url <trecho>` · `wait --text "<trecho>"` (sem diferenciar maiúsculas, inclui rótulos e
  iframes do mesmo site) · `wait @eN` · `wait <ms>` (evite).

## Jev: `objetivo` e `confere`

Exige `$HANGAR_JEV=on` (se `off`/vazio, o verbo informa como abrir com `--jev`; use `batch`
enquanto isso):
```bash
hangar-preview objetivo "cadastrar serviço e salvar" --dados '{"nome":"Exames"}' --passos 22
```
- O Jev encontra campos pelo rótulo (inclusive `<select>`, Radix dropdown, switch, autocomplete) sem
  `snapshot` prévio; `--dados` tem chaves livres.
- Saída: passos, `parou:`, `url:`, `texto:`, `falta-dado: <campo>`, `acoes: N` (exit 0 só ao
  cumprir). Em `falta-dado:`, chame novamente com o valor em `--dados` (a página permanece onde
  parou). Sempre confirme o resultado na tela (`text`/`shot`), não só pelo log.
- `confere "<estado>"`: retorna `confere: 0.NN` (exit 0 = sim, 1 = ainda não, 2 = falhou).

## Pausa, falhas e limites

- **Pausa do usuário:** ações e `open` retornam `erro: o usuario pausou o navegador...`; leituras
  continuam normais. Finalize o que dá para ler, avise que aguarda Retomar e confira com `estado`.
- **Falha não autoriza trocar de navegador:** siga no mesmo navegador pelos passos de recuperação
  abaixo (não troque para agent-browser, Playwright, Chrome ou clique por JS). App desktop
  fechado: tente uma única vez após 15 s (pode ser atualização), sem repetir `open` em laço; persistiu,
  pergunte uma vez ao usuário se ele abre o app ou autoriza o agent-browser (com `close` no fim). Se
  ele abrir o app, repita o `open` uma vez; sem app nem autorização, siga sem navegador.
- **Vários ao mesmo tempo:** subagentes dividem o navegador da sessão, então um por vez: a aba ativa é a
  mesma para todos. Em paralelo, uma sessão filha para cada, que tem o navegador dela. Os logins são os
  mesmos em todas as sessões: dois usuários do mesmo site ao mesmo tempo pedem outro navegador, com autorização.
- **Recuperação de falha:** (1) confira se a ação já surtiu efeito (especialmente envio de
  formulário; `ok: click` não prova efeito — confirme com `wait`); (2) renove `snapshot` ou
  aguarde com `wait`; (3) ação sem efeito → inspecione `console` e
  `eval '({visible:document.visibilityState,focus:document.hasFocus(),active:document.activeElement?.tagName})'`
  antes de afirmar causa; (4) tente novamente e, se persistir, informe erro exato e o que checou.
- **Iframes:** `snapshot` e alvos enxergam só o frame principal; `text` e `wait --text` leem iframes
  do mesmo site e contam os de outro site (ex.: checkout de terceiro). Para iframe de outro site,
  use `shot` e informe o limite (não tente furar com `eval`).
