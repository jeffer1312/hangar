# Pacotes de configuração

`hangar-config-bundle` lê e valida o pacote em memória, resolve os marcadores no destino e
aplica os itens com backup. O formato tar/gzip, o manifesto, os hashes, os modos dos arquivos,
os avisos e o relatório conservam o contrato da configuração compartilhada.

A entrada HTTP autentica e limita o corpo no servidor. O `hangar-harness-setup::config_sync` fornece os serviços
vivos pela interface `Services`: catálogo e preparação de contas, validação das preferências,
reconhecimento dos hooks instalados e edição pelo CLI Codex. O crate não depende do servidor.
Os utilitários de caminhos, trava e substituição de arquivos vêm do `hangar-core`.

Os testes do pacote e da aplicação ficam neste crate. Os testes de integração com os serviços
vivos ficam em `hangar-harness-setup::config_sync`; os da entrada HTTP, em `hangar-server::config_sync`.
