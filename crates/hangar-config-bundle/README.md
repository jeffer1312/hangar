# Pacotes de configuração

`hangar-config-bundle` lê e valida o pacote em memória, resolve os marcadores no destino e
aplica os itens com backup. O formato tar/gzip, o manifesto, os hashes, os modos dos arquivos,
os avisos e o relatório conservam o contrato da configuração compartilhada.

A entrada HTTP autentica e limita o corpo no servidor. O `hangar-harness-setup::config_sync` fornece os serviços
vivos pela interface `Services`: catálogo e preparação de contas, validação das preferências,
reconhecimento dos hooks instalados e edição pelo CLI Codex. O crate não depende do servidor.
O cadastro de chaves e os ajustes de sessão são lidos e gravados pelos donos deles, passados em `Context::owners`.

Com `Apply::expected`, cada entrada só é gravada se ainda tiver no destino o hash esperado, conferido na trava do arquivo,
e `Apply::outcomes` diz o que aconteceu com ela. Sem ele vale a cópia manual, que não confere e só relata por item.
`worktrees` e `placement` de uma origem sem o arquivo vão com o valor padrão e o nome em `defaults`: só a cópia manual os grava.
Os utilitários de caminhos, trava e substituição de arquivos vêm do `hangar-core`.

Os testes do pacote e da aplicação ficam neste crate. Os testes de integração com os serviços
vivos ficam em `hangar-harness-setup::config_sync`; os da entrada HTTP, em `hangar-server::config_sync`.
