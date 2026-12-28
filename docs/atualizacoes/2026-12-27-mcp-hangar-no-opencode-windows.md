---
id: 2026-12-27-mcp-hangar-no-opencode-windows
titulo: As sessões do OpenCode passam a ter o MCP do Hangar e o Computer Use
comando_windows: if exist bin\hangar-server.exe (bin\hangar-server.exe mcp-register --root .) else ("%USERPROFILE%\.hangar\bin\hangar-server.exe" mcp-register --root .)
prova: ~/.local/bin/hangar-mcp-stdio.cmd
tipo: maquina
destrutivo: false
---

As sessões do OpenCode passam a falar com o Hangar como as dos outros agentes: listam e mandam recado
para outras sessões, usam o navegador embutido e o cofre de senhas; o Computer Use entra pelo registro que roda na
subida do servidor logo depois. Vale para as sessões abertas depois da atualização.
