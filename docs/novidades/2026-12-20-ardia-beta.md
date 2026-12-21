---
titulo: Navegador Ardia no menu Beta e logins compartilhados entre suas máquinas
tipo: melhoria
onde: desktop
experimente: Em Configurações › Beta, instale ou ligue o Navegador Ardia (experimental) e o Login automático no navegador.
---

O Hangar agora detecta o navegador Ardia e a CLI dele nesta máquina e oferece instalação em um clique em Configurações › Beta (baixando a release oficial com conferência de SHA-256 na pasta gerenciada do Hangar, sem senha de administrador, já configurando a CLI e a skill dos agentes).

Com o Ardia ligado no Beta:
- No Linux, o painel embutido usa o Ardia headless com leitura de PDF inline e sincroniza automaticamente seus cookies do Ardia em disco (mesmo com o Ardia fechado, sem abrir diálogo).
- O botão de abrir no navegador externo (`↗`) e as portas encaminhadas abrem direto no Ardia, e o botão **Ver junto no Ardia** (`👁`) abre a página lá e pede ao agente para acompanhar sua aba ativa (`attachActiveTab`). Fechando o Ardia, os agentes voltam sozinhos para o headless.
- Nas máquinas do próprio dono (convidados externos seguem sem acesso ao navegador), os contextos remotos herdam os logins externos do perfil principal mantendo `localhost` isolado por máquina, o `Trazer meu login` grava no perfil em disco e o navegador escolhido no seletor fica salvo para não perguntar de novo.
