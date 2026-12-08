---
titulo: Leitura direta de arquivos, pastas e Git entre seus PCs sem travas desnecessárias
tipo: melhoria
onde: todos
experimente: Peça ao agente para conferir um arquivo, listar uma pasta ou checar o status do Git e portas abertas em outro PC seu sem precisar abrir uma sessão lá.
---

Seus agentes agora leem arquivos, listam pastas ou padrões de arquivos e conferem `git status`, branch e portas abertas em qualquer PC online seu sem precisar abrir ou acordar uma sessão lá, com bloqueio automático de arquivos sensíveis e limites de tamanho. Além disso, sessões suas trabalhando em grupo entre seus próprios PCs deixam de ter WhatsApp, integrações, webhooks e ferramentas da empresa bloqueados quando não há convidado nem par externo no grupo.

### Como aproveitar

- Peça ao agente para inspecionar arquivos (`remote_read`), listar pastas ou glob (`remote_list`) ou conferir branch, arquivos alterados e portas abertas (`remote_status`) em outro PC da frota usando o nome ou apelido da máquina.
- A leitura remota alcança a pasta pessoal inteira do PC, inclusive o diário do Hangar e as conversas dos agentes. Ficam de fora os segredos: a configuração e o login do Hangar e dos agentes, `.env*`, chaves `.key`/`.pem` e cofres. Ela só funciona em sessões privadas do dono.
- Quando duas ou mais sessões suas trabalham em grupo entre PCs próprios, a proteção verifica a dona e cada PC do grupo para manter WhatsApp, integrações, webhooks e empresa liberados — continuando bloqueados se houver qualquer convidado, par externo ou PC sem confirmação.
