# Setup inicial: kit, SideStore, apps `.ipa` e Wi-Fi (`tunneld`)

## 1. Montar o kit (uma vez por máquina)

Pasta `~/Applications/ios-ctl`:

| Arquivo | Origem | Função |
|---|---|---|
| `Impactor.AppImage` | release `khcrysalis/PlumeImpactor` | Instalar SideStore (GUI) |
| `plumesign` | mesma release (`plumesign-linux-x86_64`, `chmod +x`) | Login Apple e perfil CLI |
| `zsign` | `zhlynn/zsign` (`zsign-linux-x86_64.tar.gz`) | Assinar WDA mantendo ID `.xctest` |
| `ios` | `danielpaulus/go-ios` (`go-ios-linux.zip`, link `ios-amd64` → `ios`) | Túnel, dev image e `runwda` |
| `wda-base.ipa` | `appium/WebDriverAgent` (`WebDriverAgentRunner-Runner.zip`): `.app` em `Payload/` zipado como `.ipa` | WDA sem assinatura |
| `ca-com-apple.pem` | Certs do sistema + Apple Root CA (abaixo) | `ios image auto` |
| `wda.sh`, `start-wda.sh`, `restore-keyboard.py` | Symlinks para `scripts/` desta skill | Instalar, renovar e subir |

Instale `openssl` e `pymobiledevice3` com Python ≥ 3.13 (`uv tool install --python 3.13 pymobiledevice3`;
Python < 3.13 usa QUIC, recusado pelo iOS 18.2+):

```bash
K=~/Applications/ios-ctl; S=~/.claude/skills/iphone-wda-sidestore/scripts
ln -sf $S/wda.sh $S/start-wda.sh $S/restore-keyboard.py $K/
curl -fsSLo $K/apple-root.cer https://www.apple.com/appleca/AppleIncRootCertificate.cer
openssl x509 -inform DER -in $K/apple-root.cer -out $K/apple-root.pem
cat /etc/ssl/certs/ca-certificates.crt $K/apple-root.pem > $K/ca-com-apple.pem
```

`restore-keyboard.py` busca rótulos em PT-BR ("Correção Automática", "Texto Preditivo"); em outro
idioma apenas avisa sem alterar nada.

## 2. SideStore e apps `.ipa` no iPhone (pelo Impactor, com o usuário)

Instale o SideStore sempre pelo Impactor (grava `ALTCertificate.p12` no SideStore para compartilhar
o mesmo certificado com apps e WDA; certificados diferentes se revogam mutuamente):

1. Baixe o `.ipa` de `SideStore/SideStore` (releases).
2. Conecte o iPhone desbloqueado no cabo e aceite "Confiar neste computador".
3. Abra `Impactor.AppImage`, faça login com o Apple ID → **Import .ipa / .tipa** → selecione
   SideStore → **Install**.
4. Na aba de utilitários do Impactor, clique em **Install Pairing** no SideStore.
5. No iPhone: ative **Modo Desenvolvedor** (Ajustes > Privacidade e Segurança) e reinicie se pedido.
6. Confie no desenvolvedor em Ajustes > Geral > VPN e Gerenciamento de Dispositivos.
7. Instale **LocalDevVPN** (App Store) e mantenha ligado para renovação sem PC (iOS permite só 1
   VPN ativa: LocalDevVPN desliga Tailscale).
8. Abra o SideStore usando o mesmo Apple ID do Impactor.

Apps comuns (ex.: `.ipa` do Hangar) entram pelo SideStore: **My Apps > +** (via app Arquivos).
Limites gratuitos: **3 apps assinados simultâneos** (SideStore + 2; com Hangar + WDA fecha a conta)
e **10 App IDs / 7 dias**.

## 3. Sem cabo (Wi-Fi via `tunneld`)

iPhone e PC precisam estar na mesma rede.

1. **Uma vez no cabo (iPhone desbloqueado):**
   ```bash
   pymobiledevice3 lockdown wifi-connections on
   pymobiledevice3 lockdown remotepairing --pair  # grava ~/.pymobiledevice3/remote_<udid>.plist
   ```
2. **Uma vez por máquina (`tunneld` como serviço root, `HOME` apontando para o pareamento acima):**
   ```bash
   sudo tee /etc/systemd/system/pmd3-tunneld.service >/dev/null <<EOF
   [Unit]
   Description=pymobiledevice3 tunneld (iPhone pelo Wi-Fi)
   After=network-online.target
   Wants=network-online.target

   [Service]
   Environment=HOME=$HOME
   ExecStart=$(command -v pymobiledevice3) remote tunneld --no-usb --no-usbmux
   Restart=on-failure

   [Install]
   WantedBy=multi-user.target
   EOF
   sudo systemctl daemon-reload && sudo systemctl enable --now pmd3-tunneld
   curl -s http://127.0.0.1:49151/   # UDID com "interface": <IP do iPhone>
   ```
   Escuta só em `127.0.0.1:49151` (acessível a qualquer usuário local). Sem cabo, `start-wda.sh`
   sobe o WDA com `pymobiledevice3 developer dvt xcuitest`.
