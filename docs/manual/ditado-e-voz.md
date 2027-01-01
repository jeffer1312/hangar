---
titulo: Ditado e voz
categoria: ferramentas
resumo: Fale em vez de digitar, ou converse por voz com um assistente que acompanha as sessões.
icone: mic
ordem: 20
onde: todos
ancora: dictation-toggle
---
Há dois jeitos de usar a voz: ditar uma mensagem, que vira texto na caixa de mensagem, e a
**Voz ao vivo**, uma conversa falada com um assistente que acompanha as suas sessões.

## Ditar uma mensagem

Toque no microfone da caixa de mensagem, fale e toque de novo para parar. O texto cai na caixa de
mensagem para você revisar e enviar. **Enviar** durante a gravação encerra o ditado, espera o texto e
manda tudo junto.

No computador, Ctrl+Espaço começa e termina o ditado de qualquer lugar da sessão, mesmo com o foco no
terminal ou num arquivo. Esc descarta a gravação.

## Configurar a transcrição

O ditado precisa de um serviço que transforma fala em texto. Abra **Configurações › Voz** e, em
**Transcrição**, escolha uma chave cadastrada ou crie uma nova. Servem chaves de Groq, OpenRouter,
OpenAI, ElevenLabs e de serviços compatíveis com a OpenAI. Nos quatro primeiros, chave recusada pelo
provedor não é salva, e a tela avisa. A de serviço compatível não é conferida.

Em **Palavras que a transcrição erra**, liste nomes de projeto e termos que ela costuma escrever errado.

### Escolher o modelo

Em **Modelo** ficam os sugeridos do serviço e o que está em uso, com o preço por hora de fala
quando conhecido. Escolher um deles troca na hora, sem salvar a página.

- **Medir** manda uma frase curta a cada um deles, um por vez, e mostra quanto demorou. Custa menos de
  US$ 0,01. **Parar** encerra a medição.
- **Mais rápido** e **Mais barato** mudam a ordem.
- **Ver os outros** abre os demais modelos do serviço, com busca.
- Se a lista não puder ser atualizada, aparece a última que carregou.

Serviço que não mostra a lista dele tem um campo para digitar o nome do modelo, gravado ao salvar a
página. **Medir** também vale ali.

## Organizar o texto

Em **Organização do texto (opcional)**, escolha se o texto vai como você falou (**Sem organização**,
o padrão) ou se passa por um modelo que o arruma. Com a organização ligada, os estilos são **Só
limpar**, **Reorganizar** e **Briefing**, um documento com seções. O texto cru aparece primeiro e o
organizado toma o lugar dele, se você não tiver mexido no trecho. Se a organização falhar, o texto
cru continua na caixa de mensagem.

## Enviar sem tocar

No computador, ligue **Enviar transcrição automaticamente** em **Configurações › Voz**. A escolha vale
só neste aparelho. Quando você para de falar, o app transcreve e envia depois de 3 segundos. Um toque ou uma tecla nesse meio tempo cancela, e o
texto fica na caixa de mensagem.

## Conversa por Voz ao vivo

A **Voz ao vivo** é um assistente que lê e acompanha as suas sessões, troca de sessão quando você
pede, manda pedidos a elas e, no modo **Planejar**, monta um plano antes de mandar. No computador, o
botão fica na barra de cima; no celular, toque no botão **Voz ao vivo**.

- Ela fala pela sua conta do Codex ou pela do Google. A escolha fica em **Quem fala**, nos ajustes da
  voz, e só muda fora da conversa. Se o servidor ainda não entrou na conta do Google, **Entrar na conta**
  leva ao login.
- A voz do Google liga o aparelho direto ao servidor, na mesma rede ou de outra. Algumas redes de celular ou de empresa
  bloqueiam essa ligação: nelas, use o Wi-Fi do servidor ou uma VPN. A do Codex não depende disso.
- A voz do Codex precisa de uma conta paga do ChatGPT: o plano grátis não tem a voz ao vivo.
- O microfone só abre quando você começa a conversa.
- Durante a conversa, uma orbe mostra se ela ouve, pensa, fala ou faz algo, em qualquer tela, com os botões
  de silenciar e encerrar. Clique ou toque nela para abrir o painel da voz. No computador, arraste a orbe
  para o pé da lista de sessões ou do painel da direita; sem espaço nos dois, ela fica na barra de cima.
- **Pausar fala** para a resposta na hora e guarda o resto; **Retomar fala** continua do mesmo
  ponto. Enquanto está pausada, o microfone fica fechado.
- O que você pede falando ela faz na hora, inclusive fechar uma sessão, apagar ou publicar. **O que foi
  feito** lista cada pedido cumprido. Se ela disser que fez algo e não tiver feito, um aviso traz o botão
  para fazer agora.
- **O que a voz lembra** mostra um resumo da Memória do Hangar, e **Abrir a Memória** leva às notas. Com a
  Memória desligada, a voz usa uma lista só dela, que você apaga ali mesmo.
- Uma conversa por servidor: abrir em outro aparelho passa a conversa para ele.

## Ouvir as respostas

Em **Configurações › Voz**, **Ler em voz alta** transforma trechos das respostas em áudio.
