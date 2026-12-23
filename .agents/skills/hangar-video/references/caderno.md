# Caderno: dicas de IA

Direção aprovada para o Instagram do Hangar quando o vídeo ensina algo sobre IA. O assunto é a dica, e o Hangar só assina no fim. Papel quadriculado, letra à mão e um robozinho que reage ao que é contado. Só vertical, de 30 a 40 segundos.

A referência é [ordens contrárias](../../../../site/tools/video/examples/caderno-ordens-contrarias.jsx). A história é um exemplo: mude o assunto e o desenho de cada cena, preserve o personagem, o papel e o ritmo.

## Roteiro

Parta de algo que aconteceu com quem publica. Se a pessoa disser só "faz um vídeo de dica", pergunte o que a irritou ou surpreendeu usando IA e o que ela fez para resolver. Aceite um relato solto ou um áudio e transforme em roteiro. Não invente o caso: confirme os fatos antes de finalizar.

| Parte | O que faz | No exemplo |
|---|---|---|
| Problema | A pessoa se reconhece já no primeiro quadro | "minha IA ficou doida" |
| Sintomas | Duas cenas concretas, uma ação do robô em cada | Envia sem perguntar. Depois fica parada esperando. |
| Virada | Quem conta assume o próprio erro | "o doido era eu" |
| Solução | O pedido exato, escrito na tela | "Leia as minhas regras e liste as que se contradizem." |
| Resultado | O que mudou depois do pedido | "ela achou 3 brigas" |
| Para levar | A frase pronta para copiar | "manda essa frase pra sua IA" |

- Primeira pessoa, em minúsculas, como se fala. Uma frase curta por cena, com até três linhas.
- Uma ideia por vídeo. A dica só aparece depois do problema.
- Sem aula, definição de termo técnico, lista de recursos ou chamada de venda.
- Leia só os textos em sequência. A história precisa fazer sentido sem som e sem os desenhos.

Ao entregar o roteiro, explique em uma ou duas frases por que ele funciona. Quem publica também quer aprender a ensinar.

## Desenho e movimento

- O robô atua: muda a expressão, olha para o que importa e usa os braços. Expressões: `happy`, `sad`, `flat`, `dizzy` e `oh`.
- O amarelo marca de uma a três palavras por frase. O vermelho é a caneta de quem conta: circula, risca e aponta o conflito.
- O balão com o pedido aponta para fora da tela, porque quem fala é a pessoa, e não o robô.
- Vire a página só quando a história muda de parte. O texto entra palavra por palavra. A primeira frase já começa inteira, porque serve de capa.
- Mantenha texto e desenho entre 250 e 1470 px de altura. O Instagram cobre o topo e a base com os controles.
- O traço treme e a animação roda a 15 quadros por segundo. Isso dá a cara de feito à mão.

As peças prontas estão em [caderno.jsx](../../../../site/tools/video/templates/caderno.jsx): `Bot`, `Note` (bilhete), `Trace` (caneta), `Say` (texto, com `*palavra*` marcada), `Page` (folha), `bolt` (raio) e `scrib` (rabisco). Desenhe na própria história o objeto que só ela usa. Leve uma peça para o modelo quando uma segunda história precisar dela.

## Produção

Copie o exemplo para `site/tools/video/local/`. A importação `../templates/caderno.jsx` continua válida. Ajuste os tempos em `T`, em segundos, e a lista `sounds`, com efeito, segundo e volume.

```sh
npm --prefix site/tools/video run caderno -- --story local/minha-dica.jsx --frames 0,3,6,12,20,30
npm --prefix site/tools/video run caderno -- --story local/minha-dica.jsx --music site/tools/video/local/trilha.mp3
```

O primeiro comando junta os quadros pedidos numa imagem só. Use-o para acertar as cenas, porque o vídeo inteiro demora alguns minutos. `--draft` exporta em meia resolução. As fontes vêm do Google Fonts e exigem internet.

Os efeitos vêm da skill `media-use` e não entram no Git. Em outra máquina, indique a pasta com `--sounds` ou use `--no-sounds`. Dê um som a cada movimento importante, baixo o bastante para não competir com a música. Não aproveite sons ou músicas de vídeos de terceiros. Confirme a licença da trilha antes de publicar.

O exemplo aprovado não tem narração. Para narrar, combine antes se será a voz de quem publica ou a Lia, e ajuste os tempos das cenas à fala. O comando não mistura voz.

## O que foi recusado

A primeira tentativa foi uma aula com fundo em degradê, cartões abstratos e comparação genérica. Visual, vídeo e roteiro foram recusados: parecia propaganda de aplicativo e não contava nada que tivesse acontecido. Não volte a esse caminho nas dicas.
