# Catálogo persistente de servidores pares

`Store` lê e altera o `peers.json` indicado pelo chamador, incluindo a lista dos aplicativos.
Cada `change` lê, altera e publica sob uma trava de arquivo; as leituras avulsas (`read`, `list`,
`app_list`, `token`) não pegam a trava. A gravação atômica e o codec JSON vêm do `hangar-core`. Formatos, revisão da lista, máscaras de tokens e códigos de erro são os
mesmos usados pelo servidor.

O `hangar-server` conserva a autenticação HTTP, a descoberta de caminhos, a identidade da máquina
e as chamadas de rede para emitir ou revogar aparelhos do Connect. O crate recebe os dados dessas
operações e devolve o caminho anterior quando o chamador precisa revogá-lo; não chama o servidor.

Os testes de rotas salvas do Connect ficam em `src/store.rs`. Os contratos públicos de escrita
concorrente e validação de identificadores ficam em `tests/persistence.rs`.
