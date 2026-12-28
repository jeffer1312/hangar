# Connect: entrar e já ver os computadores

> **For agentic workers:** uma Task por vez. O mock aprovado é contrato: textos, ordem das telas e o que vem ligado.

**Goal:** a pessoa entra com Google ou com um código no e-mail, e todos os computadores da conta aparecem e conectam sozinhos em todo app
dela, sem liberar nem adicionar um por um.

**Por que:** quem tem três computadores precisa hoje liberar cada um e depois adicionar cada um em cada app. Uma pessoa tentou três vezes
e ficou com um computador que via os outros sem ser visto por eles.

**Mock aprovado (27/12/2026):** os vídeos `connect-login-celular.mp4` e `connect-login-desktop.mp4`, com o dono. Cursor, câmera, legenda e nomes são só do vídeo.

## Lotes — o que corre em paralelo

Serial: 1 → 2 (serviço, repositório `hangar-connect`) → 3 → 4. Depois 5 e 6 em paralelo. 7 e 8 no fim. A publicação do serviço espera o "sim" do dono, e os
apps só saem depois dela.

## As telas

1. **Entrada.** "Entre no Hangar" / "Seus computadores aparecem sozinhos.". Botão "Entrar com Google"; "ou"; campo "Seu e-mail" e "Continuar" → "Digite o código",
   "Enviamos para …", "Reenviar código". "Outras formas de entrar" guarda senha, QR, endereço e convite. **iPhone e iPad sem o botão do Google** (a loja exige Apple junto).
2. **"Você entrou" / "Estes já estão no seu app."**: os computadores da conta, de "Conectando…" a "Conectado"; no desktop, o próprio com "este".
3. **Todo app adiciona todos os computadores da conta**, ao entrar e enquanto estiver aberto. Desligado mostra "Entra quando ligar" e entra depois. Falha mostra o motivo e
   "Tentar de novo". O que a pessoa tirou deste app não volta sozinho; a linha mostra "Adicionar".
4. **Aviso nos outros aparelhos:** "Linux entrou na sua conta · agora · cidade", com "Não fui eu".
5. **Tela Connect:** "Computadores da conta" / "Quem entra nesta conta aparece aqui sozinho.". Situação na linha: "No seu app", "Adicionando…", "Entra quando ligar",
   "Esperando liberação" ou o botão "Adicionar". No menu: "Tirar deste app" separado de "Remover da conta". Interruptor "Exigir aprovação de novos aparelhos" /
   "Quem entrar espera você liberar em um que já está.", desligado.
6. **Senha continua**, e aparelho novo que entra por ela ainda precisa de "Liberar", uma vez, em qualquer um que já está.

## Contrato do serviço

- **Sessão provada:** nasce do código por e-mail ou do Google, nunca da senha. Aparelho ou PC registrado nos 15 minutos seguintes entra `approved`
  (`approved_by = "login"`), salvo com "exigir aprovação", quando espera como hoje. O primeiro da conta entra sempre.
- **E-mail trocado só com a senha não prova nada** (`accounts.proven_email` diferente de `email`): senão bastaria a senha para pôr outro e-mail e entrar. Passa a valer quando um aparelho
  liberado confirma a troca ou libera quem entrou por ele. O e-mail do próprio cadastro e os já confirmados antes valem.
- `POST /v1/login/email {email}` → `{request_id}`, igual exista ou não a conta. `POST /v1/login/email/confirm {request_id, email, code}` → `{token, name, created}`.
  O código é do pedido: 15 min, 5 tentativas; 5 por hora e 15 por dia por destinatário. Teto cheio é 429, nunca um 202 calado.
- **Conta pelo e-mail confirmado.** Existe: entra nela. Não existe: nasce sem senha, com nome sorteado, porque ele vai num endereço com certificado público; a tela mostra o e-mail.
  A conta nascida assim e nunca usada cede o e-mail a uma conta antiga que o confirme com a senha.
- `POST /v1/login/google {challenge, redirect}` → `{url}`. O navegador volta em `GET /v1/auth/google/callback`, que troca o código no servidor e manda a `redirect` um código de
  uso único (2 min) ou `error` (`google_cancelled`, `google_failed`, `google_email_unproven`). `POST /v1/login/google/finish {code, verifier}` → `{token, name, created}`.
  `redirect` só pode ser `http://127.0.0.1:<porta>/connect-login` ou `hangar://connect-login`. Sem rota de consulta: com ela, um link mandado a outra pessoa daria a conta dela a quem mandou.
- O e-mail do Google só vale com `email_verified` e sendo do Gmail ou de domínio do Google (`hd`); os outros usam o código.
- `GET`/`PUT /v1/accounts/settings` → `{require_approval, has_password}`, só para aparelho ou PC liberado.
- `GET /v1/devices` ganha `self_approved` (é o que o aviso mostra) e `login` (o PC e o app dele têm o mesmo: um aviso só).
- `POST /v1/devices/{id}/deny` ("Não fui eu"): tira o que entrou no mesmo login e o que esses liberaram, e encerra as sessões. 409 `same_login` se for o próprio.
- `POST /v1/machines` aceita `only_new`: nome já usado é 409 `machine_taken`, em vez de derrubar o outro computador.
- Conta sem senha: `POST /v1/accounts/deletion-code` → `{request_id}` e `DELETE /v1/accounts {email_code: {request_id, code}}`. "Esqueci a senha" cria a primeira sem derrubar aparelho.
- Sessão de aparelho liberado renova com o uso e é a última a sair pelo teto de dez.

## Regras dos apps

- **Convidado primeiro:** antes de mandar o código, `/v1/lookup`; se o e-mail for de convidado, pede a senha.
- **`created` sem computador nenhum:** "Já tem conta? Entre com a senha" antes de ligar este computador.
- **Ligar este computador:** manda `only_new` e, com o nome ocupado, tenta `nome-2`. Computador já ligado a outra conta: pergunta, nunca troca sozinho. Cota cheia: mostra o motivo e segue
  sem ligar. Servidor local que não anuncia `link_session`: pede para atualizar o Hangar.
- **Adicionar sozinho:** um pedido por computador, com espera crescente; para em recusa, 429 ou cartão pendente, e mostra "Tentar de novo". Credencial que o computador recusou não conta como ausente.
- **O que foi tirado:** só o toque em "Tirar deste app" grava, por serviço, conta e computador; sobrevive a sair e entrar, e "Adicionar" limpa.
- **Serviço sem as rotas novas (404):** a tela cai na entrada por senha.

### Task 1: Serviço — código por e-mail e sessão provada

- [x] **Step 1: migração, lida também pelo binário anterior**
- [x] **Step 2: rotas do código por e-mail e criação da conta sem senha**
- [x] **Step 3: registro de aparelho e de PC pela sessão provada; revogar encerra a sessão**
- [x] **Step 4: ajuste "exigir aprovação" e `self_approved` na lista**
- [x] **Step 5: apagar conta sem senha**
- [x] **Step 6: testes em `tests/login.rs`**

### Task 2: Serviço — Google

- [x] **Step 1: início, retorno e fim, com `state`, PKCE e `nonce`; a troca com o Google por um trait, dublado nos testes**
- [x] **Step 2: configuração (`HC_GOOGLE_CLIENT_ID`, `HC_GOOGLE_CLIENT_SECRET` em arquivo só do root); sem ela, 503 `google_unavailable`**
- [x] **Step 3: `deploy/README.md` e testes**

### Task 3: Cliente Rust e servidor da máquina

- [x] **Step 1: `crates/hangar-connect-client`: as rotas novas, com testes no transporte falso**
- [x] **Step 2: `LinkRequest` aceita `session_token` no lugar da senha e `only_new` (`crates/hangar-connect/src/state.rs`); `GET /api/connect` anuncia `link_session`**
- [x] **Step 3: `/api/connect/account-settings` pela chave da máquina; `docs/server-api.md`**

### Task 4: Core TypeScript

- [x] **Step 1: `packages/core/src/connectAccount.ts`: as rotas novas e `self_approved`, com testes**

### Task 5: Desktop nativo

- [x] **Step 1: tela de entrada e retorno do Google numa porta local de uso único (`desktop-native/src/app/sign_in.rs`)**
- [x] **Step 2: "Você entrou" e a ligação deste computador com a sessão**
- [x] **Step 3: adicionar sozinho, com a memória do que foi tirado deste app**
- [x] **Step 4: tela Connect: situação na linha, menu, interruptor e aviso com "Não fui eu"**
- [ ] **Step 5: folha da galeria comparada ao mock**

### Task 6: App Expo

- [x] **Step 1: tela de entrada; retorno do Google por `hangar://connect-login` (`mobile/app/+native-intent.tsx`), só no Android, com o segredo no cofre para sobreviver ao app fechado**
- [x] **Step 2: "Você entrou", adicionar sozinho e a memória do que foi tirado**
- [x] **Step 3: tela Hangar Connect: situação, folha de ações, interruptor e aviso**

### Task 7: Textos, regras e novidade

- [x] **Step 1: `docs/decisoes/plataforma.md` e `docs/USAGE.md`**
- [x] **Step 2: política de privacidade (`site/`): login com Google e código por e-mail**
- [x] **Step 3: novidade e dica do tour**

### Task 8: Vincular o Google a uma conta que já existe

- [x] **Step 1: serviço: `google_links`, `/v1/accounts/google` (POST, `/finish`, DELETE) e a entrada pelo vínculo**
- [x] **Step 2: cliente Rust, core e `/api/connect/account-google` pela chave da máquina**
- [x] **Step 3: linha Google na tela Connect, no computador e no Android**

### Task 9: Entrar em uso

- [ ] **Step 1: Google: publicar a tela de consentimento e pedir a verificação da marca, depois da política no ar**
- [ ] **Step 2: serviço em produção, com o "sim" do dono (verificação manual)**
- [ ] **Step 3: entrar com três computadores de verdade e um celular (verificação manual)**
