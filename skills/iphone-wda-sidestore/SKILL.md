---
name: iphone-wda-sidestore
description: |
  iPhone pelo Linux com SideStore e WebDriverAgent (WDA) em conta Apple gratuita (perfil de 7
  dias), por cabo ou Wi-Fi. Use para instalar, renovar ou subir WDA, SideStore, LocalDevVPN ou um
  .ipa; diagnosticar WDA vencido, erro 103 ou porta 8100; operar Impactor, plumesign, zsign,
  go-ios, ios-ctl, tunneld, start-wda.sh, wda.sh ou ligar.sh; ou montar o ambiente para outra pessoa.
---

# iPhone pelo Linux: SideStore + WebDriverAgent

Conta Apple gratuita assina por **7 dias**: o **SideStore** renova apps comuns no iPhone; o **WDA**
não entra no SideStore e renova pelo Linux via `wda.sh`. Kit padrão em `~/Applications/ios-ctl`
(troque com `IOS_CTL=`).

## 1. Conferir estado (sempre primeiro)

```bash
~/Applications/ios-ctl/wda.sh status
```

Cabo vence se houver cabo e Wi-Fi. Pule direto para o passo que falta.

- **Kit ausente, SideStore/Wi-Fi (`tunneld`) por configurar, ou instalar um `.ipa` comum pelo
  SideStore:** leia [references/setup.md](references/setup.md).

## 2. Login Apple para `plumesign` (quando `wda.sh` sair com código 3)

Reaproveita `~/.config/PlumeImpactor/accounts.json` do Impactor (mesmo certificado).

- **Humano no terminal:** `~/Applications/ios-ctl/wda.sh login` (se código não chegar no aparelho,
  digite `sms` e depois os 6 dígitos).
- **Agente com cofre do Hangar** (senha nunca passa pelo chat; peça via `request_secret` se ausente
  em `vault_list`):

  ```bash
  # Bash: crie FIFO privado e anote $P
  P=$(mktemp -d) && mkfifo -m 600 "$P/login.in" && echo "$P"
  # vault_exec (env APPLE_PW = senha do Apple ID), com P=<anotado>:
  setsid nohup sleep 900 > $P/login.in & echo $! > $P/login.espera; \
  setsid nohup ~/Applications/ios-ctl/plumesign account login -u <apple-id> < $P/login.in > $P/login.log 2>&1 & \
  printf '%s\n' "$APPLE_PW" > $P/login.in; sleep 20; cat $P/login.log
  ```

  Se pedir código, pergunte ao usuário e envie `printf '<código>\n' > $P/login.in` (`sms` antes se
  não recebeu). Confirme `Successfully logged in` e encerre a espera com `kill $(cat $P/login.espera)`
  (não use `pkill -f "sleep 900"`, que mata o próprio shell).

## 3. Instalar, renovar e subir o WDA

```bash
~/Applications/ios-ctl/wda.sh install    # registra iPhone, busca perfil, assina com zsign e instala
~/Applications/ios-ctl/wda.sh renew      # renova só se faltar <= 3 dias (WDA_RENEW_DAYS); --force força
~/Applications/ios-ctl/start-wda.sh      # renova se preciso e sobe túnel + WDA (logs: $XDG_RUNTIME_DIR/ios-ctl)
curl -s "$(cat $XDG_RUNTIME_DIR/ios-ctl/wda-url)/status"   # "ready" : true
```

URL salva em `$XDG_RUNTIME_DIR/ios-ctl/wda-url` (`127.0.0.1:8100` no cabo; `<IP do iPhone>:8100` no
Wi-Fi, lido do `tunneld` a cada subida).

- Subir o WDA desliga a Correção Automática e o Texto Preditivo do iPhone; `start-wda.sh` os religa
  pelos Ajustes. Rode-o em primeiro plano e **espere ele terminar** antes de criar sessão ou tocar no
  iPhone: outra sessão derruba a do religamento. Em segundo plano, espere o processo encerrar, nunca o
  `/status`.
- Saída com código 4: o WDA está de pé e o teclado ficou desligado. Rode o comando que ele mostra até
  sair sem erro, antes de seguir; não conseguiu, diga ao usuário que ficou desligado.
- `install` assina com `zsign` para preservar `com.facebook.WebDriverAgentRunner` (remove `.dSYM`;
  `plumesign` só busca o perfil).
- `renew` troca só o perfil; o app volta a abrir mesmo já vencido. Se não subir depois (certificado
  trocado ou app apagado), rode `install`.
- Primeiro uso no iPhone: confie no desenvolvedor (Ajustes > Geral > VPN e Gerenciamento de Dispositivos).
- Vários iPhones no cabo: `UDID=<udid> wda.sh ...` (`start-wda.sh` exige apenas um conectado).
- Conta com múltiplos times: `wda.sh` seleciona o `team_id` salvo e valida o perfil retornado.

## Erros conhecidos

| Sintoma / Mensagem | Causa | Ação |
|---|---|---|
| `Developer API error 1100` / `wda.sh` código 3 | Sessão Apple vencida | Passo 2 |
| SideStore recusa WDA (`provisioning profile` / `WebDriverAgentRunner.xctest not found`) | SideStore 0.7 só aceita `.appex` em `PlugIns/` (editar o IPA não contorna) | `wda.sh install` |
| WDA instala mas `runwda` falha com 103 | ID do `.xctest` trocado (Impactor/SideStore) | `wda.sh install` |
| `IO error: not a terminal` no `plumesign sign` | Lista de times sem TTY | Use `wda.sh` (já cria PTY) |
| App do SideStore some após dias | Certificado diferente ou LocalDevVPN desligado | Reinstalar via Impactor ([setup.md](references/setup.md)) e ligar LocalDevVPN |
| `iOS 18.2+ removed QUIC tunnel support` | `pymobiledevice3` em Python < 3.13 | Reinstalar com Python 3.13+ ([setup.md](references/setup.md)) |
| `Failed to connect to usbmuxd socket` sem cabo | Comando só busca USB (`developer wda` / `go-ios`) | `tunneld` ativo ([setup.md](references/setup.md)) + `--tunnel <udid>` (ou `start-wda.sh`) |
| `start-wda.sh` código 4 / `aviso: não religou` / `outra automação tomou o iPhone` | Teclado não religado (tela travada ou sessão aberta no meio) | Rodar `restore-keyboard.py` de novo, com o iPhone desbloqueado |
| `achei 0 no cabo ... e 0 pelo Wi-Fi` | `tunneld` não vê o iPhone | `systemctl status pmd3-tunneld`; mesma rede; refazer pareamento Wi-Fi pelo cabo ([setup.md](references/setup.md)) |
