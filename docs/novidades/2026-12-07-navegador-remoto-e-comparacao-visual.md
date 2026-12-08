---
titulo: Navegador remoto com barra completa, comparação visual esperando dados e raciocínio sem barra de rolagem
tipo: melhoria
onde: desktop
experimente: Abra o navegador de uma sessão de outra máquina no painel lateral ou destacado em janela própria para usar a barra de endereço e os botões Voltar/Avançar/Recarregar; em um turno longo, clique em "Mostrar N passos anteriores" na lista de raciocínio para expandir ou recolher.
---

O navegador remoto (tanto no painel lateral quanto destacado em janela própria) agora traz a barra completa de navegação — Voltar, Avançar, Recarregar/Parar, barra de endereço editável com atalhos (`Ctrl+L`, `F5`, `Alt+←`/`Alt+→`) e Copiar URL — além de parar de redesenhar em loop ao tirar o aviso de captura lenta do fluxo vertical e ignorar quadros idênticos.

A comparação visual de antes e depois agora aguarda a página carregar de verdade antes de fotografar (espera rede/DOM estabilizarem, skeletons/spinners sumirem e o conteúdo mínimo reaparecer), descartando falsos positivos automáticos em estado de carregamento e preservando o print de `before` quando a tool `visual_check` detecta que a tela ainda não terminou de carregar (aceitando também `wait_for` com texto ou `css=seletor`).

Na lista de raciocínio da cápsula, a barra de rolagem interna fixa foi removida: ela mantém os últimos 5 passos visíveis por padrão e expande ou recolhe os passos anteriores no clique.
