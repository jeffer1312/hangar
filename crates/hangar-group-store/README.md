# Modelo e persistência dos grupos

O `hangar-group-store` reúne o formato de disco dos grupos e as operações de arquivos que
antes moravam em `hangar-server::groups::{model, store}`. É um crate de persistência sobre
`hangar-core`. O servidor mantém os caminhos públicos anteriores por reexportações e coordena
autenticação, rede e fila de operações entre máquinas.

`Sidecar` conserva a leitura dos formatos `peer`, `peers`, `orq` e `fed`, a derivação do `gid`
legado e os vínculos entre sessões. `GroupRecord` conserva o protocolo e os campos serializados.
A persistência guarda a última versão emitida mesmo depois da exclusão do registro.

`PairDir` lê e grava sidecars, registros e identidade, funde contratos e os arquiva. O chamador
serializa as escritas. A troca por arquivo temporário e renomeação,
a durabilidade dos registros, as novas tentativas no Windows e os códigos dos avisos permanecem
iguais. O limitador de avisos é o mesmo de `hangar-core`, compartilhado com o servidor.

Os testes usam arquivos em pastas temporárias para cobrir a interoperabilidade dos formatos,
nomes, vínculos, identidade, contratos e erros de leitura. O teste de log confere os
campos publicados na exclusão. A prova de Windows mantém o caso de leitor segurando o sidecar.
