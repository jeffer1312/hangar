---
titulo: Integrações em várias máquinas
categoria: ferramentas
resumo: Conecte Gmail, Slack e outros serviços uma vez e use em todas as suas máquinas.
icone: server
ordem: 30
onde: todos
---
As integrações dão aos agentes acesso ao seu e-mail, arquivos, agenda, Slack e outros serviços. Cada
uma mora na máquina onde você fez o login, e as suas outras máquinas usam por ela, sem login novo.

## Conectar uma integração

Abra **Configurações › Integrações**, escolha o serviço e aperte **Conectar**. Autorize no navegador.
Quando o cartão mostrar a conta conectada, os agentes já podem usar.

Ler é livre. Mandar uma mensagem, criar um rascunho ou mudar a agenda pede sua aprovação: o pedido
diz qual sessão pediu e o que ela quer fazer, e você escolhe **Aprovar uma vez**, **Sempre liberar
esta ferramenta** ou **Recusar**.

## Usar numa outra máquina

Por padrão, toda integração fica disponível para os agentes das suas outras máquinas. Eles pedem à
máquina onde ela mora, e o login não sai de lá.

Na outra máquina, **Configurações › Integrações** mostra a seção **Em outras máquinas**, com o que
cada máquina sua compartilha. Para os agentes daqui não usarem uma delas, desligue **Usar daqui**.

Para escolher quem recebe, abra a integração na máquina onde ela mora (no celular, toque nela) e, em
**Outras máquinas**, ligue ou desligue **Repassar para** cada máquina.

## Quando a máquina dona está desligada

A integração aparece como desligada, com a última vez em que a máquina foi vista, e o agente recebe
um aviso dizendo que a máquina não respondeu. Ela volta sozinha quando a máquina ligar.

Se aparecer **servidor antigo**, atualize o Hangar da máquina dona.

## Copiar para uma máquina funcionar sozinha

1. Abra a integração e, em **Outras máquinas**, aperte **Copiar para…**.
2. Marque as máquinas e aperte **Copiar**.

A cópia leva a configuração e o mesmo login, cifrados, e funciona mesmo com a primeira máquina
desligada. Máquina desligada recebe a cópia quando voltar. Da máquina que vai receber, dá para
apertar **Copiar para esta máquina** na seção **Em outras máquinas**, com a máquina dona ligada.

Quando uma máquina renova o acesso, as cópias recebem o acesso novo; a desligada recebe quando voltar.
Integração que roda um programa na própria máquina ou fala com um endereço local não pode ser
copiada: use pelo repasse.

## O que os agentes sabem

Toda conversa nova recebe a lista das integrações que o agente pode usar, com a máquina de cada uma
(gmail@notebook, por exemplo), se ela está fora do ar e se escrever pede aprovação. Você não precisa
dizer ao agente o que está conectado.

O Assistente de outra máquina só lê por repasse. Pela voz, escrever espera o seu "sim" falado.
