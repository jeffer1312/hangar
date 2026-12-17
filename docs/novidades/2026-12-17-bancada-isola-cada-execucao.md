---
titulo: Bancada de agentes isola cada execução
tipo: melhoria
onde: desktop
experimente: Rode hangar-server bench run e veja a linha "sem isolamento" ou "suspeita" no placar.
---

Na bancada de agentes, cada execução agora roda num envelope de leitura: o agente só enxerga a própria cópia e o que precisa para rodar. As cópias dos outros competidores, a suíte com os testes escondidos, os clones de origem, os resultados de rodadas anteriores e o histórico das outras conversas somem para ele. O login de cada harness continua o seu, sem refazer nada.

No Linux o envelope usa o bwrap. No macOS usa o sandbox-exec. No Windows a rodada avisa antes de começar e marca as execuções como não isoladas. O placar também marca como suspeita a execução que tentou ler fora da cópia.
