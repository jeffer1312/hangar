---
titulo: Conectar o celular
categoria: comecar
resumo: Pelo Hangar Connect, de qualquer rede, ou pelo QR na mesma rede ou no Tailscale.
icone: smartphone
ordem: 10
onde: todos
---
O app do celular mostra as sessões do seu computador e deixa você conversar com elas. Escolha um dos
caminhos abaixo. Dá para usar mais de um no mesmo celular.

## Pelo Hangar Connect

Funciona no 4G e em qualquer Wi-Fi, sem VPN e sem mexer no roteador.

1. No computador, abra o Hangar e toque em **Entrar com Google**, ou digite o seu e-mail e o código que chega nele. Se ele já
   mostra as suas sessões, a mesma entrada fica em **Configurações › Máquinas e acesso › Connect**.
2. No celular, entre do mesmo jeito, com o mesmo e-mail. No iPhone, o app da App Store também entra com a Apple.
   Se você já tem conta, entre pelo código ou pelo Google e vincule a Apple depois. Se começou pela Apple e a tela **Connect**
   do celular pedir um e-mail, cadastre: é com ele que você entra no computador.
3. Os computadores da conta aparecem e conectam sozinhos. Repita o passo 1 em cada computador novo: ele aparece em todos os
   aparelhos. O que está desligado mostra **Entra quando ligar**.

Se preferir a senha, toque em **Outras formas de entrar**. Quem entra com ela pela primeira vez espera ser liberado: em qualquer
aparelho que já está na conta, abra a tela **Connect**, confira se o código é o mesmo e toque em **Liberar**.

Já tem conta e quer entrar com o Google? Na tela **Connect**, toque em **Vincular** na linha **Google** (no computador, no
Android ou no app da App Store) e escolha a sua conta dele, que pode ter outro e-mail. Daí em diante **Entrar com Google** abre a conta de sempre, e a
senha continua valendo. Recuperar a senha desfaz o vínculo com um Google de outro e-mail: vincule de novo.
No iPhone, a linha **Apple** funciona do mesmo jeito.

Quando alguém entra na sua conta, os outros aparelhos avisam. Se não foi você, toque em **Não fui eu**. Para liberar cada um à
mão, ligue **Exigir aprovação de novos aparelhos** na tela **Connect**.

## Convidados

Um convidado entra com usuário e senha próprios e vê só as máquinas e a pasta que você liberar.

1. No computador ou no celular, abra **Configurações › Convidados** e toque em **Adicionar convidado**.
2. Escolha o usuário (precisa ter `.` ou `@`, por exemplo `ana.silva`), a senha, as máquinas e a pasta
   de cada uma.
3. Passe o usuário e a senha ao convidado. Ele abre o app, digita os dois na tela de entrada e toca em
   **Entrar**, sem endereço.

Convidado criado antes desta versão aparece em **Contas antigas**: toque em **Trazer para o Connect** e
entre uma vez com o usuário e a senha da sua sincronização. A senha do convidado continua a mesma.

## Pelo QR, na mesma rede ou no Tailscale

1. No computador, abra **Configurações › Servidores** e clique em **Parear um celular**.
2. Em **Endereço no QR**, escolha o da rede local para usar em casa, ou o do Tailscale para usar de
   fora de casa.
3. No celular, toque em **Escanear QR** na tela de entrada e leia o código.
4. Confira se o código escrito embaixo do QR é o mesmo que aparece no celular.

Para usar o Tailscale, instale o app dele no celular e entre com a mesma conta do computador. O QR dá
acesso completo à máquina: não deixe ninguém fotografar a tela.

## Com usuário e senha

Se você já usa a sincronização entre aparelhos, toque em **Outras formas de entrar › Endereço e
token** na tela de entrada do celular, escolha usuário e senha e use os mesmos da sincronização. As máquinas liberadas para a sua conta aparecem
sozinhas.

## Tirar o acesso de um celular

Em **Aparelhos da conta**, no computador ou num celular já liberado, toque em **Tirar acesso** no
aparelho. Ele sai do Connect em todas as máquinas da conta em até um minuto. Um celular que também
entrou pelo QR continua entrando pela rede local e pelo Tailscale.

## Quando não conecta

- "Não consegui falar com…" num endereço do Tailscale: confira se o Tailscale está ligado no celular,
  na mesma conta do computador, e se o computador está ligado.
- A máquina aparece como **Fora do ar** no Connect: ligue o computador e espere o Hangar subir.
- O pedido do Connect sumiu antes de você aprovar: ele venceu. Peça de novo pelo celular.
