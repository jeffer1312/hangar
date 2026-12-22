# hangar - instalacao completa no Windows.
# ATENCAO: este arquivo PRECISA ser gravado em UTF-8 COM BOM.
# O Windows PowerShell 5.1 (o que vem no Windows) le script sem BOM como cp1252, e ai um
# travessao U+2014 (E2 80 94) vira 'a-E2-80-94' -> o byte 0x94 e a ASPA CURVA U+201D, que o
# PowerShell aceita como DELIMITADOR DE STRING. A primeira ocorrencia abre uma string que
# nunca fecha, engole o resto do arquivo e o erro sai como 'MissingEndCurlyBrace' numa funcao
# qualquer, dezenas de linhas antes. Medido: install.ps1 nao parseava no PS 5.1.
#
#   powershell -ExecutionPolicy Bypass -File install.ps1            # interativo
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Sim       # aceita tudo
#   powershell -ExecutionPolicy Bypass -File install.ps1 -SoChecar  # so diz o que falta
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Update    # re-aplica o que o git pull nao atualiza
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Avancado  # volta a perguntar tudo
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Agentes codex,pi  # claude, codex, pi, omp, kimi, antigravity
#   powershell -ExecutionPolicy Bypass -File install.ps1 -App -Tailscale sim -SemNativo  # assistente do app nativo
#   -ConsertarRoda (so com -App): conserta a roda do mouse reiniciando o psmux, que fecha as sessoes abertas
#
# Espelha o install.sh do Linux. Escrito pra Windows PowerShell 5.1 (o que vem no Windows):
# nada de operador ternario nem API de .NET Core, senao quebra em quem nao instalou o PS 7.
# -Update: modo do hook post-merge (.git/hooks/post-merge, instalado pelo install.sh). Re-aplica
# o que o `git pull` NAO atualiza sozinho - deps do backend, build do front, wrapper, tarefa
# agendada - e nao toca em nada que peca decisao ou elevacao: sem instalar dependencia, sem
# token, sem firewall, sem Tailscale. Um hook que trava pedindo confirmacao no meio de um pull
# e pior que hook nenhum.
param([switch]$Sim, [switch]$SoChecar, [switch]$Update, [switch]$Avancado, [string]$Agentes,
      [switch]$App, [ValidateSet('sim', 'nao')][string]$Tailscale, [switch]$SemNativo, [switch]$ConsertarRoda)
if ($Update) { $Sim = $true }

# -App: modo do assistente do app nativo. As marcas ##HANGAR-* sao o contrato com ele
# (docs/superpowers/specs/2026-10-06-instalador-grafico-design.md).
$HangarProtocol = 2
# Antes do try: o finally do fim le os dois mesmo quando a falha vem antes de tudo.
$script:currentStep = ''
$script:finalState = 'falhou'
# Os lancadores .cmd vao na codepage do console de quem os roda, nunca na UTF-8 do -App.
$script:launcherCodePage = [Console]::OutputEncoding.CodePage
if ($App) {
    # O console que o app passa pode ja estar em UTF-8; o terminal que roda o .cmd abre na OEM do sistema.
    try { $script:launcherCodePage = [int](Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Nls\CodePage').OEMCP } catch { }
    # O app le a saida como UTF-8; sem isto o 5.1 escreveria na codepage OEM do console.
    try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { }
    $OutputEncoding = New-Object System.Text.UTF8Encoding $false
    Write-Host "##HANGAR-PROTOCOLO## $HangarProtocol"
}
# A senha do celular chega pelo ambiente, nunca pelo argv; sai dele ja aqui, para nenhum
# instalador de terceiro chamado depois herda-la.
$tokenDoApp = ''
if ($App) { $tokenDoApp = "$env:HANGAR_TOKEN" }
Remove-Item Env:HANGAR_TOKEN -ErrorAction SilentlyContinue
# So o bootstrap manda isto, enquanto ha o marcador da instalacao nova: depois de marcar, rodar de novo nao marca passo.
$pacoteNovo = ($env:HANGAR_FRESH_PACKAGE -eq '1')
Remove-Item Env:HANGAR_FRESH_PACKAGE -ErrorAction SilentlyContinue

# O Hangar pilota agentes de codigo e precisa de pelo menos um; o Claude Code e o padrao, nao o unico.
$todosAgentes = @('claude', 'codex', 'pi', 'omp', 'kimi', 'antigravity')
$nomesAgentes = @{ claude = 'Claude Code'; codex = 'Codex'; pi = 'Pi'; omp = 'omp'; kimi = 'Kimi Code'; antigravity = 'Antigravity' }
# O id do Antigravity e o do produto e o comando e `agy`, como no harness_setup::commands::program.
function Programa-Agente($id) {
    if ($id -eq 'antigravity') { return 'agy' }
    return $id
}
function Lista-Agentes($texto) {
    # Virgula ou espaco: chamado de dentro do PowerShell, `-Agentes codex,pi` chega como "codex pi".
    $lista = @("$texto" -split '[,\s]+' | Where-Object { $_ })
    if ($lista.Count -eq 0 -or @($lista | Where-Object { $todosAgentes -notcontains $_ }).Count) { return $null }
    return ,$lista
}
$listaAgentes = @()
if ($Agentes) {
    $listaAgentes = Lista-Agentes $Agentes
    if (-not $listaAgentes) {
        Write-Host "-Agentes aceita, separados por virgula: $($todosAgentes -join ', ')"
        if ($App) {
            Write-Host '##HANGAR-ERRO## inesperado'
            Write-Host "##HANGAR-FALHA## -Agentes veio com um agente desconhecido: $Agentes"
            Write-Host '##HANGAR-FIM## falhou'
        }
        exit 1
    }
}

$ErrorActionPreference = 'Stop'
$raiz = Split-Path -Parent $MyInvocation.MyCommand.Path
# Modo pacote: esta pasta e uma versao extraida (manifest.json sem .git, o criterio do install_root).
# Binarios e tela vieram prontos: nada de git nem build da tela.
$pacote = (Test-Path -LiteralPath "$raiz\manifest.json") -and -not (Test-Path -LiteralPath "$raiz\.git")
# O hangar-server da instalacao (regra unica em scripts\hangar-server-command.ps1). No checkout novo
# ele so existe depois do passo dos binarios Rust.
$serverCommand = Join-Path $raiz 'scripts\hangar-server-command.ps1'
# No pacote vale o binario desta versao: no passo da atualizacao o current ainda aponta a anterior,
# que nao conhece os subcomandos novos. Escolha explicita (CP_RUST_SERVER_BIN) continua vencendo.
$serverBinary = Join-Path $raiz 'bin\hangar-server.exe'
$serverOwn = $pacote -and -not "$env:CP_RUST_SERVER_BIN".Trim() -and (Test-Path -LiteralPath $serverBinary -PathType Leaf)
# No -Update do checkout o hangar-server achado pode ser mais antigo que este codigo: subcomando que
# ele nao conhece (saida 2 com argumentos validos) vira aviso, com o motivo. No pacote e na
# instalacao nova o binario veio com o codigo, e a falta e erro.
$serverOldWarns = $Update -and -not $pacote
$serverOutput = ''
# Roda um subcomando do hangar-server desta instalacao e guarda a saida (stdout e stderr) para o
# ServerTooOld conferir a frase: saida 2 sozinha nao prova que o binario e antigo.
function Srv {
    $anterior = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        # "$_" tira do stderr o embrulho de ErrorRecord do PowerShell: fica so o texto da linha.
        if ($script:serverOwn) { $script:serverOutput = (& $serverBinary @args 2>&1 | ForEach-Object { "$_" }) -join "`n" }
        else { $script:serverOutput = (& $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File $serverCommand @args 2>&1 | ForEach-Object { "$_" }) -join "`n" }
        $rc = $LASTEXITCODE
        # Sem isto a falha so diria "rodar na mao", sem a causa que o hangar-server deu.
        if ($rc -ne 0) { $script:serverOutput.Trim() -split "`r?`n" | ForEach-Object { Write-Host "      $_" } }
        return $rc
    } finally { $ErrorActionPreference = $anterior }
}
function ServerTooOld($rc, $what, $sub) {
    if ($rc -ne 2 -or -not $script:serverOldWarns -or $script:serverOutput -notmatch 'subcomando desconhecido') { return $false }
    Falta "${what}: o hangar-server desta maquina e anterior a este codigo (nao tem '$sub') - rode scripts\install-server-binaries.ps1 e .\install.ps1 -Update de novo"
    return $true
}
. "$raiz\scripts\windows-tasks.ps1"
. "$raiz\scripts\windows-wrappers.ps1"
$installMutex = $null
$installLocked = $false
$pausedRecovery = @{}
# Fica antes do try porque o finally a chama mesmo quando a trava falha na primeira linha.
# Idempotente: roda antes da pausa final e de novo no finally.
function Liberar-Instalacao {
    try {
        foreach ($taskName in @($script:pausedRecovery.Keys)) {
            # Tarefa que nao existe mais nao tem o que repor (e um erro aqui, no finally de tudo,
            # mascararia a falha que trouxe a instalacao ate aqui).
            if (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) {
                Restaurar-Recuperacao $taskName $script:pausedRecovery[$taskName]
            }
        }
        $script:pausedRecovery.Clear()
    } finally {
        if ($script:installLocked) { $script:installMutex.ReleaseMutex(); $script:installLocked = $false }
        if ($script:installMutex) { $script:installMutex.Dispose(); $script:installMutex = $null }
    }
}

try {
if (-not $SoChecar) {
    $installMutex = New-Object Threading.Mutex($false, 'Local\HangarInstall')
    try { $installLocked = $installMutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $installLocked = $true }
    if (-not $installLocked) {
        $script:errorCode = 'instalacao-ocupada'
        throw 'Outra instalacao ou recuperacao do Hangar esta em andamento; tente novamente ao terminar'
    }
}
$pendencias = @()

# Log da instalacao. NUNCA no -Update (roda pelo hook post-merge, e um `git pull` nao pode abrir
# transcript) nem no -SoChecar, que por contrato nao escreve NADA no disco - nem a pasta do log.
# O transcript captura Read-Host E Write-Host, entao todo trecho que mostra o token roda entre
# Pausa-Log e Retoma-Log - senao a credencial fica em texto puro no arquivo.
$logInstall = Join-Path $env:LOCALAPPDATA 'hangar\logs\privado\install.log'
$script:temLog = (-not $Update) -and (-not $SoChecar)
if ($script:temLog) {
    New-Item -ItemType Directory -Force -Path (Split-Path $logInstall) | Out-Null
    try { Start-Transcript -Path $logInstall -Append | Out-Null } catch { }
}
function Pausa-Log  { if ($script:temLog) { try { Stop-Transcript | Out-Null } catch { } } }
function Retoma-Log { if ($script:temLog) { try { Start-Transcript -Path $logInstall -Append | Out-Null } catch { } } }

# A janela esperando Enter nao segura a trava: atualizador e vigia ficariam barrados ate alguem
# fecha-la. Pausa so com console interativo: com stdin de pipe o Read-Host volta na hora, e no
# -Update travaria um `git pull` esperando tecla.
function Pausa-Fim {
    # Falha aqui nao pode fechar a janela antes de alguem ler; o finally tenta de novo e a mostra.
    try { Liberar-Instalacao } catch { Erro "nao consegui liberar a instalacao: $_" }
    if ($script:Interativo -and -not $Update) { Read-Host '  Enter pra fechar' | Out-Null }
}

function Titulo($m) {
    # Título numerado ("3/8 ...", "5d/8 ...") ganha a barra de progresso; os demais seguem sem.
    if ($m -match '^(\d+)[a-z]?/8\s') {
        $barra = ('#' * [int]$Matches[1]).PadRight(8, '-')
        Write-Host ("`n  [{0}] {1}" -f $barra, $m) -ForegroundColor Cyan
    } else {
        Write-Host "`n$m" -ForegroundColor Cyan
    }
}
function Ok($m)     { Write-Host "  ok  $m" -ForegroundColor Green }
function Nota($m)   { Write-Host "      $m" -ForegroundColor DarkGray }
function Falta($m)  { Write-Host "  --  $m" -ForegroundColor Yellow }
function Erro($m)   { Write-Host "  X   $m" -ForegroundColor Red }

# Pendencia COM motivo, marcada pra tela do Atualizar. O app le a saida crua deste script e so
# mostra as ultimas linhas — que sao o portao do fim, sem o motivo. A marca `##HANGAR-FALHA##`
# (irma da `##HANGAR-AVISO##`) e o que o atualizar.py filtra; o `--` amarelo e enfeite.
$script:falhasMarcadas = @()
function Falha($rotulo, $motivo) {
    Falta "${rotulo}: $motivo"
    $script:falhasMarcadas += $rotulo
    Write-Host "##HANGAR-FALHA## ${rotulo}: $motivo"
    # A pendencia sai na hora, como a do Add-AppPending; o codigo ja guardado vale, senao 'outro'.
    $codigo = $script:pendingCodes[$rotulo]
    if (-not $codigo) { $codigo = 'outro' }
    Add-AppPending $rotulo $codigo
}

function Pare($mensagem, $dicas, $codigo) {
    # Parada de passo ESSENCIAL: os passos seguintes dependem deste, e seguir adiante só
    # enterrava a causa. Extra opcional que falhou NÃO passa por aqui — vai pro `$pendencias`
    # e o portão do fim diz "NAO terminou".
    # O codigo vem antes, tambem no terminal: o app troca a mensagem pela frase e pelo botao dele.
    # Sem codigo conhecido vale 'inesperado', e a frase segue na FALHA logo abaixo.
    if (-not $codigo) { $codigo = 'inesperado' }
    Write-Host "##HANGAR-ERRO## $codigo"
    Erro $mensagem
    Write-Host "##HANGAR-FALHA## $mensagem"
    foreach ($d in $dicas) { Nota $d }
    Nota 'instalacao interrompida neste passo. Re-rodar continua de onde parou.'
    # Sem a pausa, a janela aberta por duplo clique FECHA e ninguém lê o motivo — o mesmo
    # cuidado do Read-Host do fim.
    Pausa-Fim
    Pausa-Log
    exit 1
}

# Marcas de etapa do assistente; so no -App. A ##HANGAR-FIM## sai no finally do fim do arquivo.
function Mark-Step($etapa, $estado) {
    if (-not $App) { return }
    if ($estado -eq 'fazendo') { $script:currentStep = $etapa }
    Write-Host "##HANGAR-PASSO## $etapa $estado"
}
$script:pendingCodes = @{}
# Pendencias ja anunciadas ao app: o portao do fim so repete as que nao passaram pelo Add-AppPending.
$script:pendingSent = @{}
$script:depsError = ''
function Mark-Item($id, $estado, $texto) { if ($App) { Write-Host "##HANGAR-ITEM## $id $estado $texto" } }
# Item de uma parte inteira: pendente quando ela somou pendencia desde a contagem $antes.
function Mark-ItemSince($id, [int]$antes, $texto) {
    $estado = 'ok'
    if (@($script:pendencias).Count -gt $antes) { $estado = 'pendente' }
    Mark-Item $id $estado $texto
}
# Pendencia com codigo para o app (a frase e o botao saem dele); sem codigo vira 'outro'.
function Add-AppPending($rotulo, $codigo) {
    if ($script:pendencias -notcontains $rotulo) { $script:pendencias += $rotulo }
    $script:pendingCodes[$rotulo] = $codigo
    # Na hora, como no Linux: o aviso da tela (HTTPS, login) nao pode esperar o fim da instalacao.
    if (-not $App) { return }
    if (-not $script:pendingSent) { $script:pendingSent = @{} }
    if ($script:pendingSent.ContainsKey($rotulo)) { return }
    $script:pendingSent[$rotulo] = $true
    Write-Host "##HANGAR-PENDENCIA## $codigo $rotulo"
}
function Test-Internet {
    # TCP basta para separar "sem rede" de "o programa falhou", sem depender do TLS do 5.1.
    $c = New-Object Net.Sockets.TcpClient
    try { return $c.ConnectAsync('github.com', 443).Wait(10000) } catch { return $false } finally { $c.Dispose() }
}
function Policy-Locked {
    # Regra imposta pela TI vence o Set-ExecutionPolicy do usuario e o -ExecutionPolicy da linha de comando.
    foreach ($escopo in @('MachinePolicy', 'UserPolicy')) {
        if (@('Restricted', 'AllSigned') -contains [string](Get-ExecutionPolicy -Scope $escopo)) { return $true }
    }
    return $false
}
function Send-TailscaleLink($linha) {
    # O app abre o navegador com este link; no terminal ele ja aparece na propria linha.
    if ($App -and "$linha" -match '(https://login\.tailscale\.com/\S+)') { Write-Host "##HANGAR-LINK## tailscale-login $($Matches[1])" }
}
# O link de habilitar o HTTPS/Serve que o `tailscale serve` imprime antes de ficar esperando. So o do
# login.tailscale.com: a linha de sucesso do serve tambem traz um https, o do proprio no.
$script:serveLink = ''
function Send-ServeLink($linha) {
    if ("$linha" -match '(https://login\.tailscale\.com/\S+)') {
        if ($script:serveLink -eq $Matches[1]) { return }
        $script:serveLink = $Matches[1]
        if ($App) { Write-Host "##HANGAR-LINK## tailscale-https $($script:serveLink)" }
    }
}

# Da pra PERGUNTAR alguma coisa nesta execucao? Medido em 21/08/2026 nesta VM: com o stdin vindo
# de um pipe — que e o caso de `irm ... | iex` chamado por outro processo, e de qualquer execucao
# por SSH/tarefa — `[Console]::IsInputRedirected` volta True e o `Read-Host` responde STRING VAZIA
# na hora, sem esperar ninguem. Era assim que o passo 3/8 gerava um token aleatorio "porque o
# usuario apertou Enter" e seguia adiante sem nunca mostrar o token: a pessoa terminava a
# instalacao sem a credencial. Ler do console real (CONIN$) nao e caminho: o File.Open recusa o
# dispositivo ("FileStream foi solicitado a abrir um dispositivo que nao era um arquivo") e a
# alternativa seria P/Invoke de CreateFile dentro de um instalador.
# -App: quem responde e o app; nada aqui espera teclado.
$script:Interativo = (-not $App) -and (-not [Console]::IsInputRedirected)

# No -App, uma marca de vida a cada 15 s por item enquanto ele trabalha, para o app separar "demorando"
# de "parado". A primeira chamada de um item so marca a hora.
function Send-Alive([string]$item) {
    if (-not $App -or -not $item) { return }
    if ($null -eq $script:nextAlive) { $script:nextAlive = @{} }
    $agora = Get-Date
    if (-not $script:nextAlive.ContainsKey($item)) { $script:nextAlive[$item] = $agora.AddSeconds(15); return }
    if ($agora -ge $script:nextAlive[$item]) {
        Write-Host "##HANGAR-VIVO## $item"
        $script:nextAlive[$item] = $agora.AddSeconds(15)
    }
}

# Start-Process -Verb RunAs so volta depois da resposta ao UAC: num runspace a parte, o prazo e as
# marcas de vida de quem chama seguem correndo com a janela do UAC aberta. $Launch so muda no teste.
function Start-ElevatedAsync([string]$exe, [string[]]$argumentos,
        [string]$Launch = 'param($e, $a) Start-Process $e -Verb RunAs -PassThru -ArgumentList $a') {
    $rs = [runspacefactory]::CreateRunspace()
    # O ShellExecuteEx do RunAs pede thread STA.
    $rs.ApartmentState = 'STA'
    $rs.Open()
    $ps = [powershell]::Create()
    $ps.Runspace = $rs
    $null = $ps.AddScript($Launch).AddArgument($exe).AddArgument($argumentos)
    return [pscustomobject]@{ Shell = $ps; Async = $ps.BeginInvoke() }
}

# Na instalacao comum, pede UAC apenas para o comando que precisa de admin.
# O prazo conta do pedido do UAC: um UAC sem resposta ou um comando elevado travado nao seguram a
# instalacao. O UAC sem resposta nao tem como ser fechado daqui e segue aberto; a etapa vira pendencia
# e, se a pessoa aceitar depois, o processo elevado sai sem rodar o comando.
# Com $OnLine, o comando elevado grava a saida num arquivo que este processo acompanha linha a linha
# (a janela elevada e oculta e o cano dela nao chega aqui), entao o link do Tailscale tambem aparece.
# $script:elevatedTimedOut diz se parou pelo prazo; $script:elevatedOutput guarda as linhas.
function Eleva-E-Roda($descricao, $comando, [scriptblock]$OnLine, [int]$Prazo = 120, [string]$AliveItem) {
    $script:elevatedTimedOut = $false
    $script:elevatedOutput = New-Object 'System.Collections.Generic.List[string]'
    if (-not (EhAdmin)) {
        # No -App a confirmacao do Windows aparece mesmo sem terminal; a tela 2 ja disse quantas virao.
        if (-not $script:Interativo -and -not $App) { Nota "$descricao - precisa de UAC, e nao ha terminal pra confirmar"; return $false }
        Nota "vai pedir a senha de administrador (UAC) so pra: $descricao"
    }
    $arquivo = $null
    if ($OnLine) {
        $arquivo = Join-Path $env:TEMP ('hangar-elevado-' + [guid]::NewGuid().ToString('N') + '.log')
        $alvo = $arquivo.Replace("'", "''")
        # Sem aspas duplas: o Start-Process junta os argumentos sem escapar, e o powershell.exe as comeria.
        $comando = "& { $comando } 2>&1 | ForEach-Object { [IO.File]::AppendAllText('$alvo', ([string]`$_ + [Environment]::NewLine)) }; exit `$LASTEXITCODE"
    }
    # O UAC que ficou aberto alem do prazo nao pode rodar o comando depois: o elevado so segue se pegar
    # (apagar) este arquivo, e quem desiste da espera o apaga antes. Sem o arquivo, sai 5 sem mexer em nada.
    $bilhete = Join-Path $env:TEMP ('hangar-elevado-' + [guid]::NewGuid().ToString('N') + '.ok')
    try {
        [IO.File]::WriteAllText($bilhete, '')
        $comando = "try { Remove-Item -LiteralPath '$($bilhete.Replace("'", "''"))' -ErrorAction Stop } catch { exit 5 }; $comando"
    } catch {
        Nota "nao gravei o arquivo que libera o comando elevado ($($_.Exception.Message)); segue sem ele"
        $bilhete = $null
    }
    $pidElevado = $null
    $leitor = $null
    $resto = ''
    $avisouLeitura = $false
    # Dot-source: o leitor aberto e a linha pela metade ficam no escopo da funcao, e cada leitura pega
    # so o que chegou desde a anterior.
    $lerNovas = {
        if (-not $arquivo) { return }
        if (-not $leitor) {
            if (-not (Test-Path -LiteralPath $arquivo)) { return }
            try { $leitor = New-Object IO.StreamReader ([IO.File]::Open($arquivo, 'Open', 'Read', 'ReadWrite, Delete')) } catch {
                if (-not $avisouLeitura) { $avisouLeitura = $true; Nota "nao li a saida do comando elevado: $($_.Exception.Message)" }
                return
            }
        }
        try { $partes = ($resto + $leitor.ReadToEnd()) -split '\r?\n' } catch {
            if (-not $avisouLeitura) { $avisouLeitura = $true; Nota "nao li a saida do comando elevado: $($_.Exception.Message)" }
            return
        }
        $resto = $partes[-1]
        for ($i = 0; $i -lt $partes.Count - 1; $i++) {
            $script:elevatedOutput.Add($partes[$i])
            if ($partes[$i].Trim()) { & $OnLine $partes[$i] }
        }
    }
    $p = $null
    try {
        $fim = (Get-Date).AddSeconds($Prazo)
        $lancador = Start-ElevatedAsync $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-Command', $comando)
        while ($true) {
            if (-not $p) {
                if ($lancador.Async.AsyncWaitHandle.WaitOne(500)) {
                    try { $p = @($lancador.Shell.EndInvoke($lancador.Async))[0] } catch { $p = $null }
                    $lancador.Shell.Runspace.Dispose(); $lancador.Shell.Dispose()
                    if (-not $p) { return $false }   # UAC recusado ou fechado
                    # Sem o handle aberto agora, o PowerShell 5.1 deixa o ExitCode vazio depois que o processo sai.
                    $null = $p.Handle
                    # O app encerra o elevado por este pid quando a pessoa desiste: o taskkill dele, sem admin, nao o alcanca.
                    try {
                        $pidElevado = Join-Path $env:LOCALAPPDATA 'hangar\logs\privado\setup\elevado.pid'
                        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $pidElevado) | Out-Null
                        [IO.File]::WriteAllText($pidElevado, [string]$p.Id, (New-Object Text.ASCIIEncoding))
                    } catch {
                        Nota "nao gravei o pid do processo elevado em $pidElevado ($_)"
                        $pidElevado = $null
                    }
                    continue
                }
            } elseif ($p.WaitForExit(500)) { break }
            . $lerNovas
            Send-Alive $AliveItem
            if ((Get-Date) -ge $fim) {
                $script:elevatedTimedOut = $true
                if (-not $p) {
                    # O runspace fica preso no UAC aberto; descartar ele esperaria a resposta.
                    Nota "$descricao - o UAC ficou sem resposta por $Prazo s; segui sem esperar (a janela do UAC pode seguir aberta)"
                    return $false
                }
                Nota "$descricao - sem resposta em $Prazo s (comando elevado parado); parei de esperar"
                # O processo elevado pode recusar o kill de quem nao e admin; tenta a arvore e segue.
                Nativo taskkill /PID $p.Id /T /F | Out-Null
                try { $p.Kill() } catch { }
                $null = $p.WaitForExit(2000)
                . $lerNovas
                return $false
            }
        }
        . $lerNovas
        return ($p.ExitCode -eq 0)
    } finally {
        if ($bilhete) { Remove-Item -LiteralPath $bilhete -Force -ErrorAction SilentlyContinue }
        if ($leitor) { $leitor.Dispose() }
        if ($arquivo) { Remove-Item -LiteralPath $arquivo -Force -ErrorAction SilentlyContinue }
        # Elevado que sobreviveu ao kill fica no arquivo: so o app, com o UAC dele, ainda o encerra.
        if ($pidElevado -and $p.HasExited) { Remove-Item -LiteralPath $pidElevado -Force -ErrorAction SilentlyContinue }
    }
}

# Espera a pessoa fazer algo fora do instalador (ligar uma opcao, habilitar HTTPS no site) e
# CONFERE antes de seguir - nunca "rode o instalador de novo". 'p' pula e vira pendencia.
function Espere-Ate($oQueFazer, [scriptblock]$prova) {
    if (& $prova) { return $true }
    if (-not $script:Interativo) { return $false }
    while ($true) {
        $r = Read-Host "  Quando tiver $oQueFazer, aperte Enter pra eu conferir (ou 'p' pra pular)"
        if ($r -match '^[Pp]') { return $false }
        if (& $prova) { return $true }
        Falta 'ainda nao - confira e tente de novo'
    }
}

function Reparar-DonoTarefa($nome) {
    Falta "a tarefa $nome pertence ao Administrador (instalador rodado elevado um dia) - o Atualizar nao consegue mexer nela"
    if (-not (Pergunte-Mesmo "  Recriar $nome como sua? (pede a senha de admin uma vez, so pra apagar a antiga)")) { return $false }
    $ok = Eleva-E-Roda "apagar a tarefa antiga $nome" "Unregister-ScheduledTask -TaskName '$nome' -Confirm:`$false"
    return $ok -and -not (Get-ScheduledTask -TaskName $nome -ErrorAction SilentlyContinue)
}

# Suspende o reinicio automatico (<RestartOnFailure>) de uma tarefa e devolve o bloco REMOVIDO em
# XML, pra quem chamou repor depois. $null = nao havia o que pausar.
#
# Por que XML e nao Set-ScheduledTask (medido 12/09/2026, foi o bug que travou a instalacao):
# zerar o RestartCount gera um <RestartOnFailure> com <Interval> e sem <Count>, e o Agendador
# recusa o XML inteiro - HRESULT 0x80041319, "Um elemento ou atributo necessario esta faltando no
# XML da tarefa. (43,8):Count:". Passar um -Settings NOVO sem recuperacao nenhuma da o MESMO erro:
# o Set funde com o XML existente e o <Interval> sobrevive sozinho. Re-registrar o XML e o unico
# caminho que funciona, e ele preserva o resto (gatilhos, principal, acao, diretorio, demais
# settings) e NAO derruba instancia em execucao - medido com a tarefa Running e o processo filho
# vivo antes e depois. A posicao do no dentro de <Settings> nao importa no re-registro (testadas
# as tres: fim, inicio e na original), por isso o Restaurar- simplesmente adiciona de volta.
function Suspender-Recuperacao([string]$nome) {
    $doc = [xml](Export-ScheduledTask -TaskName $nome -ErrorAction Stop)
    $ns = New-Object Xml.XmlNamespaceManager $doc.NameTable
    $ns.AddNamespace('t', $doc.DocumentElement.NamespaceURI)
    $no = $doc.SelectSingleNode('//t:Settings/t:RestartOnFailure', $ns)
    if (-not $no) { return $null }
    $guardado = $no.OuterXml
    [void]$no.ParentNode.RemoveChild($no)
    Register-ScheduledTask -TaskName $nome -Xml $doc.OuterXml -Force -ErrorAction Stop | Out-Null
    return $guardado
}

# Repoe o bloco no XML ATUAL da tarefa, nao o XML inteiro de antes: entre o pause e aqui o passo
# 7/8 re-registra a tarefa com caminhos novos (.vbs, diretorio, executavel do venv), e reescrever o
# XML velho desfaria justamente a instalacao que acabou de rodar. Tarefa que ja voltou com
# recuperacao propria (o caso do 7/8) sai sem toque.
function Restaurar-Recuperacao([string]$nome, [string]$blocoXml) {
    if (-not $blocoXml) { return }
    $doc = [xml](Export-ScheduledTask -TaskName $nome -ErrorAction Stop)
    $ns = New-Object Xml.XmlNamespaceManager $doc.NameTable
    $ns.AddNamespace('t', $doc.DocumentElement.NamespaceURI)
    if ($doc.SelectSingleNode('//t:Settings/t:RestartOnFailure', $ns)) { return }
    $settings = $doc.SelectSingleNode('//t:Settings', $ns)
    if (-not $settings) { throw "A tarefa $nome voltou sem bloco <Settings>; recuperacao nao reposta" }
    $fragmento = $doc.CreateDocumentFragment()
    $fragmento.InnerXml = $blocoXml
    [void]$settings.AppendChild($fragmento)
    Register-ScheduledTask -TaskName $nome -Xml $doc.OuterXml -Force -ErrorAction Stop | Out-Null
}

# O log da saida do backend: hangar-backend.log, ou o hangar-backend.N.log mais recente quando aquele
# estava preso por um processo que sobrou (`app.main --log`).
function Get-LogBackend {
    $pasta = Join-Path $env:LOCALAPPDATA 'hangar\logs\privado'
    $log = Get-ChildItem $pasta -Filter 'hangar-backend*.log' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if ($log) { return $log }
    [pscustomobject]@{ FullName = (Join-Path $pasta 'hangar-backend.log'); LastWriteTimeUtc = [datetime]::MinValue }
}

function Symlink-Funciona {
    # `mklink`, e NAO `New-Item -ItemType SymbolicLink`: no Windows PowerShell 5.1 o New-Item nao
    # pede o flag de criacao sem privilegio, entao falha ("requer privilegio de administrador")
    # mesmo com o Modo Desenvolvedor ligado — e o instalador dizia que o modo estava desligado.
    # O mklink e o os.symlink do Python (quem cria os atalhos de verdade) honram o modo.
    $t = Join-Path $env:TEMP ("hangar-symlink-" + [guid]::NewGuid().ToString('N'))
    try {
        & cmd /c mklink /D "$t" "$env:TEMP" 2>&1 | Out-Null
        return ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $t))
    } catch { return $false }
    # Directory.Delete e nao Remove-Item: no 5.1 o Remove-Item num symlink de pasta estoura
    # NullReferenceException (medido), e o Delete do .NET apaga so o link, nunca o alvo.
    finally { try { [IO.Directory]::Delete($t) } catch { } }
}

# Sem entrada interativa a resposta e NAO, alinhado ao install.sh: `irm | iex` chamado por outro
# processo nao pode instalar terceiro nem mexer no firewall por conta propria.
function Pergunte-Mesmo($texto) {
    # -App: a pessoa ja respondeu nas telas do assistente (o ask_senha do Linux: sim).
    if ($App) { Nota "$texto -> sim (assistente)"; return $true }
    if (-not $script:Interativo) { Nota "$texto -> nao (sem entrada interativa)"; return $false }
    $r = Read-Host "$texto [S/n]"
    return ($r -eq '' -or $r -match '^[SsYy]')
}
function Pergunte($texto) {         # padrao SIM sem perguntar; -Avancado pergunta
    if ($Sim -or $App) { return $true }
    if (-not $script:Interativo) { return (Pergunte-Mesmo $texto) }
    if (-not $Avancado) { Nota "$texto -> sim (padrao; -Avancado pergunta)"; return $true }
    return (Pergunte-Mesmo $texto)
}
function Ip-Lan {
    # IP de rede local desta maquina, ou '' se nao houver. A interface certa e a da ROTA PADRAO
    # (0.0.0.0/0): pegar -First 1 da lista crua do Get-NetIPAddress traz o vEthernet do Docker/WSL/
    # Hyper-V, que passa nos mesmos filtros e costuma vir antes da Wi-Fi real.
    $idxRota = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue |
               Sort-Object RouteMetric | Select-Object -First 1 -ExpandProperty InterfaceIndex
    $ip = $null
    if ($idxRota) {
        $ip = (Get-NetIPAddress -AddressFamily IPv4 -InterfaceIndex $idxRota -ErrorAction SilentlyContinue |
               Where-Object { $_.IPAddress -notmatch '^(127\.|169\.254\.)' } |
               Select-Object -First 1 -ExpandProperty IPAddress)
    }
    if ($ip) { return $ip } else { return '' }
}

# Login no Tailscale. Aqui em cima porque quem chama primeiro e o 1/8: instalar e logar sao a MESMA
# decisao ("uso fora de casa"), e separa-las deixava a pessoa parada de novo no passo 6.
# `tailscale up` e INTERATIVO (imprime um link, abre o navegador e bloqueia ate autenticar) - nao ha
# como automatizar, so esperar. Por isso e pergunta, e no -Sim nao roda (desatendido nao pode ficar
# parado esperando login). Teto de 5 min pra um login abandonado nao segurar o instalador pra sempre.
# NAO publica nada: quem grava CP_PUBLIC_URL e o passo 5d, que roda depois deste de qualquer jeito.
# Aqui em cima, como o Loga-Tailscale: o 1/8 ja rele o status depois do login.
# O `tailscale status --json` com prazo de 30 s (PowerShell novo e tailscaled lento passam de 5 s),
# num processo que o prazo mata inteiro. $null = sem resposta ou sem JSON; $script:tsStatusTimedOut diz qual.
function Read-TailscaleStatus {
    $script:tsStatusTimedOut = $false
    $r = Nativo-ComPrazo 30 tailscale @('status', '--json')
    if ($null -eq $r.Rc) { $script:tsStatusTimedOut = $true; return $null }
    try { return (($r.Stdout -join "`n") | ConvertFrom-Json) } catch { return $null }
}
function Loga-Tailscale {
    if ($Sim) {
        Nota 'Falta logar: rode `tailscale up` e depois este instalador de novo (o passo 5d grava o endereco sozinho).'
        return
    }
    # `Pergunte-Mesmo` e nao `Pergunte`: o login abre navegador e espera a pessoa - assumir "sim"
    # sem perguntar deixaria o instalador parado num passo que ninguem pediu.
    if (-not (Pergunte-Mesmo '  Entrar no Tailscale agora? (abre o navegador; espero ate 5 min)')) {
        Nota 'Depois: `tailscale up` e este instalador de novo - o passo 5d grava CP_PUBLIC_URL sozinho.'
        return
    }
    # A dica vem AQUI, com o navegador ja aberto na conta certa: o passo 5d so descobre que o
    # HTTPS esta desligado quando o `tailscale serve` falha, e ai a pessoa volta ao site de novo.
    Write-Host '  Aproveite o navegador aberto: em https://login.tailscale.com/admin/dns'
    Write-Host '    1. em "DNS", ligue o MagicDNS (se ainda estiver desligado);'
    Write-Host '    2. em "HTTPS Certificates", clique "Enable HTTPS" e confirme.'
    Nota 'Sem isso o passo 5d nao consegue publicar o backend pro celular (tailscale serve).'
    $script:tsLoginTried = $true
    # A saida e mostrada na hora em que chega, porque o link de login e o que a pessoa precisa ver
    # ANTES de o comando terminar. Processo e nao Start-Job: no prazo o taskkill /T leva o
    # tailscale.exe junto, e o Stop-Job o deixava vivo esperando o login.
    Mark-Item 'tailscale-conta' 'fazendo' 'conta Tailscale'
    $r = Invoke-NativeLines 300 tailscale @('up') { param($l) Nota "  $l"; Send-TailscaleLink $l } 'tailscale-conta'
    $logado = $false
    if ($null -eq $r.Rc) {
        Falta 'tailscale up nao concluiu em 5 min - termine o login e rode este instalador de novo'
    } else {
        # O fim do `tailscale up` nao prova o login: so o status relido com a conta conectada.
        $st = Read-TailscaleStatus
        $logado = [bool]($st -and $st.BackendState -eq 'Running' -and $st.Self -and $st.Self.DNSName)
        if (-not $logado) { Falta "tailscale up terminou (saida $($r.Rc)), mas a conta nao aparece conectada - rode 'tailscale up' e este instalador de novo" }
    }
    if ($logado) {
        Mark-Item 'tailscale-conta' 'ok' 'conta Tailscale'
    } else {
        Mark-Item 'tailscale-conta' 'pendente' 'conta Tailscale'
        # Lido no fim do 5d: a pendencia do 1/8 entra antes da contagem da etapa tailscale.
        $script:tsLoginPending = $true
        # No -App ninguem le o amarelo: vira pendencia com o botao "Entrar na Tailscale".
        if ($App) { Add-AppPending 'login do Tailscale' 'tailscale-login' }
    }
}

function Escrever-Lancador($caminho, $texto, [ValidateSet('cmd','sh','vbs')][string]$Tipo) {
    <#
      Escreve um lancador (.cmd/.sh/.vbs) no encoding que o INTERPRETADOR dele entende, e devolve
      $true se o arquivo mudou (pra quem chama dizer "criado" ou "ja atualizado").

      Todos estes arquivos carregam CAMINHO dentro — o do checkout, o do python, o do log em
      %LOCALAPPDATA% (que tem o nome do usuario). Todos eram gravados com `-Encoding ASCII`, e
      ASCII transforma qualquer acento em `?`: num "C:\Users\Joao\..." (com til) o lancador nasce
      apontando pra um caminho que nao existe, roda, e diz "o sistema nao pode encontrar o
      caminho". Falha silenciosa de instalador, que e a classe de bug que este trabalho persegue.

      Qual encoding serve NAO e opiniao — medido em 22/08/2026, cada arquivo executado de verdade
      com um caminho contendo "Joao" com til (console em codepage 850):

        .cmd (cmd.exe)      ASCII FALHOU | ANSI 1252 FALHOU | UTF-8 FALHOU | OEM 850 OK | UTF-8+chcp OK
        .vbs (wscript)      ASCII FALHOU | ANSI 1252 OK     | OEM FALHOU   | UTF-16LE c/ BOM OK
        .sh  (bash do Git)  ASCII FALHOU | ANSI 1252 OK     | UTF-8 sem BOM OK

      Escolhas: `.cmd` vai na codepage OEM do console (o `chcp 65001` tambem funciona, mas ele muda
      a codepage do console DE QUEM CHAMA — efeito colateral visivel num terminal interativo);
      `.vbs` vai em UTF-16LE com BOM, que o WSH detecta sozinho e nao depende da codepage ANSI da
      regiao; `.sh` vai em UTF-8 sem BOM, o padrao do bash (e um BOM antes do `#!` quebra o
      shebang, como o proprio install.ps1 ja documenta mais abaixo).

      Conteudo 100% ASCII sai byte a byte igual ao de antes nos tres casos.
    #>
    $enc = switch ($Tipo) {
        'cmd' { [System.Text.Encoding]::GetEncoding($script:launcherCodePage) }
        'vbs' { New-Object System.Text.UnicodeEncoding $false, $true }   # UTF-16LE + BOM
        'sh'  { New-Object System.Text.UTF8Encoding $false }
    }
    $bytes = $enc.GetBytes($texto)
    if (Test-Path $caminho) {
        $atual = [System.IO.File]::ReadAllBytes($caminho)
        if ($atual.Length -eq $bytes.Length -and -not (Compare-Object $atual $bytes)) { return $false }
    }
    $pai = Split-Path -Parent $caminho
    if ($pai) { New-Item -ItemType Directory -Force -Path $pai | Out-Null }
    [System.IO.File]::WriteAllBytes($caminho, $bytes)
    return $true
}

function Atualiza-Path {
    # winget grava o PATH no registro, mas o PowerShell JA ABERTO segue com o antigo -> o
    # programa recem-instalado "nao existe". Reler os dois escopos evita mandar fechar o terminal
    # no meio da instalacao, que e onde roteiro de Windows costuma perder o usuario.
    # Expandir e ACRESCENTAR, nunca substituir: PATH gravado como REG_SZ volta com %SYSTEMROOT%
    # cru, e um %VAR% literal dentro de $env:Path nao resolve nada - substituir o PATH por isso
    # some com o proprio powershell.exe.
    $registro = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
                [Environment]::GetEnvironmentVariable('Path', 'User')
    # O winget e um alias de app em WindowsApps; se o PATH de usuario perdeu essa pasta, o winget
    # instalado "nao existe" e a atualizacao para no primeiro passo.
    # Sem LOCALAPPDATA (servico, tarefa agendada) o Join-Path lancaria erro e derrubaria o PATH inteiro.
    $aliases = "$env:LOCALAPPDATA\Microsoft\WindowsApps"
    if ($env:LOCALAPPDATA -and (Test-Path $aliases)) { $registro += ';' + $aliases }
    $tudo = ($env:Path + ';' + [Environment]::ExpandEnvironmentVariables($registro)) -split ';' |
            Where-Object { $_ } | Select-Object -Unique
    $env:Path = $tudo -join ';'
}

# O host que esta rodando, sem depender do PATH. Sob pwsh 7 o $PSHOME e o do pwsh, sem
# powershell.exe: cai no caminho fixo do 5.1, que todo Windows tem.
$PowerShellExe = Join-Path $PSHOME 'powershell.exe'
if (-not (Test-Path $PowerShellExe)) { $PowerShellExe = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" }

function Grava-PathUsuario($valor) {
    # ExpandString mantem o tipo REG_EXPAND_SZ; [Environment]::SetEnvironmentVariable grava REG_SZ
    # e todo %VAR% do PATH vira texto morto. Set-ItemProperty nao avisa o Explorer, por isso o
    # WM_SETTINGCHANGE na mao - sem ele, terminal novo nasce com o PATH velho.
    Set-ItemProperty -Path 'HKCU:\Environment' -Name Path -Value $valor -Type ExpandString
    if (-not ('Hangar.Ambiente' -as [type])) {
        Add-Type -Namespace Hangar -Name Ambiente -MemberDefinition @'
[DllImport("user32.dll", SetLastError=true, CharSet=CharSet.Auto)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
    }
    $r = [UIntPtr]::Zero
    [Hangar.Ambiente]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$r) | Out-Null
}

function Nativo {
    <#
      Roda um programa NATIVO e devolve o exit code, engolindo a saida.

      Existe por causa de uma armadilha do PowerShell: com $ErrorActionPreference = 'Stop' (linha
      do topo), QUALQUER linha que o programa escreva no stderr vira erro TERMINANTE quando se usa
      `2>&1`. Nao e preciso o programa falhar - basta ele avisar. Medido: o psmux escreve
      "session still present after 5s" no stderr, e o instalador inteiro morria com
      NativeCommandError, apontando pra linha do ForEach-Object em vez de pro aviso.
      Vale igual pra winget, npm e uv: qualquer aviso deles derrubaria a instalacao no meio.

      Dentro daqui o preference volta pra 'Continue' so enquanto o programa roda, e o que decide
      sucesso e o $LASTEXITCODE - que e o contrato certo pra programa nativo.
    #>
    $anterior = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $args[0] @($args[1..($args.Count - 1)]) 2>&1 | Out-Null
        return $LASTEXITCODE
    } finally { $ErrorActionPreference = $anterior }
}

function Nativo-ComPrazo([int]$Prazo, [string]$Programa, [string[]]$Argumentos = @()) {
    <#
      Roda um programa NATIVO com teto de tempo. Devolve Rc (codigo de saida; $null = nao voltou
      no prazo, e a arvore dele foi morta) e Saida (stdout e stderr, por linha).

      Sem prazo, um `python --version` ou um `tmux` que nao volta segura o instalador ate o executor
      da atualizacao desistir dele inteiro. A leitura da saida tambem tem prazo: um neto que herda o
      cano (como o servidor que o `tmux new-session` pode deixar de pe) o mantem aberto depois que o
      programa sai. Process.Start, e nao Start-Process: o objeto deste guarda o processo desde a
      criacao, e o ExitCode de quem sai em milissegundos nao se perde.
    #>
    $p = Start-NativeProcess $Programa $Argumentos
    if ($p -is [string]) { return [pscustomobject]@{ Rc = -1; Saida = @($p); Stdout = @() } }
    $lerSaida = $p.StandardOutput.ReadToEndAsync()
    $lerErro = $p.StandardError.ReadToEndAsync()
    if ($p.WaitForExit($Prazo * 1000)) { $rc = $p.ExitCode }
    else {
        $rc = $null
        Nativo taskkill /PID $p.Id /T /F | Out-Null
    }
    $stdout = @(); $stderr = @()
    if ($lerSaida.Wait(2000)) { $stdout = @($lerSaida.Result -split '\r?\n' | Where-Object { $_ }) }
    if ($lerErro.Wait(2000)) { $stderr = @($lerErro.Result -split '\r?\n' | Where-Object { $_ }) }
    # Stdout separado: quem le JSON (tailscale status) nao pode tropecar num aviso do stderr.
    return [pscustomobject]@{ Rc = $rc; Saida = @($stdout + $stderr); Stdout = $stdout }
}

# O Process.Start com os dois canos, ou o texto do erro quando o programa nao existe ou nao abre.
function Start-NativeProcess([string]$Programa, [string[]]$Argumentos) {
    $exe = Get-Command $Programa -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $exe) { return "$Programa nao encontrado" }
    $linha = (@($Argumentos) | ForEach-Object {
        if ($_ -and $_ -notmatch '[\s"]') { $_ }
        else { '"' + (($_ -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"' }
    }) -join ' '
    $info = New-Object Diagnostics.ProcessStartInfo $exe.Source, $linha
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    try { return [Diagnostics.Process]::Start($info) }
    catch { return "$Programa nao abriu: $($_.Exception.Message)" }
}

function Invoke-NativeLines([int]$Prazo, [string]$Programa, [string[]]$Argumentos = @(), [scriptblock]$OnLine, [string]$AliveItem) {
    <#
      O Nativo-ComPrazo com a saida repassada na hora, linha a linha: o link do Tailscale e o andamento
      do winget aparecem enquanto o comando roda, nao so no fim. Mesmo prazo e mesmo taskkill /T.
      Sem $OnLine cada linha vai para a Nota. Com $AliveItem, no -App sai ##HANGAR-VIVO## a cada 15 s,
      para o app separar "demorando" de "parado". Devolve Rc ($null = estourou o prazo) e Saida.
    #>
    $p = Start-NativeProcess $Programa $Argumentos
    if ($p -is [string]) { return [pscustomobject]@{ Rc = -1; Saida = @($p) } }
    $leitores = @($p.StandardOutput, $p.StandardError)
    $pendentes = @($leitores[0].ReadLineAsync(), $leitores[1].ReadLineAsync())
    $saida = New-Object 'System.Collections.Generic.List[string]'
    $fim = (Get-Date).AddSeconds($Prazo)
    $rc = $null
    # Depois de o processo sair (ou de ser morto), um neto que herdou o cano o seguraria aberto: 2 s de folga.
    $drenarAte = $null
    while ($true) {
        $abertos = @()
        for ($i = 0; $i -lt 2; $i++) {
            $t = $pendentes[$i]
            if ($null -eq $t) { continue }
            if (-not $t.IsCompleted) { $abertos += $t; continue }
            $l = $null
            try { $l = $t.Result } catch { Nota "leitura da saida interrompida: $($_.Exception.InnerException.Message)" }
            if ($null -eq $l) { $pendentes[$i] = $null; continue }
            $saida.Add($l)
            # O winget redesenha o giro (- \ | /) com \r: cada quadro viraria uma linha.
            if ($l -notmatch '^\s*[-\\|/]?\s*$') {
                if ($OnLine) { & $OnLine $l } else { Nota "  $l" }
            }
            $pendentes[$i] = $leitores[$i].ReadLineAsync()
            $abertos += $pendentes[$i]
        }
        $agora = Get-Date
        if ($null -eq $drenarAte) {
            if ($p.HasExited) { $rc = $p.ExitCode; $drenarAte = $agora.AddSeconds(2) }
            elseif ($agora -ge $fim) {
                Nativo taskkill /PID $p.Id /T /F | Out-Null
                $drenarAte = $agora.AddSeconds(2)
            }
        }
        if ($abertos.Count -eq 0 -and $null -ne $drenarAte) { break }
        if ($null -ne $drenarAte -and $agora -ge $drenarAte) { break }
        Send-Alive $AliveItem
        if ($abertos.Count) { [void][Threading.Tasks.Task]::WaitAny([Threading.Tasks.Task[]]$abertos, 250) }
        else { [void]$p.WaitForExit(250) }
    }
    return [pscustomobject]@{ Rc = $rc; Saida = $saida.ToArray() }
}

# Um tmux que nao voltou no prazo nao volta no comando seguinte: a checagem segue sem ele, com aviso.
$script:tmuxTravou = $false
function Tmux-ComPrazo {
    if ($script:tmuxTravou) { return [pscustomobject]@{ Rc = $null; Saida = @() } }
    $r = Nativo-ComPrazo 30 tmux @($args)
    if ($null -eq $r.Rc) {
        $script:tmuxTravou = $true
        Mark-Item 'multiplexador' 'pendente' 'sessoes abrem e fecham'
        Falta "o multiplexador nao respondeu em 30s (tmux $($args -join ' ')); parei o comando e sigo sem testar sessao"
        Write-Host '##HANGAR-AVISO## o multiplexador nao respondeu em 30s na checagem final; abrir e apagar sessao pode falhar'
    }
    return $r
}

function Tem($cmd) { return [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }

function EhAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    return ([Security.Principal.WindowsPrincipal]$id).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-InstallRunLevel {
    $elevated = EhAdmin
    $existing = Get-ScheduledTask -TaskName 'hangar-backend' -ErrorAction SilentlyContinue
    if (-not $elevated -and $existing.Principal.RunLevel -eq 'Highest') {
        throw 'O Hangar foi instalado como administrador. Execute este instalador em um PowerShell como administrador ou atualize pelo app.'
    }
    if ($elevated) { return 'Highest' }
    return 'Limited'
}

function Set-ShortcutElevation([string]$shortcutPath, [bool]$elevated) {
    $bytes = [IO.File]::ReadAllBytes($shortcutPath)
    if ($bytes.Length -lt 76 -or [BitConverter]::ToUInt32($bytes, 0) -ne 0x4c) {
        throw "Atalho invalido: $shortcutPath"
    }
    # Flag RunAsUser do formato .lnk: preserva o destino, argumentos e demais opcoes.
    $bytes[0x15] = if ($elevated) { $bytes[0x15] -bor 0x20 } else { $bytes[0x15] -band 0xdf }
    [IO.File]::WriteAllBytes($shortcutPath, $bytes)
    $saved = [IO.File]::ReadAllBytes($shortcutPath)
    if ((($saved[0x15] -band 0x20) -ne 0) -ne $elevated) { throw "Elevacao do atalho nao foi salva: $shortcutPath" }
}

# Codigo de uma dependencia que nao instalou: sem rede, prazo estourado ($rc nulo) ou o do instalador.
function Get-DepsCode($rc, [string]$fallback) {
    if (-not (Test-Internet)) { return 'sem-internet' }
    if ($null -eq $rc) { return 'download-parado' }
    return $fallback
}

function Instale($rotulo, $cmd, $id, $porque) {
    if (Tem $cmd) { Ok $rotulo; Mark-Item $cmd 'ok' $rotulo; return $true }
    if ($SoChecar) { Falta "$rotulo - $porque"; Mark-Item $cmd 'fila' $rotulo; $script:pendencias += $rotulo; return $false }
    if ($Update) { Erro "$rotulo faltando (-Update nao instala dependencia)"; $script:pendencias += $rotulo; return $false }
    Write-Host "  .. instalando $rotulo ($id)"
    Mark-Item $cmd 'fazendo' $rotulo
    $r = Invoke-WingetInstall $id $cmd
    Atualiza-Path
    if (Tem $cmd) { Ok "$rotulo instalado"; Mark-Item $cmd 'ok' $rotulo; return $true }
    if ($null -eq $r.Rc) { Erro "$rotulo nao instalou: o winget passou de $($script:wingetPrazo / 60) min e foi parado" }
    else { Erro "$rotulo nao instalou (winget saiu $($r.Rc)) - procure o id com: winget search $cmd" }
    Mark-Item $cmd 'falhou' $rotulo
    # O codigo sai no portao do 1/8: sem rede, download parado ou o proprio winget.
    if (-not $script:depsError) { $script:depsError = Get-DepsCode $r.Rc 'winget-falhou' }
    $script:pendencias += $rotulo
    return $false
}

# winget com prazo e saida visivel: um MSI que abre UAC escondido ou uma rede parada seguravam o
# instalador sem nada na tela. A barra de progresso (blocos) nao vai para a tela nem para o log.
$script:wingetPrazo = 900
function Invoke-WingetInstall($id, $item) {
    $mostra = { param($l) if ($l -notmatch '[\u2580-\u259F]') { Nota "  $l" } }
    return Invoke-NativeLines $script:wingetPrazo winget @('install', '--id', $id, '--exact', '--silent',
        '--accept-package-agreements', '--accept-source-agreements') $mostra $item
}

function Instale-ClaudeCode($porque) {
    # NAO vai por winget. O pacote 'Anthropic.ClaudeCode' de la depende de alguem atualizar o
    # manifesto da comunidade, e fica pra tras das versoes que a Anthropic publica - o usuario
    # instalava e ja nascia velho. O instalador oficial baixa do canal de releases deles, confere
    # o SHA256 do binario e chama `claude.exe install`.
    # Conferido em 06/08/2026: claude.ai/install.ps1 redireciona pra
    # downloads.claude.ai/claude-code-releases/bootstrap.ps1.
    # O PATH ele NAO resolve - medido em 21/08/2026 num Windows 11 limpo (Claude Code 2.1.238): o
    # binario cai em ~\.local\bin\claude.exe e o proprio instalador avisa "is not in your PATH",
    # mandando editar nas Propriedades do Sistema. Sem ninguem fazer isso o `Tem 'claude'` abaixo
    # falhava e a instalacao inteira parava no passo 1 com "feche e abra o terminal", que nao
    # resolveria nada. Quem poe no PATH do usuario e este script (mesmo diretorio que o 7b ja usa
    # pro hangar-send).
    $rotulo = 'Claude Code'
    if (Tem 'claude') { Ok $rotulo; Mark-Item 'claude' 'ok' $rotulo; return $true }
    if ($SoChecar) { Falta "$rotulo - $porque"; Mark-Item 'claude' 'fila' $rotulo; $script:pendencias += $rotulo; return $false }
    if ($Update)   { Erro "$rotulo faltando (-Update nao instala dependencia)"; $script:pendencias += $rotulo; return $false }

    Write-Host '  .. instalando Claude Code (instalador oficial da Anthropic)'
    Mark-Item 'claude' 'fazendo' $rotulo
    # Em processo FILHO, nao com `iex` aqui dentro: o bootstrap da Anthropic chama `exit 1` nos
    # caminhos de erro dele (Windows 32 bits, download falho, checksum errado). Avaliado no mesmo
    # processo, esse `exit` mataria o install.ps1 inteiro no meio, sem explicacao pro usuario.
    # Com `Nativo` o exit code volta como numero e a decisao continua aqui.
    # Com prazo e a saida na tela: antes ia toda para o Out-Null e um download parado nao dizia nada.
    $r = Invoke-NativeLines 600 $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command',
        'irm https://claude.ai/install.ps1 | iex') $null 'claude'
    $rc = $r.Rc
    if ($rc -ne 0) {
        if ($null -eq $rc) { Erro 'Claude Code nao instalou: o instalador oficial passou de 10 min e foi parado' }
        else { Erro "Claude Code nao instalou (exit $rc)" }
        Nota 'manual: irm https://claude.ai/install.ps1 | iex'
        Mark-Item 'claude' 'falhou' $rotulo
        if (-not $script:depsError) { $script:depsError = Get-DepsCode $rc 'agente-nao-instalou' }
        $script:pendencias += $rotulo
        return $false
    }
    $binClaude = Join-Path $HOME '.local\bin'
    if (Test-Path (Join-Path $binClaude 'claude.exe')) {
        $pathUsuario = [Environment]::GetEnvironmentVariable('Path', 'User')
        if ($pathUsuario -notlike "*$binClaude*") {
            Grava-PathUsuario "$pathUsuario;$binClaude"
            Nota "$binClaude adicionado ao PATH do usuario (o instalador da Anthropic nao faz isso)"
        }
    }
    Atualiza-Path
    if (Tem 'claude') { Ok "$rotulo instalado"; Mark-Item 'claude' 'ok' $rotulo; return $true }
    Erro "Claude Code instalou mas o comando nao aparece (esperado em $binClaude\claude.exe)"
    Nota 'feche e abra o terminal, e rode o install de novo'
    Mark-Item 'claude' 'falhou' $rotulo
    if (-not $script:depsError) { $script:depsError = if (Test-Internet) { 'agente-nao-instalou' } else { 'sem-internet' } }
    $script:pendencias += $rotulo
    return $false
}

# Antes do 0/8: uma parada ali tambem precisa dizer em que etapa foi (o PASSO falhou do finally).
Mark-Step 'preparar' 'fazendo'
Atualiza-Path
if (-not (Tem 'winget')) {
    Pare 'winget nao encontrado. Instale o "App Installer" pela Microsoft Store e rode de novo.' @() 'sem-winget'
}

if (-not $Update) {
    Write-Host ''
    Write-Host '  +--------------------------------------------------+'
    Write-Host '  |  hangar - instalacao                             |'
    Write-Host '  |  cada etapa prova o que fez antes da proxima;    |'
    Write-Host '  |  se algo falhar, eu paro ali e digo o conserto   |'
    Write-Host '  +--------------------------------------------------+'
}

# As funcoes do .env vem ANTES do passo 0 porque o token e gravado la: no PowerShell uma funcao so
# existe depois que a linha que a define executou.
# No pacote (e depois da migracao) o .env mora em ~\.hangar\config (o do checkout fica como copia
# velha): gravar no antigo criaria um token que o novo esconde.
$envFile = if ($pacote -or (Test-Path -LiteralPath "$HOME\.hangar\config\.env")) { "$HOME\.hangar\config\.env" } else { "$raiz\backend\.env" }
function Porta-Do-Env {
    param([string]$Chave, [int]$Default)
    if (Test-Path $envFile) {
        $l = Select-String -Path $envFile -Pattern "^$Chave=(\d+)" -ErrorAction SilentlyContinue |
             Select-Object -First 1
        if ($l) { return [int]$l.Matches[0].Groups[1].Value }
    }
    return $Default
}
function Set-EnvKey {
    param([Parameter(Mandatory)][string]$Chave, [Parameter(Mandatory)][string]$Valor)
    # SUBSTITUI em vez de acrescentar: o `Add-Content` de antes repetia a chave a cada re-execucao, e
    # `Porta-Do-Env` le a PRIMEIRA ocorrencia — um CP_PORT duplicado faria o instalador mirar a porta
    # errada e "parar o servico" sem parar nada. De graca, conserta tambem o arquivo sem quebra de
    # linha no fim, onde o Add-Content grudava a chave nova na ultima linha.
    #
    # WriteAllText com UTF8Encoding($false), e NUNCA `Set-Content -Encoding UTF8`: no PS 5.1 aquele
    # poe BOM (install.ps1:486-490), e o .env e lido pelo pydantic-settings com encoding 'utf8', nao
    # 'utf-8-sig'. O U+FEFF nao e espaco pro regex do python-dotenv, entao a PRIMEIRA chave do arquivo
    # vira "﻿CP_AUTH_TOKEN" e simplesmente some: o token cai pro default 'change-me' e o QR passa
    # a entregar `?token=change-me`. Hoje o arquivo nasce por Add-Content sem -Encoding (ASCII, sem
    # BOM), entao usar Set-Content aqui seria REGRESSAO.
    #
    # -Encoding UTF8 na LEITURA tambem, e pelo motivo espelhado: SEM ele, o Get-Content do PS 5.1
    # sem BOM no arquivo decodifica pela codepage ANSI do sistema (cp1252) - e como esta funcao
    # REESCREVE o arquivo INTEIRO a cada chamada, todo valor acentuado ja gravado (o token
    # memoravel pedido no passo 3/8) ia sendo corrompido de novo a cada execucao do instalador
    # (achado CRITICO da revisao final: "cafezinho" virava lixo de bytes na 2a rodada, e o celular
    # passava a levar 401 sem nada explicar por que).
    $linha = "$Chave=$Valor"
    $linhas = @()
    if (Test-Path $envFile) { $linhas = @(Get-Content -Path $envFile -Encoding UTF8) }
    $achou = $false
    # NUNCA `$novo = foreach (...) {...}`: com $linhas vazio (.env novo, instalacao do zero) o loop
    # roda zero vezes e o foreach-como-expressao vira $null, nao array vazio — dai `@($novo) + $linha`
    # vira [$null, $linha] e sobra uma linha em branco no topo do arquivo pra sempre (nenhuma chamada
    # posterior remove linha vazia, so linha que casa com alguma chave).
    $novo = @()
    foreach ($l in $linhas) {
        if ($l -match "^\s*$([regex]::Escape($Chave))=") {
            if (-not $achou) { $achou = $true; $novo += $linha }   # a 1a vira a boa, as outras somem
        } else { $novo += $l }
    }
    if (-not $achou) { $novo += $linha }
    New-Item -ItemType Directory -Force -Path (Split-Path $envFile) | Out-Null
    [System.IO.File]::WriteAllText($envFile, (($novo -join "`r`n") + "`r`n"),
                                   (New-Object System.Text.UTF8Encoding $false))
}
function Remove-EnvKey {
    param([Parameter(Mandatory)][string]$Chave)
    if (-not (Test-Path $envFile)) { return }
    $linhas = @(Get-Content -Path $envFile -Encoding UTF8)   # UTF8 na leitura pelo motivo do Set-EnvKey
    $novo = @($linhas | Where-Object { $_ -notmatch "^\s*$([regex]::Escape($Chave))=" })
    if ($novo.Count -eq $linhas.Count) { return }            # nada a fazer: nao reescreve o arquivo a toa
    [System.IO.File]::WriteAllText($envFile, (($novo -join "`r`n") + "`r`n"),
                                   (New-Object System.Text.UTF8Encoding $false))
}
$temToken = (Test-Path $envFile) -and (Select-String -Path $envFile -Pattern '^CP_AUTH_TOKEN=' -Quiet)
function Token-Aleatorio {
    # RNGCryptoServiceProvider, nao RandomNumberGenerator::Fill: o segundo e .NET Core e nao
    # existe no PowerShell 5.1 que vem no Windows.
    $bytes = New-Object byte[] 24
    (New-Object System.Security.Cryptography.RNGCryptoServiceProvider).GetBytes($bytes)
    return (-join ($bytes | ForEach-Object { $_.ToString('x2') }))
}
# O backend le o .env pelo python-dotenv, que corta o valor em " #", expande "${VAR}" e tira
# aspas: sem aspas no .env, a senha com esses caracteres nao chega inteira e o celular nunca entra.
# Sem espaco: o login do celular e do desktop recusa token com espaco, digitado ou pelo QR.
$tokenForbiddenText = 'so vale ASCII sem acento; nao vale # $ '' " \ nem espaco'
function Test-ForbiddenToken($token) { return ($token -match '[^\x20-\x7E]|[#$''"\\ ]') }

function Token-Do-Env {
    # -Encoding UTF8 pelo mesmo motivo do Set-EnvKey: sem ele o Get-Content do PS 5.1 decodifica
    # arquivo sem BOM pela codepage ANSI, e um token acentuado ("cafezinho" com acento) voltaria
    # corrompido — o resumo do fim mostraria uma credencial que nao e a que esta no arquivo.
    if (-not (Test-Path $envFile)) { return $null }
    foreach ($l in @(Get-Content -Path $envFile -Encoding UTF8)) {
        if ($l -match '^\s*CP_AUTH_TOKEN=(.*)$') { return $Matches[1].Trim() }
    }
    return $null
}

# -- 0/8 Antes de comecar ----------------------------------------------------
# As duas unicas perguntas da instalacao ficam AQUI, juntas: token e "vai usar fora de casa?".
# Depois daqui o instalador vai ate o fim sozinho.
if (-not $SoChecar) {
    try { $script:installRunLevel = Get-InstallRunLevel }
    catch { Pare $_.Exception.Message @('A instalacao e a atualizacao precisam usar o mesmo nivel de permissao.') 'precisa-administrador' }
    # A recuperacao automatica nao pode relancar processos enquanto suas dependencias mudam.
    # Guarda o bloco <RestartOnFailure> pra repor no finally do fim (Restaurar-Recuperacao).
    foreach ($taskName in @('hangar-backend', 'hangar-frontend')) {
        $existingTask = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        if ($existingTask -and $existingTask.Settings.RestartCount -gt 0) {
            $pausedRecovery[$taskName] = Suspender-Recuperacao $taskName
        }
    }
    if ($script:installRunLevel -eq 'Highest') {
        Nota 'Instalacao como administrador: backend, atualizacao e atalhos do app usarao elevacao.'
        Nota 'Se o Hangar ja estiver aberto, feche e reabra pelo atalho ao terminar para aplicar a elevacao.'
    }
}
# Abaixo do build 22523 o conhost do sistema impede o Claude de ligar o mouse no psmux e a roda nao
# rola (psmux/psmux#597); scripts\install-psmux-conpty.ps1 instala o psmux com console proprio.
$script:psmuxDir = Join-Path $HOME '.hangar\psmux'
# Processo do psmux fora da nossa pasta. Path nulo (acesso negado) conta como antigo; tmux.exe so
# conta com psmux.exe ao lado, para nao pegar o tmux de MSYS2/Cygwin.
function Psmux-Antigos {
    @(Get-Process -Name psmux, tmux, pmux -ErrorAction SilentlyContinue | Where-Object {
        if (-not $_.Path) { return $true }
        if ($_.Path.StartsWith("$script:psmuxDir\", [StringComparison]::OrdinalIgnoreCase)) { return $false }
        $_.Name -ne 'tmux' -or (Test-Path (Join-Path (Split-Path -Parent $_.Path) 'psmux.exe'))
    })
}
# $true quando nao sobrou processo antigo.
function Psmux-Encerrar-Antigos {
    $comPath = Psmux-Antigos | Where-Object { $_.Path } | Select-Object -First 1
    # Com prazo: o psmux ja travou em comando simples, e aqui ainda nao saiu marca de etapa nenhuma.
    if ($comPath) { Nativo-ComPrazo 30 $comPath.Path @('kill-server') | Out-Null }
    $limite = (Get-Date).AddSeconds(10)
    while ((Psmux-Antigos) -and (Get-Date) -lt $limite) { Start-Sleep -Milliseconds 300 }
    Psmux-Antigos | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
    return -not (Psmux-Antigos)
}
function Psmux-Precisa {
    $build = [int](Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuildNumber
    if ($build -ge 22523 -or "$env:PROCESSOR_ARCHITEW6432$env:PROCESSOR_ARCHITECTURE" -notmatch 'AMD64') { return 'nao-precisa' }
    $antigos = Psmux-Antigos
    if (-not $antigos) { return 'fazer' }
    $comPath = $antigos | Where-Object { $_.Path } | Select-Object -First 1
    $script:psmuxSessoes = '?'
    if ($comPath) {
        $rLs = Nativo-ComPrazo 30 $comPath.Path @('ls')
        $linhas = @($rLs.Stdout | Where-Object { $_ }); $rc = $rLs.Rc
        # rc != 0 e "sem servidor" ou falha (ou nao respondeu em 30 s): na duvida pergunta, nunca fecha sessao calado.
        if ($rc -eq 0 -and $linhas.Count -eq 0) { return 'fazer' }
        if ($rc -eq 0) { $script:psmuxSessoes = $linhas.Count }
    }
    return 'perguntar'
}

# Acesso de fora de casa: 'connect' (padrao, ligado no app), 'tailscale' ou 'wifi'. skipTailscale vale
# o -Tailscale nao: nem o Tailscale ja instalado e usado.
$script:querTailscale = $false
$script:accessChoice = 'connect'
$script:skipTailscale = ($Tailscale -eq 'nao')
if (-not $SoChecar -and -not $Update) {
Titulo '0/8 Antes de comecar'
Write-Host '  No maximo duas perguntas agora (tres no Windows 10 com sessoes abertas), e depois o instalador segue sozinho ate o fim.'
Write-Host '  (Se escolher o Tailscale para usar fora de casa, logo em seguida ele abre o navegador'
Write-Host '   uma vez, para voce entrar na conta dele. Fora isso, nada mais e perguntado.)'
Write-Host '  Se pedir permissao de administrador (UAC) e so pra uma coisa pontual, e o instalador continua.'

# O BLOCO INTEIRO do token fora do transcript: o Start-Transcript captura Read-Host e Write-Host,
# entao tanto o que a pessoa digita quanto o aleatorio impresso no ramo nao-interativo cairiam
# em texto puro no install.log.
Pausa-Log
if ($temToken) {
    Ok "$envFile ja tem CP_AUTH_TOKEN (mantido)"
    if ((Token-Do-Env) -match '\S\s+\S') { Falta "a senha do celular tem espaco e nao entra pelo celular: troque CP_AUTH_TOKEN em $envFile" }
} elseif ($App) {
    # Mesmo piso da pergunta do terminal; vazio = o app pediu a senha gerada.
    if (-not $tokenDoApp) {
        $tokenDoApp = Token-Aleatorio
        Ok "senha aleatoria gerada (o app a le de $envFile)"
    } elseif ($tokenDoApp.Length -lt 8 -or $tokenDoApp -eq 'change-me' -or $tokenDoApp -match '[\r\n]') {
        Pare 'a senha do celular veio do app invalida (minimo 8 caracteres, sem quebra de linha)' @()
    } elseif (Test-ForbiddenToken $tokenDoApp) {
        Pare "a senha do celular veio do app com caractere recusado: $tokenForbiddenText" @()
    } else {
        Ok 'senha do celular escolhida no app'
    }
    Set-EnvKey -Chave 'CP_AUTH_TOKEN' -Valor $tokenDoApp
} elseif ($Sim) {
    Set-EnvKey -Chave 'CP_AUTH_TOKEN' -Valor (Token-Aleatorio)
    Ok 'CP_AUTH_TOKEN aleatorio gerado (modo -Sim nao pergunta)'
} elseif (-not $script:Interativo) {
    # Sem stdin interativo nao da pra perguntar, e o silencio aqui era o pior dos mundos: token
    # sorteado, gravado, e a pessoa terminando a instalacao sem saber qual e. Gera e MOSTRA — aqui
    # e de novo no resumo do fim, que e onde quem rolou a tela vai olhar.
    $novoToken = Token-Aleatorio
    Set-EnvKey -Chave 'CP_AUTH_TOKEN' -Valor $novoToken
    Falta 'entrada nao-interativa (o stdin vem de um pipe): nao da pra perguntar o token'
    Nota 'gerei um aleatorio. ANOTE — ele aparece de novo no fim, e e o que voce digita no celular:'
    Write-Host ""
    Write-Host "      $novoToken" -ForegroundColor Yellow
    Write-Host ""
    Nota 'pra escolher um token que voce lembre, rode o instalador num terminal aberto por voce.'
} else {
    Write-Host '  Voce vai DIGITAR este token no celular, entao escolha algo que lembre.'
    Write-Host '  Enter em branco = gera um aleatorio de 48 caracteres (seguro, chato de digitar).'
    Nota 'No Tailscale a rede ja e fechada e o token e a segunda tranca. No Wi-Fi de casa ele'
    Nota 'e a UNICA: quem estiver na rede e acertar a senha roda comando como voce. Nada de "1234".'
    while ($true) {
        $token = Read-Host '  Token'
        if (-not $token) { $token = Token-Aleatorio; Ok 'aleatorio gerado'; break }
        # O backend recusa subir fora do loopback com 'change-me'; o piso de 8 e daqui, pra
        # senha curta nao passar batido so porque o backend so barra aquele valor literal.
        if ($token.Length -lt 8) { Erro 'curto demais - no minimo 8 caracteres'; continue }
        if ($token -eq 'change-me') { Erro 'esse valor o backend recusa de proposito'; continue }
        if (Test-ForbiddenToken $token) { Erro $tokenForbiddenText; continue }
        break
    }
    Set-EnvKey -Chave 'CP_AUTH_TOKEN' -Valor $token
    Ok "CP_AUTH_TOKEN gravado em $envFile"
}
# Prova, não ausência de erro: o passo inteiro vale zero se o token não estiver de fato no arquivo.
if (-not (Token-Do-Env)) { Pare "o token nao foi gravado em $envFile - sem ele o celular nao entra" @() }
if ($script:temLog) { Add-Content -Path $logInstall -Value '  ok  CP_AUTH_TOKEN definido (valor omitido do log de proposito)' }
Retoma-Log
Nota 'E esse token que voce digita no celular na primeira conexao.'

# Sem nome a maquina nao conversa com as outras (recado de volta sai sem endereco). Nome que ja
# existe fica: troca-lo pela tela avisa as outras maquinas, troca-lo aqui nao avisaria.
if (-not $SoChecar -and -not (Select-String -Path $envFile -Pattern '^CP_SERVER_ID=.' -Quiet)) {
    $nomeMaquina = ($env:COMPUTERNAME.ToLower() -replace '[^a-z0-9_-]', '-').TrimStart('-_')
    if ($nomeMaquina.Length -gt 32) { $nomeMaquina = $nomeMaquina.Substring(0, 32) }
    if ($nomeMaquina) {
        Set-EnvKey -Chave 'CP_SERVER_ID' -Valor $nomeMaquina
        Ok "nome desta maquina para as outras: $nomeMaquina"
    } else {
        Falta 'nome desta maquina nao definido: o nome do computador nao serve; defina na tela Maquinas'
    }
}

# Segunda e ultima pergunta. A resposta decide se o Tailscale entra na lista do 1/8 - instalar
# terceiro no meio do passo 6 era o que fazia a instalacao parar de novo quase no fim.
# O Connect nao instala nada aqui: ele e ligado no app, com o servidor de pe.
if ($Tailscale -eq 'nao') { Nota 'Tailscale: nao usar (-Tailscale nao), mesmo se ja estiver instalado' }
elseif ($Tailscale -eq 'sim') { $script:querTailscale = $true; $script:accessChoice = 'tailscale'; Ok 'Tailscale: usar fora de casa (-Tailscale sim)' }
elseif ($script:Interativo) {
    Write-Host '  Como o celular vai falar com este PC fora do Wi-Fi de casa?'
    Write-Host '    [1] Hangar Connect - nada a instalar agora; voce liga no app depois de instalar.'
    Write-Host '    [2] Tailscale      - rede privada entre PC e celular; instala o Tailscale nos dois.'
    Write-Host '    [3] So no Wi-Fi    - o celular entra so quando estiver na mesma rede do PC.'
    # Quem ja usa o Tailscale segue nele com Enter; para os outros o padrao e o Connect.
    $padraoAcesso = '1'
    if (Tem 'tailscale') { $padraoAcesso = '2'; Nota 'O Tailscale ja esta instalado: Enter continua usando ele.' }
    while ($true) {
        $r = Read-Host "  1, 2 ou 3 (Enter = $padraoAcesso)"
        if (-not $r) { $r = $padraoAcesso }
        if (@('1', '2', '3') -contains $r.Trim()) { break }
        Erro 'responda 1, 2 ou 3'
    }
    switch ($r.Trim()) {
        '1' { $script:accessChoice = 'connect'; $script:skipTailscale = $true; Ok 'fora de casa: Hangar Connect (ligar no app ao terminar)' }
        '2' { $script:accessChoice = 'tailscale'; $script:querTailscale = $true; Ok 'fora de casa: Tailscale' }
        '3' { $script:accessChoice = 'wifi'; $script:skipTailscale = $true; Ok 'so no Wi-Fi de casa' }
    }
}
elseif (Tem 'tailscale') { $script:querTailscale = $true; $script:accessChoice = 'tailscale'; Ok 'Tailscale ja instalado - vai ser usado' }
else { Nota 'fora de casa: o Hangar Connect se liga no app, depois de instalar (sem entrada interativa, nada foi perguntado)' }

$script:psmuxConsole = Psmux-Precisa
if ($script:psmuxConsole -eq 'perguntar') {
    Write-Host '  Neste Windows a roda do mouse nao rola dentro do Claude. O conserto reinicia o psmux.'
    Nota "Fecha as sessoes de terminal abertas (agora: $script:psmuxSessoes); a conversa de cada uma continua no app (claude --resume)."
    # -App: reiniciar o psmux fecha as sessoes abertas; so com -ConsertarRoda, que o app manda
    # depois de a pessoa confirmar que pode fechar as sessoes.
    $script:psmuxConsole = if ($App) { if ($ConsertarRoda) { 'fazer' } else { 'pular' } } elseif (Pergunte-Mesmo '  Consertar a roda do mouse agora?') { 'fazer' } else { 'pular' }
}
}
# Fora da guarda: no -Update nao ha pergunta, mas quem ja tem Tailscale continua publicando nele.
if ($Update -and $Tailscale -ne 'nao' -and (Tem 'tailscale')) { $script:querTailscale = $true }

# -- 1/8 Dependencias obrigatorias -------------------------------------------
Mark-Step 'preparar' 'fazendo'
Titulo '1/8 Dependencias'
Instale 'psmux (multiplexador)' 'psmux'  'marlocarlo.psmux'     'sem ele nao existe sessao' | Out-Null
$achados = @($todosAgentes | Where-Object { Tem (Programa-Agente $_) })
# So o -Avancado pergunta: o guiado tem duas perguntas e decide o resto pelo que ja esta no disco.
if (-not $Agentes -and $Avancado -and $script:Interativo -and -not $Update -and -not $SoChecar) {
    $padrao = if ($achados.Count) { $achados -join ',' } else { 'claude' }
    Write-Host "  Quais agentes de codigo voce vai usar? ($($todosAgentes -join ', '); separe por virgula)"
    while ($true) {
        $r = Read-Host "  Agentes [$padrao]"
        if (-not $r) { $r = $padrao }
        $listaAgentes = Lista-Agentes $r
        if ($listaAgentes) { break }
        Erro "nao conheco algum desses - use: $($todosAgentes -join ', ')"
    }
}
# Escolhidos que faltam e nao sao o Claude: o comando oficial deles roda no 2/8, com o backend
# pronto, pela mesma tabela do painel de Harnesses (harness_setup::commands).
$script:agentesNovos = @()
if ($listaAgentes.Count) {
    foreach ($a in $listaAgentes) {
        if ($a -eq 'claude') { Instale-ClaudeCode 'agente escolhido' | Out-Null }
        elseif (Tem (Programa-Agente $a)) { Ok $nomesAgentes[$a]; Mark-Item $a 'ok' $nomesAgentes[$a] }
        elseif ($SoChecar -or $Update) { Falta "$($nomesAgentes[$a]) - agente escolhido"; Mark-Item $a 'fila' $nomesAgentes[$a]; $script:pendencias += $nomesAgentes[$a] }
        else { $script:agentesNovos += $a; Mark-Item $a 'fila' $nomesAgentes[$a]; Nota "$($nomesAgentes[$a]): instalado no passo 2/8" }
    }
} elseif ($achados.Count) {
    foreach ($a in $achados) { Ok $nomesAgentes[$a]; Mark-Item $a 'ok' $nomesAgentes[$a] }
    if (-not (Tem 'claude')) { Nota 'Claude Code nao e obrigatorio; para instalar: install.ps1 -Agentes claude' }
} else {
    Instale-ClaudeCode 'nenhum agente de codigo encontrado; o Claude Code e o padrao' | Out-Null
}
# No pacote a tela vem pronta; o Node segue servindo a statusline do Claude e ao hangar-preview.
$praQueNode = if ($pacote) { 'statusline do Claude e hangar-preview' } else { 'o frontend e Svelte' }
Instale 'Node LTS (minimo 20)'  'node'   'OpenJS.NodeJS.LTS'    $praQueNode                 | Out-Null

# O backend chama o multiplexador por `tmux`. O psmux publica esse alias; se um dia parar,
# isso vira erro claro AQUI em vez de "falha ao criar sessao" dentro do app.
if ((Tem 'psmux') -and -not (Tem 'tmux')) {
    Erro 'psmux instalado mas sem o alias `tmux` - o backend chama por esse nome'
    $pendencias += 'alias tmux'
}

# Git e OPCIONAL: sem ele o app roda, so perde o chip de branch e a aba de git.
if (-not (Tem 'git')) {
    Falta 'git ausente - o painel de git e o chip de branch ficam vazios (o resto funciona)'
    Mark-Item 'git' 'pendente' 'git'
    # NAO usa `Instale`, como o ripgrep abaixo: a pendencia dele aborta a instalacao inteira.
    if (-not $SoChecar -and -not $Update -and (Pergunte '      Instalar o Git agora?')) {
        Write-Host '  .. instalando Git (Git.Git)'
        Mark-Item 'git' 'fazendo' 'git'
        $rGit = Invoke-WingetInstall 'Git.Git' 'git'
        Atualiza-Path
        if (Tem 'git') { Ok 'Git instalado'; Mark-Item 'git' 'ok' 'git' }
        else {
            if ($null -eq $rGit.Rc) { Erro "Git nao instalou: o winget passou de $($script:wingetPrazo / 60) min e foi parado" }
            else { Erro "Git nao instalou (winget saiu $($rGit.Rc)) - o resto da instalacao segue; depois: winget install Git.Git" }
            Mark-Item 'git' 'pendente' 'git'
        }
    }
} else { Ok 'git'; Mark-Item 'git' 'ok' 'git' }

# ripgrep tambem e OPCIONAL, e o preco de nao ter e ESPECIFICO: quem chama o `rg` e a busca por
# conteudo entre sessoes (a lupa; backend/app/search.py), e sem o binario ela devolve lista VAZIA -
# a tela diz "nenhum resultado" pra uma busca que nunca rodou. No Linux o ripgrep costuma ja estar
# ai; no Windows nao vem com o sistema, e foi assim que a busca ficou muda nesta VM. O backend
# agora tambem registra o aviso no log, mas quem resolve de verdade e instalar.
# NAO usa `Instale`: aquele empurra pra $pendencias e a linha seguinte aborta a instalacao inteira -
# desproporcional pra uma ferramenta que so a lupa usa.
if (-not (Tem 'rg')) {
    Falta 'ripgrep ausente - a busca por conteudo entre sessoes (a lupa) volta sempre vazia'
    Mark-Item 'rg' 'pendente' 'ripgrep'
    # -Update nao pergunta e nao instala nada de terceiro: com $Sim ligado o Pergunte devolve
    # verdadeiro sozinho e o winget rodaria numa atualizacao desassistida.
    if (-not $SoChecar -and -not $Update -and (Pergunte '      Instalar o ripgrep agora?')) {
        Write-Host '  .. instalando ripgrep (BurntSushi.ripgrep.MSVC)'
        $rRg = Invoke-WingetInstall 'BurntSushi.ripgrep.MSVC' 'rg'
        if ($null -eq $rRg.Rc) { Nota "o winget passou de $($script:wingetPrazo / 60) min e foi parado" }
        Atualiza-Path
        if (Tem 'rg') { Ok 'ripgrep instalado'; Mark-Item 'rg' 'ok' 'ripgrep' }
        else { Erro 'ripgrep nao instalou - so a lupa fica vazia; o resto do app funciona' }
    }
} else { Ok 'ripgrep'; Mark-Item 'rg' 'ok' 'ripgrep' }

# Symlink sem admin: as contas (~\.claude-<nome>) sao pastas reais cheias de atalhos pro ~\.claude,
# e quem os cria e o BACKEND, como usuario. No Windows isso exige o Modo Desenvolvedor, e a pessoa
# so descobria ao criar a primeira conta, por um erro de tres linhas. Confere aqui e resolve aqui.
if (Symlink-Funciona) { Ok 'symlink sem admin (Modo Desenvolvedor)'; Mark-Item 'modo-desenvolvedor' 'ok' 'Modo Desenvolvedor' }
elseif ($SoChecar -or $Update) {
    Falta 'symlink sem admin nao funciona - ligue o Modo Desenvolvedor (Configuracoes > Sistema > Para desenvolvedores) ou criar conta falha'
    Mark-Item 'modo-desenvolvedor' 'fila' 'Modo Desenvolvedor'
    if ($SoChecar) { $pendencias += 'modo desenvolvedor' }
} else {
    Falta 'criar symlink sem admin nao funciona - criar conta no app vai falhar'
    $regDev = 'reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1 /f'
    $ligou = $false
    if (Pergunte-Mesmo '  Ligar o Modo Desenvolvedor agora por mim? (pede a senha de admin uma vez)') {
        $ligou = (Eleva-E-Roda 'ligar o Modo Desenvolvedor' $regDev) -and (Symlink-Funciona)
    }
    # No -App quem abre as Configuracoes e o botao da tela do assistente.
    if (-not $ligou -and -not $App) {
        # Abre a tela certa e espera: sem isso a pessoa fechava o terminal e nunca voltava.
        Nota 'Abrindo Configuracoes > Sistema > Para desenvolvedores. Ligue "Modo de desenvolvedor" e confirme.'
        try { Start-Process 'ms-settings:developers' | Out-Null } catch { }
        $ligou = Espere-Ate 'ligado o Modo de desenvolvedor' { Symlink-Funciona }
    }
    if ($ligou) { Ok 'Modo Desenvolvedor ligado - symlink funciona'; Mark-Item 'modo-desenvolvedor' 'ok' 'Modo Desenvolvedor' }
    else { $script:faltaDevMode = $true; Mark-Item 'modo-desenvolvedor' 'pendente' 'Modo Desenvolvedor' }   # so criar conta depende disso; nao trava o resto
}

# Permissao de scripts: o 5/8 a libera para o usuario; so a regra imposta pela TI barra.
if ($App) {
    $politicaAtual = [string](& $PowerShellExe -NoProfile -Command 'Get-ExecutionPolicy' 2>$null)
    $script:policyLocked = Policy-Locked
    # Item vermelho sempre com a pendencia: sem ela a FIM sairia ok com o perfil barrado.
    if ($script:policyLocked) {
        Mark-Item 'politica-scripts' 'falhou' 'permissao de scripts (travada pela TI)'
        Add-AppPending 'permissao de scripts' 'politica-travada'
    }
    elseif ($politicaAtual -eq 'Restricted') { Mark-Item 'politica-scripts' 'fila' 'permissao de scripts' }
    else { Mark-Item 'politica-scripts' 'ok' 'permissao de scripts' }
}

# O Tailscale entra AQUI, junto das outras dependencias, e nao no passo 6: quem respondeu "uso fora
# de casa" no passo 0 nao pode ser parado de novo no fim pra instalar terceiro. O login vem colado
# na instalacao pelo mesmo motivo - e a mesma decisao, e o passo 5d publica sozinho depois.
if ($script:querTailscale -and -not (Tem 'tailscale')) {
    # O app liga cada item a ultima etapa que comecou: a Tailscale abre a dela e devolve a vez.
    Mark-Step 'tailscale' 'fazendo'
    if (Instale 'Tailscale' 'tailscale' 'Tailscale.Tailscale' 'acesso remoto') {
        Nota 'Instale o Tailscale tambem no celular (mesma conta).'
        Loga-Tailscale
    } else {
        # Extra, como no Linux: com codigo ele passa pelo portao e o resto segue instalando.
        $script:querTailscale = $false
        Add-AppPending 'Tailscale' 'outro'
        Mark-Step 'tailscale' 'pendente'
    }
    Mark-Step 'preparar' 'fazendo'
}

# Roda do mouse no Claude em Windows de console antigo: decidido no passo 0.
if ($script:psmuxConsole -eq 'pular') {
    Falta 'roda do mouse no Claude segue sem funcionar neste Windows (o psmux nao foi reiniciado)'
    Nota 'rode o instalador de novo quando puder fechar as sessoes de terminal'
    if ($App) { Add-AppPending 'roda do mouse (psmux)' 'roda-do-mouse' }
} elseif ($script:psmuxConsole -eq 'fazer') {
    # Instala antes de derrubar: falha de download nao pode custar as sessoes.
    & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File "$raiz\scripts\install-psmux-conpty.ps1"
    $rcConsole = $LASTEXITCODE
    $dirConsole = [Environment]::GetEnvironmentVariable('PSMUX_CONPTY_DIR', 'User')
    # Ordem de um terminal novo: PATH da maquina antes do do usuario.
    $ordem = ([Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
              [Environment]::GetEnvironmentVariable('Path', 'User')) -split ';' |
             Where-Object { $_ } | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
    $primeiroTmux = $ordem | Where-Object { Test-Path (Join-Path $_ 'tmux.exe') } | Select-Object -First 1
    if ($rcConsole -ne 0 -or -not $dirConsole) {
        Falta 'roda do mouse: o psmux com console proprio nao instalou (veja a linha acima)'
        $script:faltaRodaPsmux = $true
    } elseif ($primeiroTmux -ne $dirConsole.TrimEnd('\')) {
        Falta "roda do mouse: no PATH, o tmux.exe de $primeiroTmux vem antes do de $dirConsole"
        $script:faltaRodaPsmux = $true
    } else {
        $env:PSMUX_CONPTY_DIR = $dirConsole
        $env:Path = "$dirConsole;$env:Path"
        # O psmux le PSMUX_CONPTY_DIR uma vez, no servidor: o antigo precisa sair.
        if (Psmux-Encerrar-Antigos) {
            Ok 'roda do mouse: psmux com console proprio'
            Nota 'vale nos terminais NOVOS - feche os abertos antes de rodar o claude de novo.'
        } else {
            Falta 'roda do mouse: o servidor antigo do psmux nao encerrou; reinicie o Windows para valer'
            $script:faltaRodaPsmux = $true
        }
    }
}

if ($SoChecar) {
    Titulo 'Diagnóstico'
    & (Join-Path $raiz 'scripts\hangar-server-command.ps1') doctor --backend (Join-Path $raiz 'backend'); $rcDoctor = $LASTEXITCODE
    if ($rcDoctor -ne 0) { $pendencias += 'doctor' }
    if ($pendencias.Count -eq 0) { Mark-Step 'preparar' 'ok'; $script:finalState = 'ok'; Titulo 'Nada faltando.'; Pausa-Log; exit 0 }
    Mark-Step 'preparar' 'pendente'; $script:finalState = 'pendente'
    Titulo "Faltam: $($pendencias -join ', ')"
    Pausa-Log
    exit 1
}
# Pendencia com codigo e extra (o app mostra no fim); so a dependencia sem codigo para aqui.
$essenciais = @($pendencias | Where-Object { -not $script:pendingCodes.ContainsKey($_) })
if ($essenciais.Count -gt 0) {
    Pare "faltam: $($essenciais -join ', ')" @() $script:depsError
}
if ($script:faltaDevMode) { Add-AppPending 'modo desenvolvedor' 'modo-desenvolvedor' }
# Conserto que ja rodou e falhou: o botao roda-do-mouse so repetiria o mesmo conserto.
if ($script:faltaRodaPsmux) { Add-AppPending 'roda do mouse (psmux)' 'outro' }
Mark-Step 'preparar' 'ok'

# -- 2/8 Backend -------------------------------------------------------------
Mark-Step 'instalar' 'fazendo'
Titulo '2/8 Backend'
Mark-Item 'backend' 'ok' 'servidor do Hangar'
# -- Binarios Rust (hangar-server e hangar-cano, release server-latest) -------
# Sem eles o Hangar nao sobe: a falta fica como pendencia.
if (-not $SoChecar) {
    Titulo 'Binarios Rust'
    if ($pacote) {
        $rcRust = 'pacote'
    } else {
        # A saida na tela: o motivo de cada binario (rede, sha256, release sem build) saia so como "falhou".
        $rcRust = (Invoke-NativeLines 900 $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
            (Join-Path $raiz 'scripts\install-server-binaries.ps1')) $null 'rust').Rc
    }
    if ("$rcRust" -eq 'pacote') {
        Ok 'hangar-server e hangar-cano: vieram no pacote'
        Mark-Item 'rust' 'ok' 'servidor rapido'
    } elseif ($rcRust -eq 0) {
        Ok 'hangar-server e hangar-cano em ~\.hangar\bin'
        Mark-Item 'rust' 'ok' 'servidor rapido'
    } elseif ($rcRust -eq 2) {
        Falta 'sem binarios Rust para esta maquina - sem eles a tela web e o ditado nao funcionam'
        Mark-Item 'rust' 'pendente' 'servidor rapido (nao ha para esta maquina)'
        Add-AppPending 'binarios Rust' 'outro'
    } else {
        $motivo = 'download ou conferência falhou'
        if ($null -eq $rcRust) { $motivo = 'o download passou de 15 min e foi parado' }
        Falta "binarios Rust nao baixaram ($motivo) - sem eles o Hangar nao sobe"
        Mark-Item 'rust' 'pendente' 'servidor rapido'
        Add-AppPending 'binarios Rust' $(if ($null -eq $rcRust) { 'download-parado' } else { 'outro' })
        Write-Host '##HANGAR-AVISO## binarios Rust nao baixaram; sem eles o Hangar nao sobe'
    }
}

foreach ($a in $script:agentesNovos) {
    $nome = $nomesAgentes[$a]
    Write-Host "  .. instalando $nome"
    Mark-Item $a 'fazendo' $nome
    # Com prazo e a saida na tela: o instalador oficial de cada agente baixa da rede e podia ficar parado mudo.
    $rcAgente = (Invoke-NativeLines 900 $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
        (Join-Path $raiz 'scripts\hangar-server-command.ps1'), 'harness-setup', 'install', $a) $null $a).Rc
    Atualiza-Path
    if ($rcAgente -eq 0 -and (Tem (Programa-Agente $a))) { Ok "$nome instalado"; Mark-Item $a 'ok' $nome; continue }
    if ($null -eq $rcAgente) { Falta "$nome nao instalou em 15 min e foi parado - instale pelo painel Harnesses do app" }
    elseif ($rcAgente -eq 0) { Falta "$nome instalou, mas o comando $(Programa-Agente $a) nao aparece no PATH - abra outro terminal e rode o instalador de novo" }
    elseif ($rcAgente -eq 2) { Falta "$nome nao tem instalador conferido para Windows - veja o painel Harnesses do app" }
    else { Falta "$nome nao instalou (exit $rcAgente) - instale pelo painel Harnesses do app" }
    Mark-Item $a 'falhou' $nome
    Add-AppPending $nome 'agente-nao-instalou'
}
# Sem as extensoes o Pi e o omp sobem sem estado nem previa no app, sem erro nenhum. Mesmo passo do
# install-claude-wrapper.sh; os links vao pelo current, porque o caminho real da versao e podado.
# Saida 2 com argumentos validos e binario anterior ao subcomando.
$raizExtensoes = if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) { Join-Path $HOME '.hangar\current' } else { $raiz }
foreach ($a in @('pi', 'omp')) {
    if (-not (Tem $a)) { continue }
    $nome = $nomesAgentes[$a]
    $argsExtensoes = @('harness-setup', 'extensions', $a, '--repo', $raizExtensoes)
    $rcExtensoes = Srv @argsExtensoes
    if ($rcExtensoes -eq 0) { Ok "extensoes do $nome ligadas"; continue }
    if ($rcExtensoes -eq 4) { Falta "extensoes do $nome nao ligadas: symlink sem admin nao funciona - ligue o Modo Desenvolvedor (Configuracoes > Sistema > Para desenvolvedores) e rode o instalador de novo" }
    elseif ($rcExtensoes -eq 2) { Falta "extensoes do ${nome}: o hangar-server desta maquina e anterior a este codigo (nao tem 'harness-setup extensions') - rode scripts\install-server-binaries.ps1 e .\install.ps1 -Update de novo" }
    else { Falta "extensoes do $nome nao ligadas (exit $rcExtensoes) - sem elas o app nao mostra o estado do $nome; o painel Harnesses do app tem o conserto" }
    # Como o Modo Desenvolvedor la em cima: no -Update fica o aviso, sem derrubar a atualizacao por isso.
    if (-not $Update) {
        if ($rcExtensoes -eq 4) { Add-AppPending 'modo desenvolvedor' 'modo-desenvolvedor' }
        else { Add-AppPending "extensoes do $nome" 'outro' }
    }
}
# Sem o par VAPID o push para o celular sai calado e o celular nem se inscreve. Depois dos
# binarios: no checkout novo o hangar-server so existe a partir daqui.
# @(...) por fora: `$x = if (...) { @('um') }` desembrulha a lista de um item em texto, e o
# splat passaria letra por letra.
$argsVapid = @(if ($pacote) { 'vapid-setup' } else { 'vapid-setup', '--root', $raiz })
$rcVapid = Srv @argsVapid
if ($rcVapid -eq 0) { Ok 'chaves do push para o celular prontas' }
elseif (ServerTooOld $rcVapid 'chaves do push para o celular' 'vapid-setup') { }
elseif ($pacote) { Falha 'chaves do push para o celular' 'rodar na mao:  ~\.hangar\current\bin\hangar-server.exe vapid-setup' }
else { Falha 'chaves do push para o celular' "rodar na mao:  powershell -File scripts\hangar-server-command.ps1 vapid-setup --root `"$raiz`"" }
# Prova do minimo: sem nenhum agente o app abre, mas nao tem o que pilotar.
if (-not @($todosAgentes | Where-Object { Tem (Programa-Agente $_) }).Count) {
    Pare 'nenhum agente de codigo instalado - o Hangar precisa de pelo menos um' @('powershell -ExecutionPolicy Bypass -File install.ps1 -Agentes claude') 'sem-agente'
}

# -- 3/8 Token de acesso -----------------------------------------------------
Titulo '3/8 Token de acesso'
# Prova, nao "o passo 0 rodou": em -Update o passo 0 nao roda, e um .env sem token terminaria a
# instalacao com ok verde e o celular levando 401 sem nada explicando.
if (Token-Do-Env) {
    Ok 'definido no passo 0'
    Mark-Item 'token' 'ok' 'senha do celular'
} elseif ($Update) {
    Falta "$envFile sem CP_AUTH_TOKEN - rode .\install.ps1 sem -Update para definir"
    Add-AppPending 'token' 'outro'
} else {
    Pare "o token nao foi gravado em $envFile - sem ele o celular nao entra" @()
}

# -- 4/8 Frontend ------------------------------------------------------------
$antesFront = @($script:pendencias).Count
Titulo '4/8 Frontend'
# So rebuilda quando ha motivo. NAO por data de modificacao: no Windows o git reescreve
# arquivos no checkout (conversao de fim de linha), entao um `git pull` que nem tocou no front
# deixa fontes com carimbo mais novo que o dist e o build roda a toa - medido, rebuildava toda vez.
# A marca e o estado do GIT: commit atual + o que estiver sujo em frontend/. Isso muda quando o
# conteudo muda, e so quando ele muda.
$dist = "$raiz\frontend\dist\index.html"
$modulos = "$raiz\frontend\node_modules"
$marcaArq = "$raiz\frontend\dist\.cp-build-stamp"

# MESMA regra do services-setup.sh do Linux: instalacao NOVA nao registra servico de frontend — o
# servidor Rust já serve o `frontend\dist` na raiz, então a tarefa era um SEGUNDO
# servidor pro mesmo arquivo. Quem JA tem a tarefa registrada continua com ela: trocar a porta muda
# a ORIGEM, e origem nova = localStorage vazio (cp_servers com os tokens, tema, layout do canvas).
# Ninguem perde configuracao por causa de um `git pull`. Decidido AQUI, e nao no passo 7, porque o
# firewall (passo 6) e o `npm ci` do passo 4 dependem da resposta.
$temTarefaFront = [bool](Get-ScheduledTask -TaskName 'hangar-frontend' -ErrorAction SilentlyContinue)

$marca = $null
# Test-Path .git ANTES de chamar o git: sem repositorio, o `rev-parse` escreve "fatal: not a git
# repository" no stderr, e com $ErrorActionPreference='Stop' isso e excecao TERMINANTE mesmo com
# `2>$null` - medido em 21/08/2026 numa copia sem historico: o instalador morria aqui, no passo 4,
# em vez de cair no "sem git nao da pra saber o que mudou" logo abaixo, que existe pra este caso.
if ((Tem 'git') -and (Test-Path "$raiz\.git")) {
    $commit = (& git -C $raiz rev-parse HEAD 2>$null)
    # `packages` junto de `frontend`: metade das fontes da tela mora no `@hangar/core`, e este
    # valor responde por DOIS gates - a marca de rebuild logo abaixo e o $sujo do Baixar-Dist.
    # Olhando so `frontend`, uma edicao em api.ts/format.ts nao rebuilda e ainda e sobrescrita
    # pelo dist do CI, que nao a contem.
    $sujo = (& git -C $raiz status --porcelain -- frontend packages 2>$null) -join "`n"
    if ($commit) { $marca = "$commit`n$sujo" }
}

$precisa = $true
if ((Test-Path $dist) -and (Test-Path $modulos)) {
    if ($marca -and (Test-Path $marcaArq)) {
        # `Ler-Texto` e nao `Get-Content -Raw` (que era o que estava aqui): sem -Encoding, o 5.1
        # decodifica arquivo sem BOM pela codepage ANSI e o 7 por UTF-8 — e a marca carrega a saida
        # do `git status --porcelain`, onde entra nome de arquivo acentuado. Lendo errado, a
        # comparacao diz "mudou" e o front e rebuildado a cada execucao, por um motivo que nao tem
        # nada a ver com o git. Mesmo furo do .env e do settings.json, terceira porta.
        # (O `-Raw` original existia porque sem ele o Get-Content devolve ARRAY de linhas e a
        # comparacao com a string falharia sempre; `Ler-Texto` ja devolve o arquivo inteiro.)
        $precisa = ((Ler-Texto $marcaArq) -ne $marca)
    } elseif (-not $marca) {
        # Sem git nao da pra saber o que mudou; rebuildar e a escolha segura.
        $precisa = $true
    }
}
if ($pacote) {
    $precisa = $false
    # O install-package baixa a tela da chave do pacote (~\.hangar\ui\<dist_key>), e o backend a serve;
    # a falha do download la e so nota, entao a prova e a pasta.
    # Regex e nao ConvertFrom-Json: no 5.1 ele recusa JSON acima de 2 MB, e o manifesto vai a 4 MiB.
    $distKey = ''
    if ((Ler-Texto "$raiz\manifest.json") -match '"dist_key"\s*:\s*"([0-9a-f]{64})"') { $distKey = $Matches[1] }
    $webUi = Join-Path $HOME '.hangar\web-ui.json'
    if ((Test-Path -LiteralPath $webUi) -and ((Ler-Texto $webUi) -match '"web_ui"\s*:\s*false')) {
        Ok 'tela web desligada nesta maquina (~\.hangar\web-ui.json)'
    } elseif ($distKey -and (Test-Path -LiteralPath (Join-Path $HOME ".hangar\ui\$distKey\index.html"))) {
        Ok 'a tela vem pronta com o pacote (nada a compilar)'
    } else {
        if (-not $distKey) { $distKey = '<sem dist_key no manifest.json>' }
        Falha 'tela web' "nao esta em ~\.hangar\ui\$distKey - use o app nativo, ou o Atualizar do app para baixa-la"
    }
}

# Definida no nivel do MODULO, nunca dentro de um `if`: o PowerShell nao tem hoisting, entao uma
# funcao declarada num ramo que nao executa simplesmente NAO EXISTE. Ela nasceu dentro do
# `if ($precisa)` do passo do frontend e isso quebrava justamente o caso comum — um `-Update` que
# nao mexe em frontend/ pula o ramo, e a chamada do passo 7 estourava CommandNotFound no meio do
# registro das tarefas, com o backend ja registrado e nao reiniciado.
# `npm ci`. Ver o comentario naquele passo.
$script:wmiMorto = $false

function Tabela-De-Processos([int]$TimeoutSeg = 20) {
    <#
      A tabela de processos (pid, pai, nome, cmdline, nascimento) COM TETO DE TEMPO. `$null` = nao
      consegui ler; quem chama tem que tratar isso como "nao sei quem e quem" e nao matar nada.

      Existe porque o `Get-CimInstance Win32_Process` pode simplesmente NAO VOLTAR. Medido nesta VM
      em 22/08/2026: `Get-CimInstance Win32_Process`, `Get-WmiObject Win32_Process` e ate
      `Get-CimInstance Win32_OperatingSystem` estouraram 25s sem responder, enquanto `Get-Process`
      (que nao passa pelo WMI) devolveu os 438 processos na hora — WMI degradado, nao volume.
      O instalador ficava PENDURADO no passo 4/8, com o front ja derrubado, sem nada na tela: duas
      execucoes travadas em 18 e 26 minutos ate serem mortas na mao. O `-ErrorAction
      SilentlyContinue` que ja estava ali cobre erro, e erro nao era o problema — silencio era.

      UMA varredura por chamada de Pare-Servico (antes eram tres identicas) e nada de cache entre
      passos: a tabela muda enquanto o instalador roda, e decidir matar por uma foto velha e como
      matar por pid reciclado.
    #>
    if ($script:wmiMorto) { return $null }
    $j = Start-Job -ScriptBlock {
        Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
            Select-Object ProcessId, ParentProcessId, Name, CommandLine, CreationDate
    }
    if (Wait-Job $j -Timeout $TimeoutSeg) {
        $tabela = @(Receive-Job $j)
        Remove-Job $j -Force -ErrorAction SilentlyContinue
        if ($tabela.Count -gt 0) { return $tabela }
        return $null
    }
    Stop-Job $j -ErrorAction SilentlyContinue
    Remove-Job $j -Force -ErrorAction SilentlyContinue
    $script:wmiMorto = $true      # falhou uma vez, nao paga o teto de novo a cada passo
    Erro "o WMI desta maquina nao respondeu em ${TimeoutSeg}s (Win32_Process)"
    Nota 'sem a tabela de processos eu NAO derrubo nada — servico velho pode continuar de pe e'
    Nota 'segurar porta ou arquivo. Se algum passo falhar por isso, feche o processo na mao.'
    Nota 'pra consertar o WMI:  winmgmt /verifyrepository   (e, se preciso, /salvagerepository)'
    return $null
}

function Pare-Servico {
    param([string]$Nome, [int]$Porta, [string]$Padrao, [string]$Exe)
    $alvos = @()
    # UMA leitura da tabela pros tres usos abaixo (linhagem, casamento por padrao e BFS dos
    # descendentes). $null = o WMI nao respondeu; o `if` de cada uso degrada pro caminho seguro.
    $tabela = Tabela-De-Processos
    # ANCESTRAIS do instalador, jamais alvos. Medido em 08/08/2026: quem edita um arquivo do front e
    # chama o instalador no MESMO comando deixa o caminho do checkout na cmdline do proprio shell —
    # o casamento por substring pegava esse shell, e como o BFS abaixo desce nos descendentes, matar
    # o pai levava o instalador junto. Foi exatamente o que aconteceu: exit 255 logo depois de
    # imprimir '4/8 Frontend', com o front JA derrubado e o `npm ci` nunca executado, deixando a
    # maquina em 502 ate alguem reerguer a tarefa na mao. O guard `-ne $PID` de antes protegia so o
    # processo atual, nunca a linhagem dele.
    $paisMapa = @{}
    $nascMapa = @{}
    $cmdMapa = @{}
    foreach ($p in @($tabela)) {
        if ($null -eq $p) { continue }
        $paisMapa[[int]$p.ProcessId] = [int]$p.ParentProcessId
        $nascMapa[[int]$p.ProcessId] = $p.CreationDate
        $cmdMapa[[int]$p.ProcessId] = $p.CommandLine
    }
    # Enumeracao de processo FALHANDO nao pode virar linhagem de um elemento so: o `-ErrorAction
    # SilentlyContinue` engole hiccup do WMI, e com o mapa vazio a protecao degradaria exatamente
    # pro guard antigo (`so o proprio pid`) que deixou o instalador matar o shell pai — de novo, e
    # agora sem ninguem perceber. Sem saber quem e parente de quem, o certo e nao matar nada.
    if ($paisMapa.Count -eq 0) {
        # ${Nome} e nao $Nome: dentro de aspas duplas, um cifrao seguido de dois-pontos e lido como
        # QUALIFICADOR (o mesmo mecanismo de $env:PATH e $script:pendencias), e o espaco depois dos
        # dois-pontos nao e nome valido -> erro de PARSE, que no PowerShell derruba o arquivo INTEIRO
        # antes da primeira linha rodar. Ou seja: um `git pull` deixaria o instalador inutilizavel,
        # sem passo 7, sem registrar nem reiniciar tarefa nenhuma.
        Falta "nao consegui enumerar processos (WMI) — NAO vou parar ${Nome}: sem a arvore de processos, o kill pode derrubar o shell que roda este instalador"
        return 0
    }
    $linhagem = New-Object System.Collections.Generic.HashSet[int]
    $cur = $PID
    $meuNasc = $nascMapa[$PID]
    while ($cur -and $linhagem.Add($cur)) {
        # A linhagem PARA no motor da atualizacao. Pelo app a cadeia e `backend (python -m app.main)
        # -> python -m app.atualizar -> powershell install.ps1`, ou seja tudo ACIMA do motor e o
        # backend VELHO, que e exatamente quem segura a porta e quem este passo tem que derrubar.
        # Protegendo a linhagem inteira ele virava ancestral intocavel: "porta 8765 continua ocupada
        # apos parar hangar-backend", instancia nova nunca subia, codigo novo no disco e servidor
        # velho no ar. O motor ENTRA na linhagem (foi ele quem chamou); os pais dele, nao.
        # O motor sao DOIS processos com `app.atualizar` na cmdline: o python.exe do venv e um
        # trampolim que sobe o interpretador real como filho, e o trampolim leva o filho junto ao
        # morrer. Parar no primeiro deixava o trampolim de fora da linhagem, e o BFS abaixo (que
        # desce do backend) o matava - a atualizacao terminava "interrompida". Sobe enquanto o PAI
        # ainda e motor; para no ultimo.
        $pai = $paisMapa[$cur]
        $souMotor = $cmdMapa[$cur] -and $cmdMapa[$cur] -match 'app\.atualizar|hangar-server(?:\.exe)?"?\s+checkout-update(?:\s|$)'
        $paiMotor = $pai -and $cmdMapa[$pai] -and $cmdMapa[$pai] -match 'app\.atualizar|hangar-server(?:\.exe)?"?\s+checkout-update(?:\s|$)'
        if ($souMotor -and -not $paiMotor) { break }
        # PID e RECICLADO: o ppid e so um numero gravado no nascimento, e se aquele pai morreu o
        # numero pode pertencer hoje a um processo qualquer — inclusive ao Vite que a gente QUER
        # matar, que assim escaparia por coincidencia numerica. Ancestral de verdade nasceu ANTES;
        # quem aparece como "pai" e nasceu DEPOIS e outro processo com o numero reaproveitado.
        if ($pai -and $meuNasc -and $nascMapa[$pai] -and $nascMapa[$pai] -gt $meuNasc) { break }
        $cur = $pai
    }
    # Por PORTA e o criterio mais preciso: quem esta segurando o socket e exatamente quem
    # impediria a instancia nova de subir.
    if ($Porta -gt 0) {
        $alvos += (Get-NetTCPConnection -State Listen -LocalPort $Porta -ErrorAction SilentlyContinue |
                   Select-Object -ExpandProperty OwningProcess)
    }
    # Por PADRAO pega o que ja largou a porta mas continua vivo (meio-termo de um crash).
    #
    # `-Exe` estreita isso pro EXECUTAVEL certo, e nao e refinamento: a cmdline so MENCIONAR o
    # caminho do checkout nao faz de ninguem um servidor. Um `Start-Sleep` com o caminho num
    # COMENTARIO era morto por este filtro — medido —, e o caso banal e o pior: o terminal de onde
    # se roda o instalador (quem editou um arquivo do front no mesmo comando), um editor aberto, um
    # grep. Casando tambem o nome do processo, sobra quem de fato executa o front.
    if ($Padrao) {
        $alvos += (@($tabela) |
                   Where-Object { $_ -and $_.CommandLine -and $_.CommandLine -match $Padrao -and
                                  (-not $Exe -or $_.Name -match $Exe) } |
                   Select-Object -ExpandProperty ProcessId)
    }
    # Fora: o proprio instalador e TODA a linhagem dele (ver o comentario da $linhagem acima).
    $alvos = @($alvos | Where-Object { $_ -and -not $linhagem.Contains([int]$_) } | Select-Object -Unique)
    # E fora TAMBEM o processo da ATUALIZACAO, por reconhecimento direto da cmdline (`app.atualizar`)
    # e nao por linhagem. Ele roda como `...\backend\.venv\Scripts\python.exe -m app.atualizar`, o
    # que casa nos DOIS criterios do filtro acima (caminho do checkout + nome `python`) — e e ele
    # quem esta chamando este instalador. Ou seja: sem esta linha o `-Update` mata quem o invocou,
    # no meio da propria atualizacao. Aconteceu em 25/08/2026 no Windows: o lock e o processo
    # morreram no minuto em que o instalador reportou "instancia anterior derrubada (2 processos)",
    # e a atualizacao ficou congelada na etapa 4 pra sempre. A protecao por LINHAGEM ja existia e
    # nao bastou; reconhecer pelo comando nao depende do mapa de pais estar completo nem do WMI ter
    # respondido. No Linux quem resolve isso e o escopo transiente do systemd, que aqui nao existe.
    $atualizador = @(@($tabela) |
        Where-Object { $_ -and $_.CommandLine -and $_.CommandLine -match 'app\.atualizar|hangar-server(?:\.exe)?"?\s+checkout-update(?:\s|$)'  } |
        Select-Object -ExpandProperty ProcessId)
    if ($atualizador.Count -gt 0) {
        $alvos = @($alvos | Where-Object { -not ($atualizador -contains [int]$_) })
    }
    if ($alvos.Count -eq 0) { return 0 }
    # Descendentes RECURSIVOS, nao um nivel so. O backend nasce `uv -> python -> python` e quem
    # segura a porta e o NETO: parar so o pai (ou pai+filhos) deixava a porta presa e a instancia
    # nova colidia igual. Varredura unica da tabela de processos + BFS, em vez de um Get-CimInstance
    # por nivel.
    $mapa = @{}
    foreach ($p in @($tabela)) {
        if ($null -eq $p) { continue }
        if (-not $mapa.ContainsKey([int]$p.ParentProcessId)) { $mapa[[int]$p.ParentProcessId] = @() }
        $mapa[[int]$p.ParentProcessId] += [int]$p.ProcessId
    }
    $todos = New-Object System.Collections.Generic.HashSet[int]
    $fila = New-Object System.Collections.Generic.Queue[int]
    foreach ($a in $alvos) { [void]$fila.Enqueue([int]$a) }
    while ($fila.Count -gt 0) {
        $cur = $fila.Dequeue()
        if ($linhagem.Contains([int]$cur) -or -not $todos.Add($cur)) { continue }
        foreach ($f in ($mapa[$cur] | Where-Object { $_ })) { [void]$fila.Enqueue([int]$f) }
    }
    # Conta o que MORREU, nao o que foi tentado. Com -ErrorAction SilentlyContinue o Stop-Process
    # engole "acesso negado" em silencio, e o contador antigo ($todos.Count) reportava sucesso pra
    # kill que nao aconteceu - a mensagem "instancia anterior derrubada" saia mesmo com o processo
    # velho vivo, que e exatamente o bug que este helper existe pra evitar.
    # Mata TODOS primeiro, espera, e SO ENTAO conta: o `Stop-Process` volta antes de o Windows ter
    # derrubado o processo, entao perguntar `Get-Process` na linha seguinte via o processo ainda
    # vivo e contava 0. Medido 5 de 5 em 08/08/2026: o kill funcionava e o contador dizia que nao,
    # sumindo com a nota de "front derrubado". O comentario original desta contagem fala em nao
    # reportar sucesso falso — ela vinha errando pro lado oposto, escondendo sucesso real.
    foreach ($p in $todos) { Stop-Process -Id $p -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 800
    $mortos = 0
    foreach ($p in $todos) {
        if (-not (Get-Process -Id $p -ErrorAction SilentlyContinue)) { $mortos++ }
    }
    # A porta ficou LIVRE? E o que realmente importa - processo morto com a porta ainda presa
    # (outro dono) faz a instancia nova falhar do mesmo jeito. -State Listen e obrigatorio: sem ele
    # um socket em TIME_WAIT do processo recem-morto ainda conta como ocupada.
    if ($Porta -gt 0) {
        $preso = Get-NetTCPConnection -State Listen -LocalPort $Porta -ErrorAction SilentlyContinue
        if ($preso) { Falta "porta $Porta continua ocupada (pid $($preso.OwningProcess -join ', ')) apos parar $Nome" }
    }
    return $mortos
}

# O CI compila o front a cada push na main e publica na release `dist-latest`. Baixar de la evita o
# passo mais lento e mais fragil da instalacao. Funcao no nivel do MODULO pelo motivo ja registrado
# acima: o PowerShell nao tem hoisting.
$distUrl = 'https://github.com/jeffer1312/hangar/releases/download/dist-latest'
function Baixar-Dist {
    # TUDO em variavel, e Out-Null no que nao interessa: em PowerShell qualquer saida solta dentro
    # da funcao ENTRA no valor de retorno, e um `$true` no fim viraria um array que o `if` le como
    # verdadeiro sempre — inclusive no caminho de falha.
    # Cada desistencia diz o MOTIVO (Nota e Write-Host, entao nao entra no valor de retorno): so o
    # sucesso falava, e quem via o `npm ci` de um minuto e meio rodando nao tinha como saber se o
    # download nem foi tentado, se o CI ainda nao publicou aquele commit, ou se foi a propria arvore
    # que o desqualificou.
    if (-not (Tem 'tar')) {                        # tar.exe existe no Windows 10+; sem ele, build local
        Nota 'dist do CI nao usado: falta o tar.exe'; return $false }
    if (-not $commit) {                            # sem git nao da pra saber de que commit e o dist
        Nota 'dist do CI nao usado: sem git, nao da pra saber de que commit ele e'; return $false }
    if ($sujo) {                                   # front editado a mao: a pessoa quer o codigo DELA na tela
        Nota 'dist do CI nao usado: frontend/ ou packages/ tem mudanca local - ele apagaria ela da tela'; return $false }
    $tmp = Join-Path "$raiz\frontend" (".dist-baixado." + [IO.Path]::GetRandomFileName())
    try {
        # TLS 1.2 explicito: o 5.1 ainda negocia TLS 1.0 por padrao em algumas maquinas e o GitHub
        # recusa. E ProgressPreference='SilentlyContinue' porque a barra do Invoke-WebRequest no 5.1
        # custa mais que o proprio download (medido em outras bases: chega a 10x).
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $progAnt = $ProgressPreference
        $ProgressPreference = 'SilentlyContinue'
        # O GitHub serve o .sha como application/octet-stream, e no 5.1 o `.Content` disso e byte[]:
        # `.Trim()` nao existe la e a excecao caia no catch como "falhou o download".
        $bruto = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 15 -Uri "$distUrl/frontend-dist.sha").Content
        if ($bruto -is [byte[]]) { $bruto = [Text.Encoding]::UTF8.GetString($bruto) }
        $a = "$bruto".Trim(); $b = "$commit".Trim()
        # Commit diferente NAO cancela mais o download: o dist mais recente do CI e melhor que um
        # build local, que e o passo mais fragil da instalacao. So dizemos de que commit ele e.
        if ($a -ne $b) {
            Nota ("o dist do CI e do commit " + $a.Substring(0, [Math]::Min(8, $a.Length)) +
                  " e este checkout esta em " + $b.Substring(0, [Math]::Min(8, $b.Length)))
        }
        $tar = "$tmp.tar.gz"
        Invoke-WebRequest -UseBasicParsing -TimeoutSec 180 -Uri "$distUrl/frontend-dist.tar.gz" -OutFile $tar | Out-Null
        New-Item -ItemType Directory -Force -Path $tmp | Out-Null
        & tar -xzf $tar -C $tmp
        if ($LASTEXITCODE -ne 0) {
            Nota 'dist do CI nao usado: o frontend-dist.tar.gz nao descompactou'; return $false }
        if (-not (Test-Path (Join-Path $tmp 'index.html'))) {
            Nota 'dist do CI nao usado: ele veio sem index.html'; return $false }
        # Extrai ao LADO e so entao troca: download interrompido no meio nao pode deixar a maquina
        # sem front nenhum, ja que este caminho, ao voltar $true, faz o build local nem rodar.
        if (Test-Path $dist) { Remove-Item -Recurse -Force (Split-Path -Parent $dist) -ErrorAction SilentlyContinue }
        Move-Item $tmp "$raiz\frontend\dist"
        return $true
    } catch {
        # A excecao junto, e nao so a lista de suspeitos: 404 (o CI esta trocando o asset agora),
        # DNS e TLS chegam aqui pela mesma porta e pedem conserto diferente.
        Nota ("dist do CI nao usado: falhou o download - " + $_.Exception.Message)
        return $false
    } finally {
        if ($null -ne $progAnt) { $ProgressPreference = $progAnt }
        Remove-Item -Recurse -Force $tmp, "$tmp.tar.gz" -ErrorAction SilentlyContinue
    }
}

if ($precisa -and (Baixar-Dist)) {
    Ok 'dist baixado do CI (nao precisou compilar aqui)'
    # As DEPENDENCIAS continuam necessarias mesmo com o dist pronto: a tarefa hangar-frontend roda
    # `npm run preview`, que e o vite servindo o dist — sem node_modules ela nao sobe. Pular o
    # `npm ci` aqui deixaria a instalacao com front compilado e servico morto.
    if ((-not (Test-Path $modulos)) -and $Update) {
        # Atualizacao nao instala nada de npm. E so a tarefa hangar-frontend (legado) que precisa
        # do node_modules; sem ela, o backend serve o dist e nao falta nada.
        if ($temTarefaFront) {
            Falta 'frontend\node_modules ausente - a tarefa hangar-frontend nao sobe; rode .\install.ps1 sem -Update'
            Add-AppPending 'frontend' 'outro'
        }
    } elseif (-not (Test-Path $modulos)) {
        $eapAnt2 = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        # RAIZ, nao frontend (`frontend` nao tem lockfile proprio, e o `@hangar/core` so existe como
        # link criado por instalacao na raiz), e SELETIVO: o app nativo tambem e workspace — precisa
        # ser, senao o EAS Build nao detecta o monorepo —, e sem os dois --workspace isto baixaria o
        # toolchain do React Native na maquina de quem so quer usar o Hangar.
        # Mesmo array do passo de build abaixo, que so existe naquele ramo: usar `@quieto` aqui sem
        # definir estourava "variavel nao definida" (StrictMode) no npm.ps1, com o dist ja baixado.
        $quietoDeps = @()
        if (-not $Update) { $quietoDeps = @('--silent') }
        Push-Location $raiz
        try { npm ci --workspace=@hangar/core --workspace=frontend @quietoDeps; $rcDeps = $LASTEXITCODE } finally { Pop-Location; $ErrorActionPreference = $eapAnt2 }
        if ($rcDeps -ne 0) {
            Erro "npm ci falhou (exit $rcDeps) - o servico do frontend nao vai subir"
            Nota 'rodar na mao:  npm ci --workspace=@hangar/core --workspace=frontend   (na raiz do repositorio)'
            Add-AppPending 'frontend' 'outro'
        } else {
            Ok 'dependencias do frontend instaladas'
        }
    }
    # Mesma marca do build local: ela e o que faz a proxima rodada pular o passo, e o dist e
    # comprovadamente deste commit.
    if ($marca) { Escrever-Texto $marcaArq $marca }
    $precisa = $false
}

if ($precisa -and $Update) {
    # Atualizacao NUNCA compila o front. O build local e o passo mais fragil que existe aqui: nesta
    # VM ele nem roda, porque o `npm ci` de um lock feito no Linux nao traz o
    # @rollup/rollup-win32-x64-msvc e o vite morre. Sem o dist do CI a tela fica na versao anterior,
    # e o resto da atualizacao (backend, servicos) segue.
    # Aviso, NAO pendencia: sob -Update quem chama e o hook de post-merge ou o botao Atualizar do
    # app, e uma pendencia ali faz a atualizacao inteira falhar por causa da tela. O app le a marca
    # e mostra um recado - mesma convencao do passo do wrapper mais abaixo, e do `anota_problema`
    # do Linux.
    Write-Host '##HANGAR-AVISO## frontend nao atualizado: o dist do CI nao pode ser baixado - a tela continua na versao anterior'
} elseif ($precisa) {
    # Exit code de CADA etapa, e nao roda-e-assume: o comentario abaixo prometia que a marca so era
    # gravada depois do build dar certo, mas nada CONFERIA o resultado - `npm ci` e `npm run build`
    # iam sem checagem. Medido em producao (post-merge de 30/07 07:37): o npm ci nao populou o
    # node_modules\.bin, o build morreu com 'vite' nao e reconhecido, e o passo gravou a marca e
    # imprimiu 'ok buildado' do mesmo jeito. Pior que o falso ok: a marca ENVENENA o cache (fica
    # igual ao HEAD), entao toda rodada seguinte PULA o build e o dist velho fica pra sempre - o
    # dist servido era de 21h antes, sem as mudancas de aparencia que ja estavam no repo.
    # Nativo() em vez de chamada crua: com ErrorActionPreference='Stop', um aviso qualquer do npm no
    # stderr derrubaria o instalador inteiro (ver o docstring dele).
    # Chamada LITERAL, e NAO pelo Nativo: no Windows `npm` resolve PRIMEIRO pro shim npm.ps1
    # (ExternalScript, antes do npm.cmd), e o Nativo passa argumento por SPLATTING
    # (`@($args[1..])`) -- o npm.ps1 monta o $NPM_ARGS dele indexando $args e estoura
    # IndexOutOfRangeException na linha 47 dele. Medido: foi exatamente assim que este passo
    # ABORTOU a instalacao inteira. O Nativo existe pra programa NATIVO; npm no Windows nao e um.
    # O preference vira 'Continue' so aqui, pelo mesmo motivo do Nativo: um aviso do npm no stderr
    # nao pode virar erro terminante. A saida do npm fica VISIVEL de proposito -- foi ela que
    # denunciou o "'vite' nao e reconhecido" que este conserto passou a tratar.

    # DERRUBA O FRONT ANTES DO `npm ci`, e isto nao e zelo: o `npm ci` APAGA o node_modules antes de
    # reinstalar, e o Windows nao deixa apagar binario nativo mapeado em processo vivo. Medido em
    # 08/08/2026 nesta maquina: com o Vite de pe, o npm ci apagou quase tudo e morreu em
    # `EPERM: operation not permitted, unlink ...\@rolldown\binding-win32-x64-msvc\
    # rolldown-binding.win32-x64-msvc.node` (errno -4048), deixando node_modules pela metade e SEM o
    # `.bin` inteiro. Ninguem viu na hora, porque o Vite seguiu rodando da imagem ja em memoria; o
    # estrago so apareceu quando a maquina suspendeu e o processo morreu — dali em diante nada
    # reergueu o front, e como o `tailscale serve` daquela instalacao publica a raiz no 5173, o
    # celular passou a ver 502 em TUDO, com o backend vivo o tempo inteiro.
    # Ou seja: o instalador se auto-sabotava, e o sintoma aparecia horas depois, longe da causa.
    # Por PADRAO, sem a porta, e de proposito: o criterio de porta mata QUEM ESTIVER na 5173, e aqui
    # a pergunta nao e "quem ocupa a porta" (isso so importa no passo 7, pra instancia nova subir) —
    # e "quem segura os arquivos DESTE checkout". Passando a porta, um Vite de outro projeto do
    # usuario morreria num `install.ps1` que ele rodou por outro motivo.
    $mortosFront = Pare-Servico -Nome 'frontend (antes do npm ci)' -Porta 0 `
                                -Padrao ([regex]::Escape("$raiz\frontend")) -Exe 'node|npm|vite'
    if ($mortosFront -gt 0) { Nota "front derrubado antes do npm ci ($mortosFront processo(s))" }
    $tBuild = Get-Date
    $eapAnterior = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    # RAIZ, nao frontend: workspace sem lockfile proprio e o core so linkado por instalacao na raiz.
    Push-Location $raiz
    try {
        # Sem --silent no -Update: e o modo que o BOTAO Atualizar do app usa, e a caixinha da tela
        # mostra esta saida ao vivo. Com --silent o npm nao imprime NADA, entao durante o minuto de
        # `npm ci` a tela ficava sem barra andando e sem log novo — identica a uma travada, que foi
        # exatamente a leitura de quem estava olhando (25/08/2026). No modo interativo o --silent
        # continua, que e onde ele foi posto pra nao poluir o terminal de quem instala.
        # Atribuicao DIRETA, nunca `$x = if (...) { @('--silent') }`: o valor sai do bloco pelo
        # pipeline, que desembrulha o array de um elemento, e $quieto virava a STRING '--silent'.
        # Splat de string enumera CARACTERE (`-` `-` `s` `i` `l` `e` `n` `t`) — medido na VM
        # Windows: o npm recebia `-` como nome de script (`Missing script: "-"`), o `npm ci` saia
        # ruidoso, e antes disso as sobras caiam no `vite build` (`Unused args: 'l','e','n','t'`).
        $quieto = @()
        if (-not $Update) { $quieto = @('--silent') }
        # Seletivo pelo mesmo motivo do passo de dependencias acima: o app nativo e workspace (o EAS
        # exige), mas o React Native nao tem o que fazer na maquina de quem instala o Hangar.
        npm ci --workspace=@hangar/core --workspace=frontend @quieto
        $rcCi = $LASTEXITCODE
        if ($rcCi -eq 0) {
            # A flag vai ANTES do nome do script: no npm 11 `npm run build --silent` nao e mais
            # consumida pelo npm, ela e repassada ao script e chega no `vite build`, que morre com
            # CACError (medido na VM Windows, node 24.15 / npm 11).
            npm run @quieto build -w frontend
            $rcBuild = $LASTEXITCODE
        } else {
            $rcBuild = -1
        }
    } finally {
        Pop-Location
        $ErrorActionPreference = $eapAnterior
    }
    # EVIDENCIA POSITIVA, nao ausencia de erro: exit 0 e necessario mas nao basta (build pode sair 0
    # sem escrever nada). Exige que o index.html do dist tenha nascido DEPOIS do inicio do build.
    $distNovo = (Test-Path $dist) -and ((Get-Item $dist).LastWriteTime -ge $tBuild)
    if ($rcCi -ne 0) {
        Erro "npm ci falhou (exit $rcCi) - frontend NAO buildado"
        Nota 'rodar na mao (na raiz):  npm ci --workspace=@hangar/core --workspace=frontend ; npm run build -w frontend'
        Add-AppPending 'frontend' 'outro'
    } elseif ($rcBuild -ne 0) {
        Erro "npm run build falhou (exit $rcBuild) - dist NAO atualizado"
        Nota 'rodar na mao:  cd frontend ; npm run build'
        Add-AppPending 'frontend' 'outro'
    } elseif (-not $distNovo) {
        # Saiu 0 mas nao produziu arquivo: o caso que a checagem por exit code sozinha deixa passar.
        Erro 'npm run build saiu 0 mas o dist\index.html nao foi reescrito - build NAO confiavel'
        Nota 'conferir na mao:  cd frontend ; npm run build'
        Add-AppPending 'frontend' 'outro'
    } else {
        # A marca so e gravada com o build VERIFICADO: marca de build que falhou faz a proxima
        # rodada pular um dist quebrado, que e exatamente o estrago descrito acima.
        # Escrever-Texto (sem BOM) em vez de `Set-Content -Encoding UTF8`, que poe BOM no 5.1 e
        # nao poe no 7: a marca e comparada com o que o git devolve, e arquivo que muda de bytes
        # conforme quem rodou o instalador e pegadinha esperando acontecer.
        if ($marca) { Escrever-Texto $marcaArq $marca }
        Ok 'buildado em frontend\dist\'
    }
} elseif (-not $pacote) {
    Ok 'frontend ja buildado e atualizado (nada mudou no git desde o ultimo build)'
}
Mark-ItemSince 'frontend' $antesFront 'tela do Hangar'

# -- App nativo (desktop-native, release native-latest) ----------------------
# E a unica janela de desktop instalada. Falhar aqui nao derruba a instalacao: o Hangar segue no navegador.
$nativoExe = Join-Path $env:LOCALAPPDATA 'Programs\Hangar\Hangar.exe'
if ($SemNativo -and -not $SoChecar) {
    # O proprio app (assistente) se copia para o lugar de sempre; o install-native.ps1 baixaria a
    # native-latest por cima do exe aberto.
    Titulo 'App nativo'
    Ok 'pulado (-SemNativo): o app ja esta nesta maquina'
    Mark-Item 'nativo' 'ok' 'app do Hangar'
    # A libmpv do player de video nao depende do exe: o install-native.ps1 a poria, e ele nao roda aqui.
    # Extra: nem o processo que nao abre interrompe a instalacao.
    try { & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File "$raiz\scripts\install-libmpv.ps1" }
    catch { Write-Host "aviso: a libmpv do video nao instalou ($($_.Exception.Message)); os videos abrem no player do sistema" }
    $global:LASTEXITCODE = 0
} elseif (-not $SoChecar) {
    Titulo 'App nativo'
    & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File "$raiz\scripts\install-native.ps1"
    if ($LASTEXITCODE -eq 0 -and (Test-Path $nativoExe)) {
        Ok 'app nativo instalado (atalho "Hangar")'
        Mark-Item 'nativo' 'ok' 'app do Hangar'
    } elseif ($LASTEXITCODE -eq 3 -and (Test-Path $nativoExe)) {
        # A release ainda sem o build deste sistema: o app instalado segue, e a falha do build nao segura a atualizacao.
        Falta 'a release ainda nao tem o app nativo deste sistema; o instalado continua na versao de antes'
        Mark-Item 'nativo' 'ok' 'app do Hangar (versao anterior)'
        Write-Host '##HANGAR-AVISO## a release ainda nao tem o app nativo deste sistema; o instalado continua na versao de antes'
    } elseif ($LASTEXITCODE -eq 0) {
        Nota 'sem app nativo para esta maquina; use o Hangar pelo navegador'
    } else {
        Falta 'o app nativo nao instalou - use o Hangar pelo navegador (rode scripts\install-native.ps1)'
        Mark-Item 'nativo' 'pendente' 'app do Hangar'
        Add-AppPending 'app nativo' 'outro'
        Write-Host '##HANGAR-AVISO## o app nativo nao instalou; use o Hangar pelo navegador'
    }
}

# -- 5/8 Wrapper do claude ---------------------------------------------------
# Sem ele um `claude` que VOCE abre no terminal e invisivel pro app: nao tem --session-id (o
# backend nao sabe qual transcript e daquela sessao) e nao vive num pane (nao ha estado nem
# input). Sessao criada PELO app funciona de qualquer jeito; isto e sobre a outra direcao.
Titulo '5/8 Wrapper do claude (sessao aberta por voce aparece no app)'
$perfis = Perfis-Do-Usuario
$jaTem = $false
foreach ($pf in $perfis) {
    if ((Test-Path $pf) -and ((Ler-Texto $pf) -match [regex]::Escape($MarcaWrapper))) { $jaTem = $true }
}
if ($jaTem -or (Pergunte '  Instalar (recomendado)?')) {
    $wrappersOk = (@(Instalar-Wrappers $perfis) | Select-Object -Last 1) -eq $true
    if ($wrappersOk) { Mark-Item 'wrappers' 'ok' 'sessao aberta no terminal aparece no app' }
    else { Mark-Item 'wrappers' 'pendente' 'sessao aberta no terminal aparece no app' }
} else {
    Nota 'pulado - sessao aberta no terminal nao vai aparecer no app'
}

# -- 5b/8 Config do multiplexador -------------------------------------------
# O psmux foi instalado POR NOS. O usuario pediu Claude Code, nao um multiplexador - entao a
# barra de status dele aparecendo no rodape e ruido que nos criamos, e a tela deixa de parecer o
# Claude Code que a pessoa conhece. Escondemos.
#
# So a barra: as linhas de truecolor do ~/.tmux.conf do Linux NAO entram aqui, porque o ConPTY
# ja e 24-bit nativo - la elas existem pra desfazer o downgrade pra 256 que o tmux faz no Unix.
#
# Bloco marcado, mesma convencao do install-claude-wrapper.sh: reescreve o que e nosso e preserva
# o resto do arquivo, entao rodar de novo nao duplica e nao apaga config de ninguem.
Titulo '5b/8 Config do multiplexador'
# Delegado pro scripts/setup-windows-tmux.ps1 - este trecho ESCREVIA o bloco aqui mesmo, e os dois
# brigavam pelo mesmo marcador: o script novo apagava o bloco legado e o -Update seguinte reescrevia.
# Alem disso o codigo daqui era o AUTOR das duplicatas (15 blocos na maquina de referencia): ele
# procurava o marcador com `$atual -contains $ini`, match EXATO de linha, e gravava com
# `Set-Content -Encoding UTF8`, que no PS 5.1 poe BOM. O BOM gruda na 1a linha, o -contains passa a
# falhar nela e o ramo de substituicao vira ramo de APPEND - mais um bloco a cada execucao.
# O script delegado nao tem nenhum dos dois problemas: substitui entre marcadores, grava UTF8 SEM
# BOM, respeita a precedencia do psmux (.psmux.conf > .psmuxrc > .tmux.conf > .config\psmux\) em vez
# de escrever cego no ~/.tmux.conf, e ainda diagnostica o ambiente (tmux e mesmo o psmux? e Windows
# Terminal?) e confere o resultado lendo do servidor. Ele tambem colapsa os blocos legados que este
# trecho deixou pra tras. Ver docs/tmux.conf.windows.example.
$setupTmux = "$raiz\scripts\setup-windows-tmux.ps1"
if (-not (Test-Path $setupTmux)) {
    Falta "setup-windows-tmux.ps1 nao encontrado - config do multiplexador nao aplicada"
} else {
    # -SkipInstall: o psmux ja foi garantido no passo de dependencias la em cima.
    & $setupTmux -Apply -SkipInstall
    if ($LASTEXITCODE -eq 0) {
        Ok 'config do multiplexador aplicada (scroll do mouse, cores, barra escondida)'
        Nota 'Vale nas sessoes NOVAS - a config e lida na criacao da sessao.'
    } else {
        # O script sai != 0 quando o AMBIENTE tem problema que a config nao conserta (tmux que nao e
        # o psmux, terminal que nao e o WT). Nao aborta a instalacao: o resto do app funciona.
        Falta 'config do multiplexador aplicada COM RESSALVAS - veja o diagnostico acima'
    }
}

# -- 5c/8 Statusline ---------------------------------------------------------
# A barra do Hangar no statusLine do Claude Code: o subcomando claude-statusline do servidor, sem Node.
# Saida 2 e servidor anterior ao subcomando (modo desenvolvedor sem recompilar): fica a barra em Node.
Titulo '5c/8 Statusline do Claude Code'
$statusLineRc = Srv 'harness-setup' 'statusline'
if ($statusLineRc -eq 0) {
    # A saída diz se a barra foi gravada ou ficou pela preferência.
    Ok $script:serverOutput.Trim()
} elseif ($statusLineRc -ne 2) {
    Falta 'Não foi possível configurar a barra de status do Claude Code'
} elseif (-not (Test-Path "$raiz\scripts\omniroute-statusline.js")) {
    Falta 'omniroute-statusline.js nao encontrado - pulando'
} elseif (-not (Tem 'node')) {
    Falta 'node nao encontrado - a statusline desta versao do servidor precisa dele'
} else {
    & node (Join-Path $raiz 'scripts\configure-statusline.cjs')
    if ($LASTEXITCODE -ne 0) { Falta 'Não foi possível configurar a barra de status do Claude Code' }
}

# -- 5d/8 Publicar o backend no Tailscale -------------------------------------
# FORA do passo 6 de proposito: aquele e pulado inteiro no -Update (install.ps1:564), e -Update e o
# caminho do hook post-merge, ou seja como as maquinas ja instaladas se atualizam. Uma migracao que
# so roda na instalacao interativa nunca alcanca quem precisa dela.
Titulo '5d/8 Publicar o backend no Tailscale'
$script:cpPublicUrl = $null
$portaBack = Porta-Do-Env 'CP_PORT' 8765
# Em FUNCAO, nao inline: o passo 6 chama de novo depois de instalar/logar o Tailscale, pra que
# quem instalou por aqui nao termine com o QR em 127.0.0.1 e precise lembrar de re-rodar tudo.
# Le $portaBack/$envFile do escopo do script e grava $script:cpPublicUrl - mesmo contrato de antes.
function Get-Proxy443 {
    # O proxy que a raiz do :443 aponta, ou $null. FILTRA por :443 de propósito: o `Web` do serve
    # status e um mapa "host:porta" -> Handlers, e esta maquina pode ter OUTRO slot publicado — a
    # prévia de projeto usa o 10000 (crates/hangar-port-preview). Varrer todos e guardar o último
    # `/` faria o proxy do 10000 passar por "ja publica o backend", e o 443 nunca ser configurado.
    # O crate da prévia também filtra o slot; os dois precisam preservar os outros serviços.
    # Com prazo: o tailscaled travado nao pode pendurar a etapa (no -Update, um git pull).
    $r = Nativo-ComPrazo 30 tailscale @('serve', 'status', '--json')
    if ($null -eq $r.Rc) { Nota 'tailscale serve status nao respondeu em 30s'; return $null }
    try {
        $sv = (($r.Stdout -join "`n") | ConvertFrom-Json)
        if ($sv -and $sv.Web) {
            foreach ($p in $sv.Web.PSObject.Properties) {
                if ($p.Name -notmatch ':443$') { continue }
                foreach ($h in $p.Value.Handlers.PSObject.Properties) {
                    if ($h.Name -eq '/') { return $h.Value.Proxy }
                }
            }
        }
    } catch { }
    return $null
}
function Publica-Tailscale {
    if (-not (Tem 'tailscale')) {
        Nota 'tailscale nao instalado - pulando (o acesso de fora fica por sua conta)'
    } else {
        $eapAnt = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'   # chamada nativa: stderr nao pode virar excecao
        try {
            # Com prazo: este passo roda tambem DESATENDIDO (-Update, via o hook post-merge - ver o
            # comentario do passo 5d) e um tailscaled travado nao pode pendurar um `git pull` pra sempre.
            $tsJson = Read-TailscaleStatus
            $dns = $null
            if ($tsJson -and $tsJson.Self -and $tsJson.Self.DNSName) { $dns = $tsJson.Self.DNSName.TrimEnd('.') }
            if ($script:tsStatusTimedOut) {
                Falta 'tailscale status nao respondeu em 30s - o Tailscale deste PC esta parado ou travado'
                # Pendencia so fora do -Update: um extra nao derruba a atualizacao.
                if (-not $Update) {
                    Mark-Item 'tailscale' 'pendente' 'Tailscale'
                    Add-AppPending 'Tailscale sem resposta' 'tailscale-prazo'
                }
            } elseif (-not $dns) {
                Nota 'tailscale sem nome de no (nao logado?) - rode `tailscale up` e re-rode este instalador'
                # Sem nome de no nada e publicado: a etapa nao pode fechar ok. A pendencia so entra no fim do
                # passo 6: sem IP de rede local ele tenta o login e a publicacao de novo, e uma pendencia ja
                # anunciada nao sai mais da tela nem do resultado.
                if (-not $Update) {
                    Mark-Item 'tailscale-conta' 'pendente' 'conta Tailscale'
                    $script:tsNoNode = $true
                }
            } else {
                $script:tsNodeSeen = $true
                # Instalada e logada: a tela mostra as tres linhas, como no Linux.
                Mark-Item 'tailscale' 'ok' 'Tailscale'
                Mark-Item 'tailscale-conta' 'ok' 'conta Tailscale'
                $proxy443 = Get-Proxy443
                # Compara PORTA, nao string: o tailscale normaliza o alvo, entao "localhost:8765" e
                # "http://127.0.0.1:8765" descrevem a mesma coisa e uma comparacao literal diria que
                # precisa reconfigurar a cada rodada. Mesmo criterio do tunnel._port_from_proxy.
                $portaAtual = $null
                if ($proxy443 -match ':(\d+)/?$') { $portaAtual = [int]$Matches[1] }
                if ($portaAtual -eq $portaBack) {
                    Ok "tailscale ja publica o backend (porta $portaBack)"
                    Mark-Item 'tailscale-https' 'ok' 'endereco seguro (HTTPS)'
                    $script:cpPublicUrl = "https://$dns"
                } elseif ($proxy443 -and $portaAtual -ne 5173) {
                    # Handler que NAO fomos nos que criamos: avisa e nao toca. E NUNCA `serve reset`,
                    # que derrubaria o slot do preview de projeto e o que o dono tenha feito a mao.
                    Falta "tailscale ja publica '$proxy443' na raiz - NAO vou sobrescrever; ajuste na mao se quiser o backend ali"
                } else {
                  # HTTPS desligado no tailnet e resolvido no SITE: a etapa vira pendencia com o link, e o
                  # instalador rodado de novo confere. Permissao vai por UAC pontual.
                  $jaAvisou = $false
                  # Com HTTPS ou Serve desligado no tailnet o serve imprime o link de habilitar e fica
                  # esperando: prazo de 60 s, a saida na hora (o link vai ao app) e o estouro vira pendencia.
                  Mark-Item 'tailscale-https' 'fazendo' 'endereco seguro (HTTPS)'
                  $mostraServe = { param($l) Nota "  $l"; Send-ServeLink $l }
                  $rServe = Invoke-NativeLines 60 tailscale @('serve', '--bg', '--https=443', "localhost:$portaBack") $mostraServe 'tailscale-https'
                  $saida = ($rServe.Saida -join "`n")
                  $rcServe = $rServe.Rc
                  $servePrazo = ($null -eq $rcServe)
                  if (-not $servePrazo -and $rcServe -ne 0 -and $saida -match '(?i)permission|access|denied|acesso|operator') {
                      if (Eleva-E-Roda 'publicar o backend no Tailscale (tailscale serve)' "tailscale serve --bg --https=443 localhost:$portaBack" $mostraServe 120 'tailscale-https') {
                          $rcServe = 0; $saida = ''
                      } elseif ($script:elevatedTimedOut) {
                          $servePrazo = $true
                      } elseif ($script:elevatedOutput.Count) {
                          # A causa do serve elevado (HTTPS desligado, por exemplo) e a que vale agora.
                          $saida = ($script:elevatedOutput -join "`n")
                      }
                  }
                  $falha = $null
                  if ($servePrazo) {
                      $falha = 'o tailscale serve ficou esperando o HTTPS ou o Serve ser habilitado no tailnet e foi parado'
                      if ($script:serveLink) { $falha += "; habilite em $($script:serveLink)" }
                  } elseif ($rcServe -ne 0) {
                      $falha = $saida.Trim()
                  } else {
                      # EVIDENCIA POSITIVA, como no build do front: exit 0 e necessario mas nao
                      # basta. A prova e o status relido mostrando a raiz do :443 na nossa porta.
                      $proxyProva = Get-Proxy443
                      $portaProva = $null
                      if ($proxyProva -match ':(\d+)/?$') { $portaProva = [int]$Matches[1] }
                      if ($portaProva -eq $portaBack) {
                          Ok "tailscale publicando o backend (localhost:$portaBack)"
                          Mark-Item 'tailscale-https' 'ok' 'endereco seguro (HTTPS)'
                          $script:cpPublicUrl = "https://$dns"
                      } elseif ($null -eq $proxyProva) {
                          # Get-Proxy443 engole excecao (catch vazio): nulo aqui pode ser leitura
                          # transitoria, nao serve errado — a mensagem nao pode afirmar o que
                          # nao foi medido, senao um serve BOM vira "falha" por causa do parse.
                          $falha = 'o serve aceitou o comando, mas nao consegui reler o status pra provar; confira com: tailscale serve status'
                      } else {
                          $falha = "o serve aceitou o comando, mas o status mostra a raiz do :443 em '$proxyProva', nao na porta $portaBack"
                      }
                  }
                  # No terminal os passos e o link saem na tela e a etapa termina como pendencia: esperar um Enter
                  # nao tem prazo. O instalador rodado de novo confere.
                  if ($falha -and $falha -match '(?i)https' -and -not $Update -and $script:Interativo) {
                      Falta "tailscale serve falhou: $falha"
                      # O link que o serve imprimiu leva direto ao botao; sem ele, a pagina de DNS.
                      $paginaHttps = if ($script:serveLink) { $script:serveLink } else { 'https://login.tailscale.com/admin/dns' }
                      Write-Host "  O HTTPS do seu tailnet esta desligado. Em $paginaHttps"
                      Write-Host '    1. em "DNS", ligue o MagicDNS (se ainda estiver desligado);'
                      Write-Host '    2. em "HTTPS Certificates", clique "Enable HTTPS" e confirme;'
                      Write-Host '    3. rode este instalador de novo.'
                      $jaAvisou = $true
                  }
                  if ($falha) {
                      # A saida diz a causa real (permissao, HTTPS nao habilitado no tailnet); sem ela
                      # sobraria chutar numa lista de tres.
                      if (-not $jaAvisou) { Falta "tailscale serve falhou: $falha" }
                      if ($falha -match '(?i)https' -and -not $jaAvisou) {
                          Nota 'HTTPS nao esta habilitado no tailnet: entre em https://login.tailscale.com/admin/dns,'
                          Nota 'ligue o MagicDNS, clique "Enable HTTPS" e rode este instalador de novo.'
                      }
                      # A falha ENTRA no $pendencias, e o portao do fim responde "NAO terminou":
                      # instalacoes inteiras sairam "Pronto" com o serve quebrado porque isto so
                      # imprimia amarelo no meio da tela. No -Update nao: falhar ali derrubaria a
                      # atualizacao do app por causa de um extra; a marca ##HANGAR-AVISO## leva o
                      # aviso pra tela do Atualizar.
                      if ($Update) {
                          # O motivo vai JUNTO: quem atualiza pelo botao nao ve o terminal, e a
                          # frase sozinha manda a pessoa procurar entre permissao, HTTPS do tailnet
                          # e handler alheio. Uma linha so, porque o atualizar.py casa a marca por
                          # LINHA (_MARCA_AVISO), e cortado pra nao empurrar a tela pro lado.
                          $motivo = ($falha -replace '\s+', ' ').Trim()
                          if ($motivo.Length -gt 200) { $motivo = $motivo.Substring(0, 200) + '...' }
                          # O link de habilitar nunca sai cortado: e o que a pessoa precisa abrir.
                          if ($script:serveLink -and -not $motivo.Contains($script:serveLink)) { $motivo += " (habilite em $($script:serveLink))" }
                          Write-Host "##HANGAR-AVISO## o backend nao foi publicado no Tailscale: $motivo"
                      } else {
                          $codigoServe = 'outro'
                          if ($falha -match '(?i)https') { $codigoServe = 'tailscale-https' }
                          Add-AppPending 'tailscale serve' $codigoServe
                          Mark-Item 'tailscale-https' 'pendente' 'endereco seguro (HTTPS)'
                      }
                  }
                }
                if ($script:cpPublicUrl) {
                    # E isto que conserta o QR do BACKEND tambem: com public_url preenchido, pairing_url
                    # (backend/app/config.py:211) ignora porta e bind e usa este endereco.
                    #
                    # So GRAVA se o valor mudou. Sem este check, a rodada idempotente (linha "tailscale
                    # ja publica") reescrevia o .env e dizia "gravado" toda vez, mesmo sem nada ter
                    # mudado - sugeria uma escrita que nao aconteceu. Mesmo padrao Select-String -Quiet
                    # de $temToken acima.
                    $jaTinhaEsseValor = (Test-Path $envFile) -and (Select-String -Path $envFile `
                        -Pattern "^CP_PUBLIC_URL=$([regex]::Escape($script:cpPublicUrl))\s*$" -Quiet)
                    if ($jaTinhaEsseValor) {
                        Ok "CP_PUBLIC_URL=$($script:cpPublicUrl) ja registrado em $envFile"
                    } else {
                        Set-EnvKey -Chave 'CP_PUBLIC_URL' -Valor $script:cpPublicUrl
                        Ok "CP_PUBLIC_URL=$($script:cpPublicUrl) gravado em $envFile"
                    }
                }
            }
        } finally { $ErrorActionPreference = $eapAnt }
    }
}
$antesTs = $null
if ($script:skipTailscale) {
    Nota 'Tailscale: nao usar nesta instalacao, mesmo se ja estiver instalado'
} else {
    if ($script:querTailscale -or (Tem 'tailscale')) {
        Mark-Step 'tailscale' 'fazendo'
        $antesTs = @($script:pendencias).Count
    }
    Publica-Tailscale
}

# -- 6/8 Acesso pelo celular -------------------------------------------------
Mark-Step 'celular' 'fazendo'
$antesCel = @($script:pendencias).Count
Titulo '6/8 Acesso pelo celular'
# Escutar em todas as interfaces e o que deixa os clientes usarem a rede local antes do Tailscale.
# 0.0.0.0 e nunca 'auto': 'auto' tira o loopback, e o `tailscale serve` fala com localhost. IP
# escolhido a mao fica; so o padrao so-local e trocado. Vale no -Update.
if (-not $SoChecar) {
    $bindAtual = ''
    if (Test-Path $envFile) {
        $linhaBind = Select-String -Path $envFile -Pattern '^CP_LAN_BIND_IP=(.*)$' | Select-Object -Last 1
        if ($linhaBind) { $bindAtual = ($linhaBind.Matches[0].Groups[1].Value -split '#')[0].Trim().Trim('"', "'") }
    }
    if ($bindAtual -in @('', '127.0.0.1', 'localhost', '::1')) {
        Set-EnvKey -Chave 'CP_LAN_BIND_IP' -Valor '0.0.0.0'
        Ok 'CP_LAN_BIND_IP=0.0.0.0 gravado - a rede local alcanca o backend (o token continua exigido)'
    }
}
Mark-Item 'rede-local' 'ok' 'rede de casa'
if ($Update) {
    Ok 'Tailscale pulado no -Update (pede elevacao; nada aqui muda com git pull)'
    # Sem terminal nao ha quem aceite UAC: so cria a regra se ja estiver como admin.
    $fwScript = Join-Path $raiz 'scripts\open-firewall.ps1'
    & $fwScript -Check
    if ($LASTEXITCODE -eq 0) {
        Ok 'portas 8765 e 8766 ja liberadas no firewall'
    } elseif (EhAdmin) {
        & $fwScript
        & $fwScript -Check
        if ($LASTEXITCODE -eq 0) { Ok 'portas 8765 e 8766 liberadas (perfis Private e Public)' }
        else { Falta 'nao consegui liberar as portas 8765 e 8766 no firewall' }
    } else {
        Falta 'portas 8765 e 8766 sem regra no firewall - o Windows pergunta a cada versao. Num PowerShell como admin:'
        Nota "powershell -ExecutionPolicy Bypass -File `"$fwScript`""
    }
} else {
Write-Host '  Duas formas, e elas nao competem:'
Write-Host '    LAN      - celular no mesmo Wi-Fi. Precisa liberar as portas no firewall.'
Write-Host '    Tailscale - VPN pessoal. Funciona de QUALQUER lugar sem expor nada pra internet.'
Nota 'Fora de casa, use o Hangar Connect ou o Tailscale. NUNCA abra porta pra internet publica: o app roda o'
Nota 'claude como VOCE, entao um host exposto e execucao remota na sua maquina.'

# Firewall: precisa de admin. Sem admin nao adianta tentar - a regra falha e o usuario fica
# achando que liberou. Ja liberado -> nem pergunta: re-rodar o instalador depois de um git pull
# deve pegar so o que falta, nao repetir pergunta do que ja esta de pe.
# A 5173 so entra quando ha servico de front nesta maquina: sem ele, quem serve a interface e o
# backend na 8765, e abrir porta que ninguem escuta e furo aberto de graca.
# Private e Public: o hangar-server muda de pasta a cada versao, e sem regra de liberacao no perfil
# da rede o Windows pergunta de novo a cada atualizacao. O acesso continua exigindo o token.
$portasFw = if ($temTarefaFront) { @(8765, 8766, 5173) } else { @(8765, 8766) }
$listaFw = $portasFw -join ' e '
$fwScript = Join-Path $raiz 'scripts\open-firewall.ps1'
& $fwScript -Ports $portasFw -Check
if ($LASTEXITCODE -eq 0) {
    Ok "porta(s) $listaFw ja liberada(s) no firewall"
    Mark-Item 'firewall' 'ok' 'porta do Wi-Fi liberada'
} elseif (Pergunte "  Liberar a(s) porta(s) $listaFw no firewall pra rede LOCAL?") {
    if (-not (EhAdmin)) { Nota "vai pedir a senha de administrador (UAC) so pra: liberar a(s) porta(s) $listaFw no firewall" }
    & $fwScript -Ports $portasFw
    & $fwScript -Ports $portasFw -Check
    if ($LASTEXITCODE -eq 0) {
        Ok 'portas liberadas (perfis Private e Public)'
        Mark-Item 'firewall' 'ok' 'porta do Wi-Fi liberada'
    } else {
        Falta 'firewall nao liberado (UAC recusado?) - num PowerShell como admin rode:'
        Mark-Item 'firewall' 'pendente' 'porta do Wi-Fi liberada'
        if ($App) { Add-AppPending 'firewall' 'outro' }
        Nota "powershell -ExecutionPolicy Bypass -File `"$fwScript`" -Ports $($portasFw -join ',')"
    }
}

# So aqui, nunca no bloco 5b: esta pergunta e do dono, e o -Update roda sozinho pelo post-merge.
if (-not $script:cpPublicUrl) {
    Write-Host '  Sem Tailscale configurado. De onde voce vai usar?'
    Write-Host '    [2] Rede de casa      - celular no mesmo Wi-Fi.'
    Write-Host '    [1] So nesta maquina  - o app de desktop. Sem QR (nao ha o que ler do celular).'
    # Rede de casa e o padrao: quem instala isto quer o celular. So o -Avancado ainda pergunta;
    # o -Sim tambem cai no padrao, pra nao ficar parado esperando tecla num modo desatendido.
    $escolha = if ($Sim -or $App -or -not $Avancado) { '2' } else { Read-Host '  1 ou 2 (Enter = 2)' }
    if ($escolha -ne '1') {   # Enter em branco vale o padrao, que agora e a rede de casa
        # 0.0.0.0, NUNCA 'auto': resolve_bind_ip (backend/app/config.py:199-201) troca 'auto' pelo
        # IP de LAN detectado e SO, entao o uvicorn passa a escutar SO naquela interface - o
        # `tailscale serve` que o passo 5d publica em cima de "localhost:$portaBack" levaria recusa
        # de conexao (502 no celular), porque o loopback deixaria de responder. '0.0.0.0' e o UNICO
        # valor onde o loopback continua valendo (escuta em TODAS as interfaces, 127.0.0.1 inclusa)
        # - mesmo comentario em backend/app/pi_inbox.py:184, achado CRITICO da revisao final.
        Set-EnvKey -Chave 'CP_LAN_BIND_IP' -Valor '0.0.0.0'
        Ok 'CP_LAN_BIND_IP=0.0.0.0 gravado - o backend passa a escutar em todas as interfaces (LAN inclusa)'
        # O IP entra no CP_PUBLIC_URL porque, sem ele, pairing_url monta a URL sobre o front_port
        # (config.py:215) = 5173, e o Vite escuta so em loopback: o QR sairia apontando pra uma porta
        # onde nada responde na LAN. Com a chave gravada, o curto-circuito de config.py:211 usa este
        # endereco e o QR passa a valer.
        # A escolha da interface (rota padrao, nunca -First 1 da lista crua) mora no `Ip-Lan`, que a
        # tela final tambem usa - duas respostas diferentes pro mesmo endereco era bug esperando.
        $ipLan = Ip-Lan
        if ($ipLan) {
            $novaUrl = "http://${ipLan}:$portaBack"
            # So GRAVA se o valor mudou - mesmo padrao Select-String -Quiet do bloco Tailscale
            # acima (linha ~673): sem isto, "gravado" apareceria toda vez, mesmo reescrevendo o
            # .env com o valor que ja estava la.
            $jaTinhaEsseValor = (Test-Path $envFile) -and (Select-String -Path $envFile `
                -Pattern "^CP_PUBLIC_URL=$([regex]::Escape($novaUrl))\s*$" -Quiet)
            if ($jaTinhaEsseValor) {
                Ok "CP_PUBLIC_URL=$novaUrl ja registrado em $envFile"
            } else {
                Set-EnvKey -Chave 'CP_PUBLIC_URL' -Valor $novaUrl
                Ok "CP_PUBLIC_URL=$novaUrl gravado em $envFile"
            }
            $script:cpPublicUrl = $novaUrl
            Nota 'ATENCAO: esse endereco e o IP que o seu roteador deu a esta maquina, e ele PODE MUDAR'
            Nota '(reinicio do roteador, DHCP renovando). Quando mudar, o QR e o link param de funcionar:'
            Nota 'rode este instalador de novo pra regravar o endereco novo.'
        } else {
            Falta 'nao achei um IP de rede local - o QR fica sem endereco valido; use Tailscale ou fixe o IP'
        }
        Nota 'O token do .env vira a UNICA tranca: quem estiver no Wi-Fi e souber o token roda comando como voce.'
    } else {
        Set-EnvKey -Chave 'CP_LAN_BIND_IP' -Valor '127.0.0.1'
        Ok 'ficando so em 127.0.0.1'
    }
}

# Instalar e logar acontecem no 1/8; aqui sobra so publicar, e nenhuma pergunta nova - o passo 6 e
# o fim da instalacao, e parar a pessoa aqui era exatamente o que esta mudanca tirou.
# A etapa do celular conta so o que ela mesma somou (firewall, endereco); fecha depois do Tailscale,
# para uma parada nele nao aparecer como "celular falhou" depois de um "celular ok".
$celularPendente = (@($script:pendencias).Count -gt $antesCel)
if ($script:skipTailscale) {
    Nota 'Tailscale pulado nesta instalacao'
} elseif (Tem 'tailscale') {
    Ok 'Tailscale ja instalado'
    # So quando o 5d nao chegou a falar com a conta: com o nome de no visto (o serve e que falhou),
    # com o login ja tentado ou com o Tailscale sem responder, repetir so dobraria a espera.
    if (-not $script:cpPublicUrl -and -not $script:tsNodeSeen -and -not $script:tsLoginTried -and -not $script:tsStatusTimedOut) {
        # Unico caso em que ainda se pergunta aqui: o Tailscale JA estava instalado (entao o 1/8 nao
        # ofereceu login) e nunca foi logado. Sem isto essa maquina terminaria sem endereco nenhum,
        # com apenas um aviso - que e a falha silenciosa que este passo existe pra evitar.
        Nota 'CP_PUBLIC_URL nao gravado ainda - falta entrar na conta do Tailscale.'
        Loga-Tailscale
        Publica-Tailscale
    }
} elseif ($script:querTailscale) {
    # So chega aqui se a instalacao do 1/8 falhou; o `Instale` abaixo e a segunda chance, e por isso
    # o login reaparece: sem ele o Tailscale recem-instalado nao tem nome de no pra publicar.
    # Id com MAIUSCULAS: o `--exact` do winget diferencia caixa, e 'tailscale.tailscale' nao casa
    # nada. Medido: os outros seis ids do instalador estavam certos, so este errado.
    if (Instale 'Tailscale' 'tailscale' 'Tailscale.Tailscale' 'acesso remoto') {
        Nota 'Instale o Tailscale tambem no celular (mesma conta).'
        Loga-Tailscale
        Publica-Tailscale
    }
}
if ($script:tsNoNode -and -not $script:tsNodeSeen) { Add-AppPending 'login do Tailscale' 'tailscale-login' }
if ($null -ne $antesTs) {
    if (@($script:pendencias).Count -gt $antesTs -or $script:tsLoginPending) { Mark-Step 'tailscale' 'pendente' } else { Mark-Step 'tailscale' 'ok' }
}
if ($celularPendente) { Mark-Step 'celular' 'pendente' } else { Mark-Step 'celular' 'ok' }

}

# -- 7/8 Subir sozinho no logon ----------------------------------------------
Mark-Step 'instalar' 'fazendo'
# A tarefa fica no logon interativo para compartilhar o desktop com os terminais.
$antesServ = @($script:pendencias).Count
Titulo '7/8 Subir junto com o Windows'
# Portas: o Pare-Servico abaixo precisa saber QUEM segurar pra derrubar, e matar por porta ERRADA
# derruba processo alheio. As duas saem do .env (mesma fonte que o backend usa), com o default do
# config.py como piso. A do FRONT estava cravada em 5173 enquanto a do back era lida do arquivo -
# incoerencia que custava caro: quem tivesse outro Vite em 5173 via o processo dele morrer.
$portaBack  = Porta-Do-Env 'CP_PORT' 8765
# O FRONT nao sai do .env. Tentei ler CP_FRONT_PORT por simetria com o backend e estava ERRADO:
# `front_port` (config.py:95) e "where the PWA is served ... used for QR pairing" - ele monta a URL
# do QR (config.py:215), NAO configura o Vite. O dev server sobe sempre em 5173 (vite.config.ts:
# server sem `port`, logo o default; e preview.port fixo em 5173 com strictPort). Quem puser
# CP_FRONT_PORT=8080 (ex: atras de um Caddy) faria o instalador mirar a 8080 e passar longe do Vite
# real - ou seja, nao derrubaria a instancia velha, que e a razao de existir do Pare-Servico.
# A fonte da verdade e o vite.config.ts; se ele mudar, muda aqui junto.
$portaFront = 5173

# CP_FRONT_PORT aponta o QR e o painel de alcance pra quem SERVE a interface. Com a tarefa do front
# de pe e o 5173; sem ela, a linha tem de sair, senao os dois mandam a pessoa pra uma porta onde
# ninguem escuta (sem a chave, o backend usa a propria porta — config.porta_do_front).
if ($temTarefaFront) { Set-EnvKey -Chave 'CP_FRONT_PORT' -Valor "$portaFront" }
else { Remove-EnvKey -Chave 'CP_FRONT_PORT' }

# Maquina migrada para o pacote (ou modo desenvolvedor): a tarefa chama o lancador estavel, que acha
# a versao em uso pelo ~\.hangar\current. Sem isto um -Update voltaria a tarefa para o venv do checkout.
$lancadorPacote = Join-Path $HOME '.hangar\bin\hangar-launcher.exe'
if (-not ((Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) -and (Test-Path -LiteralPath $lancadorPacote))) { $lancadorPacote = $null }
if ($pacote -and -not $lancadorPacote) {
    Falha 'tarefas agendadas' "pacote sem o lancador $(Join-Path $HOME '.hangar\bin\hangar-launcher.exe') (ou sem ~\.hangar\current): rode o hangar-server install-package"
}
# O lancador e copia do hangar-server da versao em uso: renovado aqui, ele sabe subir a versao sem o
# Python. O que esta rodando nao pode ser substituido, mas pode mudar de nome.
$servidorDaVersao = Join-Path $HOME '.hangar\current\bin\hangar-server.exe'
if ($lancadorPacote -and (Test-Path -LiteralPath $servidorDaVersao -PathType Leaf) -and
    (Get-FileHash -LiteralPath $servidorDaVersao).Hash -ne (Get-FileHash -LiteralPath $lancadorPacote).Hash) {
    try {
        $novo = "$lancadorPacote.new"
        Copy-Item -LiteralPath $servidorDaVersao -Destination $novo -Force
        $antigo = [IO.Path]::ChangeExtension($lancadorPacote, 'old')
        Remove-Item -LiteralPath $antigo -Force -ErrorAction SilentlyContinue
        Move-Item -LiteralPath $lancadorPacote -Destination $antigo -Force
        try { Move-Item -LiteralPath $novo -Destination $lancadorPacote -Force }
        catch {
            # O novo nao entrou: o de antes volta ao nome, e a tarefa nunca aponta para o nada.
            Move-Item -LiteralPath $antigo -Destination $lancadorPacote -Force
            throw
        }
        Ok 'lancador renovado com o hangar-server da versao em uso'
    } catch {
        Remove-Item -LiteralPath "$lancadorPacote.new" -Force -ErrorAction SilentlyContinue
        Falta "o lancador $lancadorPacote nao foi renovado ($_); ele segue subindo so versoes que usam o Python"
    }
}
# Checkout: o hangar-server sobe pelo `launch backend`, com a escolha de binario do CLI
# (CP_RUST_SERVER_BIN; senao o mais novo entre o build do checkout e ~\.hangar\bin).
$servidorCheckout = $null
if (-not $lancadorPacote) {
    if ($env:CP_RUST_SERVER_BIN) { $servidorCheckout = $env:CP_RUST_SERVER_BIN }
    else {
        $servidorCheckout = @("$raiz\crates\target\release\hangar-server.exe", (Join-Path $HOME '.hangar\bin\hangar-server.exe')) |
            Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Get-Item | Sort-Object LastWriteTime -Descending |
            Select-Object -First 1 | ForEach-Object { $_.FullName }
    }
    if (-not $servidorCheckout) { Falha 'tarefas agendadas' 'hangar-server nao encontrado; compile-o ou configure CP_RUST_SERVER_BIN' }
}
$tarefas = @(
    # Padrao ANCORADO no caminho deste checkout. 'app\.main' cru casava com QUALQUER processo cuja
    # linha de comando contivesse app.main - e este repo tem worktrees em .claude/worktrees/ com
    # checkout completo, entao o instalador do checkout principal matava o backend de uma worktree
    # rodando em outra porta. O ramo do frontend ja fazia certo; o do backend nao.
    # ExeProc e o nome do processo VIVO, diferente de Exe (o lancador). Serve pro filtro por PADRAO do
    # Pare-Servico — sem ele, o casamento e substring pura da linha de comando, e QUALQUER processo que
    # so MENCIONE este caminho vira alvo (um editor, um grep, o terminal de onde se chamou o instalador).
    @{ Nome = 'hangar-backend';  Exe = $(if ($lancadorPacote) { $lancadorPacote } else { $servidorCheckout })
       Args = 'launch backend'
       Dir = $(if ($lancadorPacote) { $raiz } else { "$raiz\backend" })
       # Pasta de trabalho da tarefa. A raiz do pacote e a pasta da versao, que a limpeza apaga;
       # ~\.hangar fica em toda versao. Dir segue como filtro da parada (as worktrees moram em ~\.hangar).
       Pasta = $(if ($lancadorPacote) { Join-Path $env:USERPROFILE '.hangar' } else { "$raiz\backend" })
       Porta = $portaBack
       # No pacote o Python roda de ~\.hangar\versions\<v> sob o lancador, fora deste checkout.
       # O `launch backend` ancorado no lancador DESTA instalacao: o de outra worktree nunca vira alvo.
       Padrao = $(if ($lancadorPacote) { [regex]::Escape((Join-Path (Split-Path (Split-Path $lancadorPacote)) 'versions')) + '\\|' +
                                         [regex]::Escape($lancadorPacote) + '"?\s+launch\s+backend(?:\s|$)' }
                  elseif ($servidorCheckout) { [regex]::Escape("$raiz\backend") + '|' + [regex]::Escape($servidorCheckout) + '"?\s+launch\s+backend(?:\s|$)' }
                  else { [regex]::Escape("$raiz\backend") })
       ExeProc = $(if ($lancadorPacote) { 'python|hangar-launcher|hangar-server' } elseif ($servidorCheckout) { 'hangar-server' } else { 'uv|python' }) }
)
if ($temTarefaFront) {
    # `run preview`, NAO `run dev`: o dist ja esta pronto e subir o dev server aqui serviria
    # desenvolvimento numa instalacao de producao. Pra mexer no layout com recarga ao vivo: pare a
    # tarefa e rode `npm run dev` na mao.
    $tarefas += @{ Nome = 'hangar-frontend'; Exe = 'npm'; Args = 'run preview'; Dir = "$raiz\frontend"
                   Porta = $portaFront; Padrao = [regex]::Escape("$raiz\frontend"); ExeProc = 'node|npm|vite' }
}

# Reaplica caminhos e configuracao; o reinicio preserva sessoes e o atualizador.
$jaAgendado = Get-ScheduledTask -TaskName $tarefas[0].Nome -ErrorAction SilentlyContinue
$registrou = $jaAgendado -or (Pergunte '  Registrar backend e frontend pra subir no seu logon?')
# As duas nascem FORA do try de proposito. `$subiu` e lido la embaixo (install.ps1:1842) pra
# decidir a pendencia 'backend no ar'; enquanto ele morava dentro do try, uma excecao no registro
# deixava a variavel INDEFINIDA -> $false -> pendencia inventada com a porta 8765 aberta e o
# backend respondendo. `$iniciou` diz se alguma tarefa chegou a ser (re)iniciada: sem isso, esperar
# 40s pela porta depois de um estouro que nem chegou no Start-ScheduledTask so mede o processo
# ORFAO que ficou de pe, e reportar "ok" ali seria pior que a pendencia falsa.
$subiu = $false
$iniciou = $false
# MAQUINA\usuario, nunca o nome curto: com o PC chamado igual ao usuario, o nome curto resolve
# para a conta da maquina e o Agendador recusa com "Parametro incorreto. (7,27):UserId".
$contaTarefa = [Security.Principal.WindowsIdentity]::GetCurrent().Name
if ($registrou) {
    try {
        $taskPrincipal = New-ScheduledTaskPrincipal -UserId $contaTarefa -LogonType Interactive -RunLevel $script:installRunLevel
        foreach ($t in $tarefas) {
            # -Exe pelo caminho completo: a tarefa nasce com o PATH do sistema, nao com o do
            # seu shell - `uv` instalado em ~\.local\bin nao seria encontrado.
            # -CommandType Application: no Windows `npm` resolve PRIMEIRO pro shim npm.ps1
            # (ExternalScript, antes do npm.cmd). O .vbs virava `cmd /c "...\npm.ps1" run preview`,
            # e o cmd abre .ps1 pelo associador padrao - o Notepad - em vez de executar; a vigia,
            # vendo a porta fechada, reiniciava a tarefa a cada 5 min e o Notepad reabria sem parar.
            $exe = (Get-Command $t.Exe -CommandType Application | Select-Object -First 1).Source
            if (-not $exe) { throw "executavel '$($t.Exe)' nao encontrado no PATH" }
            # Rodar o programa DIRETO abre uma janela de console e ela fica na tela pra sempre -
            # todo processo de console no Windows abre uma. Passando por um powershell oculto, a
            # janela some e os filhos herdam o console escondido.
            # A saida NAO pode simplesmente sumir junto: e nela que sai o QR de pareamento e
            # qualquer erro de subida. Vai pra arquivo, um por servico, sobrescrito a cada start
            # (nao cresce sem limite; o que interessa e sempre a execucao atual).
            $log = Join-Path $env:LOCALAPPDATA "hangar\logs\privado\$($t.Nome).log"
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $log) | Out-Null
            # WScript oculta a janela e acompanha o processo ate o fim para o Agendador.
            # Aspas dobradas dentro da string VBS; `> log 2>&1` sobrescreve a cada subida.
            # O backend abre o proprio log (`--log`): o `>` do cmd abre sem escrita compartilhada, e um
            # neto que sobrevivia ao backend (jest, port-forward, navegador de teste) com a copia herdada
            # fazia a subida seguinte morrer antes do python, sem uma linha no log.
            $vbs = Join-Path $env:LOCALAPPDATA "hangar\$($t.Nome).vbs"
            $cmdLinha = if ($t.Nome -eq 'hangar-backend') { """$exe"" $($t.Args) --log ""$log""" }
                        else { "cmd /c """"$exe"" $($t.Args) > ""$log"" 2>&1""" }
            $linhaVbs = 'WScript.Quit CreateObject("WScript.Shell").Run("' + $cmdLinha.Replace('"', '""') + '", 0, True)'
            # O .vbs carrega o caminho do LOG, que fica em %LOCALAPPDATA% — ou seja, no perfil do
            # usuario, que pode ter acento no nome. Ver Escrever-Lancador.
            Escrever-Lancador $vbs ($linhaVbs + "`r`n") 'vbs' | Out-Null
            $acao = New-ScheduledTaskAction -Execute 'wscript.exe' `
                -Argument "`"$vbs`"" -WorkingDirectory $(if ($t.Pasta) { $t.Pasta } else { $t.Dir })
            $gatilho = New-ScheduledTaskTrigger -AtLogOn -User $contaTarefa
            # -Priority 4 = normal. Sem ele o Agendador usa 7 (abaixo do normal), herdado pelos
            # filhos: com a CPU cheia o backend demora mais que o limite da vigia e ela o derruba.
            $cfg = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries `
                        -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) `
                        -MultipleInstances IgnoreNew -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) `
                        -Priority 4
            # Instalacoes comuns antigas podem ter tarefas com dono Administradores.
            # So elas admitem reparo/reuso; no modo elevado, falha de registro interrompe.
            $reaproveitou = $false
            try {
                Register-ScheduledTask -TaskName $t.Nome -Action $acao -Trigger $gatilho `
                    -Settings $cfg -Principal $taskPrincipal -Force | Out-Null
            } catch {
                if ($script:installRunLevel -eq 'Highest') { throw }
                if (-not (Get-ScheduledTask -TaskName $t.Nome -ErrorAction SilentlyContinue)) { throw }
                # Reparo, uma vez: a tarefa e de quando alguem rodou o instalador como admin. Um
                # Unregister elevado (UAC) tira a tarefa velha e o registro volta a ser do usuario.
                # So interativo - no -Update pelo app nao ha quem confirme o UAC.
                if (-not $Update -and (Reparar-DonoTarefa $t.Nome)) {
                    Register-ScheduledTask -TaskName $t.Nome -Action $acao -Trigger $gatilho `
                        -Settings $cfg -Principal $taskPrincipal -Force | Out-Null
                    Ok "tarefa $($t.Nome) recriada como sua (antes era do Administrador)"
                    $reaproveitou = $false
                } else {
                $reaproveitou = $true
                Falta "sem permissao pra re-registrar $($t.Nome) - reaproveitando a tarefa existente ($_)"
                # A ressalva importa: a tarefa guarda o caminho do .vbs e o diretorio DENTRO dela,
                # entao a que sobrou aponta pro estado de quando foi registrada. Se o repo mudou de
                # lugar (ou o uv), reaproveitar sobe o caminho ANTIGO - e isso nao da pra consertar
                # sem elevacao.
                Nota "  ela ainda aponta pro caminho de quando foi registrada; se o repo mudou de lugar, so um re-registro conserta"
                Nota "  numa janela ELEVADA:  Unregister-ScheduledTask -TaskName $($t.Nome) -Confirm:`$false"
                Nota '  e depois rode este instalador de novo SEM elevacao (ele recria a tarefa com o seu usuario como dono)'
                }
            }
            $registered = Get-ScheduledTask -TaskName $t.Nome
            # As conferencias valem pro registro NOVO. A reaproveitada e a que sobrou de outra
            # execucao: a recuperacao dela foi pausada no passo 0 (RestartCount 0 ate o finally
            # repor), e um throw aqui pulava o Restart-HangarTask — codigo novo no disco, processo
            # velho na porta, e duas pendencias sem motivo na tela.
            if ($reaproveitou) {
                if ($registered.Principal.RunLevel -ne $script:installRunLevel -or $registered.Principal.LogonType -ne 'Interactive') {
                    Falta "a tarefa $($t.Nome) reaproveitada roda com permissao $($registered.Principal.RunLevel)/$($registered.Principal.LogonType), nao $script:installRunLevel/Interactive"
                    # Aviso, nao pendencia: nao da pra consertar sem UAC, e barrar a atualizacao
                    # por isso deixaria a maquina com codigo velho. Mas tem que chegar a tela.
                    Write-Host "##HANGAR-AVISO## a tarefa $($t.Nome) segue com permissao $($registered.Principal.RunLevel)/$($registered.Principal.LogonType); re-registre numa janela elevada"
                }
            } else {
                if ($registered.Principal.RunLevel -ne $script:installRunLevel -or $registered.Principal.LogonType -ne 'Interactive') {
                    throw "A tarefa $($t.Nome) nao manteve a permissao $script:installRunLevel e o logon interativo"
                }
                if ($registered.Settings.MultipleInstances -ne 'IgnoreNew' -or $registered.Settings.RestartCount -ne 999) {
                    throw "A tarefa $($t.Nome) nao manteve a protecao contra duplicacao e os reinicios automaticos"
                }
            }
            if ($registered.Settings.Priority -ne 4) {
                Falta "a tarefa $($t.Nome) ficou com prioridade $($registered.Settings.Priority), nao 4 (normal)"
            }
            # Registrar NAO inicia: o gatilho e "no logon", entao sem isto nada sobe ate o
            # proximo login e a pessoa abre o navegador numa porta morta logo apos instalar.
            # O equivalente no Linux (`systemctl --user enable --now`) liga na hora - o `--now`
            # e justamente esta metade, e ela tinha ficado de fora aqui.
            # As linhas hangar-tarefa: sao o diagnostico de um backend que nao sobe.
            Restart-HangarTask $t.Nome $t.Porta $t.Dir | ForEach-Object { Nota "$_" }
            $iniciou = $true
            if ($reaproveitou) { Ok "tarefa $($t.Nome) reaproveitada e reiniciada" } else { Ok "tarefa $($t.Nome) registrada e iniciada" }
        }
    } catch {
        Falha 'tarefas agendadas' "$_"
    }

    # Iniciar nao e subir: a tarefa ja morreu na largada por bug de codificacao, e o instalador
    # dizia "iniciada" e seguia. Confere a porta antes de afirmar qualquer coisa.
    # -State Listen e $portaBack, nao 8765 cravado. Sem o -State Listen um socket em TIME_WAIT do
    # processo que o Pare-Servico acabou de matar ja contava como "subiu", e o instalador declarava
    # sucesso apontando pro cadaver - o bug original (instancia velha) de volta, agora com uma
    # mensagem verde na frente afirmando o contrario.
    #
    # FORA do try acima: enquanto estava dentro, qualquer excecao no registro pulava esta checagem
    # inteira e `$subiu` ficava indefinido - o gate de install.ps1:1842 lia $false e somava a
    # pendencia 'backend no ar' com a porta ABERTA. Um "Acesso negado" no registro matava o restart
    # e a verificacao juntos, e a atualizacao falhava em silencio justamente no que importa.
    if ($iniciou) {
        # 40s, nao 15s: o boot medido nesta maquina e ~15s (comentario da vigia, mais abaixo), e o
        # caminho feliz sai no primeiro acerto - o teto so paga quando o boot for mais lento (disco,
        # antivirus, primeira sincronizacao do uv). Achado IMPORTANTE da revisao final: com 15s, um
        # boot de 16s virava alarme falso, entrava em $pendencias e derrubava o instalador inteiro
        # (exit 1, bloco vermelho do hook dizendo "A ATUALIZACAO NAO RODOU") quando o backend so
        # estava alguns segundos atrasado.
        foreach ($i in 1..40) {
            if (Test-HangarPortOpen $portaBack) { $subiu = $true; break }
            Send-Alive 'backend-no-ar'
            Start-Sleep -Seconds 1
        }
        # Passados os 40s, "nao subiu" e "esta demorando" nao sao a mesma coisa, e o instalador
        # tratava as duas como falha: na PRIMEIRA subida o backend aplica os passos de atualizacao
        # e sincroniza o uv ANTES de abrir a porta, e ai o teto estoura com tudo indo bem (medido
        # em 29/08/2026: a mensagem saiu com o uvicorn subindo logo depois, `Uvicorn running on
        # http://0.0.0.0:8765` no log). Como isso vira pendencia, o instalador terminava em erro
        # por causa de alguns segundos de atraso — o mesmo estrago que ja tinha levado o teto de
        # 15s pra 40s.
        # Running comprova processo vivo, nao prontidao: acompanha o log enquanto a porta nao abre.
        if (-not $subiu) {
            $ociosoMax = 30
            $extraMax = 180
            # A escrita mais recente entre hangar-backend.log e os .N.log que o backend usa quando
            # aquele esta preso por um processo que sobrou: o tamanho de um nome so ficaria parado.
            $tamAnt = (Get-LogBackend).LastWriteTimeUtc
            $ocioso = 0
            $avisou = $false
            foreach ($i in 1..$extraMax) {
                if (Test-HangarPortOpen $portaBack) { $subiu = $true; break }
                Send-Alive 'backend-no-ar'
                $tam = (Get-LogBackend).LastWriteTimeUtc
                if ($tam -gt $tamAnt) {
                    if (-not $avisou) { Nota 'o backend ainda esta subindo (primeira subida faz passos de atualizacao)'; $avisou = $true }
                    $tamAnt = $tam
                    $ocioso = 0
                } else {
                    $ocioso++
                    if ($ocioso -ge $ociosoMax) { break }
                }
                Start-Sleep -Seconds 1
            }
            $esperou = 40 + $i
        }
        if ($subiu) {
            Ok "backend respondendo em 127.0.0.1:$portaBack"
        } else {
            Falta "o backend NAO subiu em ${esperou}s (o log parou de crescer) - o app nao vai conectar"
            Nota "veja o porque:  Get-Content `"$((Get-LogBackend).FullName)`" -Tail 30"
        }
    } else {
        # Nao chegou nem a iniciar (o catch acima disparou antes do Start-ScheduledTask). Nao se
        # olha a porta aqui de proposito: o que estivesse escutando seria o processo ORFAO da
        # instalacao anterior, e chamar isso de "backend respondendo" e a mentira que este passo
        # inteiro existe pra nao contar. Fica sem $subiu -> a pendencia la embaixo e VERDADEIRA.
        Falta 'nenhuma tarefa chegou a ser iniciada - o que estiver na porta e a instancia ANTIGA'
    }
    Nota 'Log (inclui o QR de pareamento):'
    Nota "  $((Get-LogBackend).FullName)"
    Nota 'Remover depois: Unregister-ScheduledTask -TaskName hangar-backend'

    # O servidor travado e religado pelo proprio lancador: a tarefa hangar-vigia e o .vbs dela saem.
    # Sem permissao para tirar a tarefa (criada como administrador) o .vbs fica: sem ele o Windows
    # mostraria "arquivo de script nao encontrado" a cada disparo.
    $vigiaVbs = Join-Path $env:LOCALAPPDATA 'hangar\hangar-vigia.vbs'
    if (Get-ScheduledTask -TaskName 'hangar-vigia' -ErrorAction SilentlyContinue) {
        try {
            Unregister-ScheduledTask -TaskName 'hangar-vigia' -Confirm:$false -ErrorAction Stop
            Ok 'tarefa hangar-vigia removida (o lancador religa o servidor travado)'
        } catch {
            Falta "a tarefa hangar-vigia nao saiu ($_); numa janela ELEVADA: Unregister-ScheduledTask -TaskName hangar-vigia -Confirm:`$false"
        }
    }
    if (-not (Get-ScheduledTask -TaskName 'hangar-vigia' -ErrorAction SilentlyContinue)) {
        Remove-Item -LiteralPath $vigiaVbs -Force -ErrorAction SilentlyContinue
    }
} else {
    Nota 'pulado - rodando na mao, fechar o terminal derruba o backend'
}

# -- 7b/8 hangar-send + skills ---------------------------------------------------
# O hangar-send e o `hangar-server send`. Faltavam duas coisas no Windows, e sao estas que este
# passo resolve:
#   1. um lancador que o PowerShell enxergue, ja que o script nao tem extensao;
#   2. rodar o proprio install-hangar-send.sh - e ele quem cria o link, as skills e o bloco de
#      protocolo no ~/.claude/CLAUDE.md. Duplicar esse texto aqui daria duas fontes da verdade,
#      e a que diverge silenciosamente e sempre a copia.
Mark-ItemSince 'servicos' $antesServ 'inicio automatico'
# As faltas do 7b sao amarelas e nao entram na lista: o item segue esta marca, nao a contagem.
$sendOk = $true
# O motivo de cada falta do 7b, que vai na frase da pendencia do app (uma linha so).
$sendMotivos = @()
# Pronto = uma rota fora da saude responde sem o 503 da preparacao. O porteiro da subida vem antes do
# login: o pedido sem token ja mostra a preparacao, e o token nao precisa sair do .env.
# As linhas `<prefixo>:` da saida do registro, sem o prefixo: o motivo que vai na frase da pendencia.
function Get-PrefixedLines($saida, [string]$prefixo) {
    return @($saida | ForEach-Object { "$_" } | Where-Object { $_ -match "^${prefixo}:" } | ForEach-Object { ($_ -replace "^${prefixo}:\s*", '').Trim() })
}
function Wait-ServerReady([int]$port, [int]$Prazo) {
    $fim = (Get-Date).AddSeconds($Prazo)
    while ($true) {
        $status = 0
        try {
            $request = [Net.WebRequest]::Create("http://127.0.0.1:$port/api/status")
            $request.Proxy = $null
            $request.Timeout = 5000
            $response = $request.GetResponse()
            $status = [int]$response.StatusCode
            $response.Close()
        } catch {
            # O 401 e o 503 chegam como excecao; a WebException vem embrulhada pela chamada de metodo.
            $e = $_.Exception
            while ($e -and -not ($e -is [Net.WebException])) { $e = $e.InnerException }
            if ($e -and $e.Response) { $status = [int]$e.Response.StatusCode; $e.Response.Close() }
        }
        if ($status -ne 0 -and $status -ne 503) { return $true }
        if ((Get-Date) -ge $fim) { return $false }
        Send-Alive 'hangar-send'
        Start-Sleep -Seconds 1
    }
}
Titulo '7b/8 hangar-send (recado e pareamento entre sessoes)'
$bash = $null
if (Tem 'git') {
    # O git fica em ...\cmd\git.exe; o bash mora em ...\bin\bash.exe do mesmo Git for Windows.
    $gitDir = Split-Path -Parent (Split-Path -Parent (Get-Command git).Source)
    $cand = Join-Path $gitDir 'bin\bash.exe'
    if (Test-Path $cand) { $bash = $cand }
}
$binUsuario = Join-Path $HOME '.local\bin'
New-Item -ItemType Directory -Force -Path $binUsuario | Out-Null
# Atalhos em maquina migrada vao pelo current do perfil: o caminho real da versao seria podado.
$raizAtalhos = if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) { '%USERPROFILE%\.hangar\current' } else { $raiz }
# (2) lancador pro PowerShell: o hangar-send e o `hangar-server send`, chamado direto (sem o
# bash) pelo executavel que o scripts\hangar-server-lookup.cmd acha. A linha `rem` guarda o
# caminho do scripts\hangar-send entre aspas: plugins de terceiros o procuram no texto do atalho.
# Na maquina com pacote vai pela copia dos hooks: a versao anterior troca o lancador e nao tem o
# lookup.cmd, mas nao conhece a copia, e o atalho segue de pe na volta de versao. Sem a copia
# (instalacao nova, checkout) ou com CP_RUST_SERVER_BIN escolhido, a regra do lookup.cmd.
function Achar-Servidor([string]$quem, [string]$codigo) {
    $alvo = if ($quem) { " $quem" } else { '' }
    $lookup = "call `"$raizAtalhos\scripts\hangar-server-lookup.cmd`" `"$raizAtalhos`"$alvo || exit /b $codigo`r`n"
    if ($raizAtalhos -ne '%USERPROFILE%\.hangar\current') { return $lookup }
    return "set `"HANGAR_SERVER_BIN=%USERPROFILE%\.hangar\bin\hangar-hooks.exe`"`r`n" +
           "if defined CP_RUST_SERVER_BIN set `"HANGAR_SERVER_BIN=`"`r`n" +
           "if not exist `"%HANGAR_SERVER_BIN%`" (`r`n    $lookup)`r`n"
}
# O MCP `hangar` por stdio do `agy`, que so manda cabecalho fixo: o mcp_config.json grava este caminho.
# Nada pode sair no stdout antes do servidor: ele e o canal do MCP. Fica fora do ramo do Git Bash: so chama o
# executavel Rust, e a instalacao sem Git tambem precisa do MCP do agy.
$lancadorMcpStdio = Join-Path $binUsuario 'hangar-mcp-stdio.cmd'
$conteudoMcpStdio = "@echo off`r`n" +
                    "setlocal`r`n" +
                    (Achar-Servidor 'hangar-mcp-stdio' '1') +
                    "`"%HANGAR_SERVER_BIN%`" mcp-stdio --root `"$raizAtalhos`"`r`n" +
                    "exit /b %ERRORLEVEL%`r`n"
if (Escrever-Lancador $lancadorMcpStdio $conteudoMcpStdio 'cmd') { Ok "lancador hangar-mcp-stdio.cmd criado em $binUsuario" }
else { Ok 'lancador hangar-mcp-stdio.cmd ja atualizado' }

if (-not $bash) {
    Falta 'bash do Git for Windows nao encontrado - hangar-send fica de fora'
    $sendOk = $false
    $sendMotivos += 'bash do Git for Windows nao encontrado'
    Nota 'instale o Git e rode este instalador de novo'
} else {
    # Forma /c/... do mesmo diretorio, pra usar dentro do bash.
    $binMsys = ($binUsuario -replace '\\', '/') -replace '^([A-Za-z]):', '/$1'

    # A mesma raiz na forma /c/... dos atalhos do Git Bash.
    $shimRootMsys = $(if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) { Join-Path $HOME '.hangar\current' } else { $raiz }) -replace '\\', '/' -replace '^([A-Za-z]):', '/$1'
    $lancador = Join-Path $binUsuario 'hangar-send.cmd'
    $conteudo = "@echo off`r`n" +
                "setlocal`r`n" +
                "rem `"$raizAtalhos\scripts\hangar-send`"`r`n" +
                (Achar-Servidor '' '126') +
                "`"%HANGAR_SERVER_BIN%`" send --root `"$raizAtalhos`" %*`r`n" +
                "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancador $conteudo 'cmd') { Ok "lancador hangar-send.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-send.cmd ja atualizado' }

    # (2b) lancador pro hangar-conta (helper de contas do claude-conta): sem ele o claude-conta.ps1
    # falha com "hangar-conta nao e reconhecido" antes de abrir o Claude.
    # Direto no `hangar-server conta`: o scripts\hangar-conta e um atalho sh, que o cmd nao roda.
    $lancadorConta = Join-Path $binUsuario 'hangar-conta.cmd'
    $conteudoConta = "@echo off`r`n" +
                     "setlocal`r`n" +
                     (Achar-Servidor 'hangar-conta' '126') +
                     "`"%HANGAR_SERVER_BIN%`" conta %*`r`n" +
                     "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancadorConta $conteudoConta 'cmd') { Ok "lancador hangar-conta.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-conta.cmd ja atualizado' }

    # O diagnóstico usa o Rust mesmo com o serviço parado, sem depender do venv.
    $lancadorDoctor = Join-Path $binUsuario 'hangar-doctor.cmd'
    $conteudoDoctor = "@echo off`r`npowershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$raizAtalhos\scripts\hangar-server-command.ps1`" doctor --backend `"$raizAtalhos\backend`" %*`r`n"
    if (Escrever-Lancador $lancadorDoctor $conteudoDoctor 'cmd') { Ok "lançador hangar-doctor.cmd criado em $binUsuario" }
    else { Ok 'lançador hangar-doctor.cmd já atualizado' }

    # (2c) lancador pro hangar-engine (motores de modelo). Sem ele o backend monta o comando do pane
    # como `hangar-engine --exec <motor> -- claude ...`, o pane morre no ato e o `tmux new-session`
    # devolve 0 assim mesmo: medido nesta VM, rc=0 na criacao e 3s depois a sessao ja nao existe.
    # O app reportava "sessao criada" e ela sumia calada. Hoje o backend recusa alto quando este
    # lancador falta (registry._exigir_cp_engine) — este bloco e o outro lado do conserto, o que
    # faz o motor de fato FUNCIONAR no Windows.
    # O lançador resolve o executável Rust sem depender do Python ou do serviço.
    $lancadorEngine = Join-Path $binUsuario 'hangar-engine.cmd'
    $conteudoEngine = "@echo off`r`n" +
                      "call `"$raizAtalhos\scripts\hangar-engine.cmd`" %*`r`n"
    if (Escrever-Lancador $lancadorEngine $conteudoEngine 'cmd') { Ok "lancador hangar-engine.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-engine.cmd ja atualizado' }

    # (2d) lancador pro hangar-preview (navegador embutido da sessao). Sem ele o script fica
    # invisivel pro PowerShell e pro cmd: ele nao tem extensao, entao o PowerShell ACHA o arquivo
    # (Get-Command devolve Application) e executar nao produz nada, com $LASTEXITCODE VAZIO - falha
    # muda, pior que o "nao e reconhecido" do cmd.
    # Direto no `hangar-server preview`, como o hangar-send.cmd: o scripts\hangar-preview e um atalho sh.
    # O PATH na frente fica: `objetivo` e `confere` chamam o node.
    $lancadorPreview = Join-Path $binUsuario 'hangar-preview.cmd'
    $conteudoPreview = "@echo off`r`n" +
                       "setlocal`r`n" +
                       "set `"PATH=%USERPROFILE%\.local\bin;%PATH%`"`r`n" +
                       (Achar-Servidor 'hangar-preview' '126') +
                       "`"%HANGAR_SERVER_BIN%`" preview --root `"$raizAtalhos`" %*`r`n" +
                       "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancadorPreview $conteudoPreview 'cmd') { Ok "lancador hangar-preview.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-preview.cmd ja atualizado' }

    # `folha` (grade de prints) tambem e atalho sh sem extensao: mesmo motivo do hangar-preview.
    $lancadorFolha = Join-Path $binUsuario 'folha.cmd'
    $conteudoFolha = "@echo off`r`n" +
                     "setlocal`r`n" +
                     (Achar-Servidor 'folha' '126') +
                     "`"%HANGAR_SERVER_BIN%`" folha %*`r`n" +
                     "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancadorFolha $conteudoFolha 'cmd') { Ok "lancador folha.cmd criado em $binUsuario" }
    else { Ok 'lancador folha.cmd ja atualizado' }

    # `hangar-bench` (bancada de agentes) tambem e atalho sh sem extensao: mesmo motivo do hangar-preview.
    $lancadorBench = Join-Path $binUsuario 'hangar-bench.cmd'
    $conteudoBench = "@echo off`r`n" +
                     "setlocal`r`n" +
                     (Achar-Servidor 'hangar-bench' '126') +
                     "`"%HANGAR_SERVER_BIN%`" bench %*`r`n" +
                     "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancadorBench $conteudoBench 'cmd') { Ok "lancador hangar-bench.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-bench.cmd ja atualizado' }

    # headersHelper do MCP `hangar`: o Claude Code executa o caminho gravado no .claude.json, e o
    # shim sem extensao nao roda no Windows - sem cabecalho o backend da 401 e o MCP cai no OAuth.
    # Direto no `hangar-server mcp-headers`, sem o bash.
    $lancadorMcp = Join-Path $binUsuario 'hangar-mcp-headers.cmd'
    $conteudoMcp = "@echo off`r`n" +
                   "setlocal`r`n" +
                   (Achar-Servidor 'hangar-mcp-headers' '1') +
                   "`"%HANGAR_SERVER_BIN%`" mcp-headers --root `"$raizAtalhos`"`r`n" +
                   "exit /b %ERRORLEVEL%`r`n"
    if (Escrever-Lancador $lancadorMcp $conteudoMcp 'cmd') { Ok "lancador hangar-mcp-headers.cmd criado em $binUsuario" }
    else { Ok 'lancador hangar-mcp-headers.cmd ja atualizado' }

    # (2e) lancadores do Codex. O `hangar-codex-tui` e o COMANDO do pane de toda sessao Codex, e o
    # backend o procura com `shutil.which` (registry._exigir_lancador_codex). No Windows o `which`
    # so acha o que casa PATHEXT (.COM;.EXE;.BAT;.CMD;...), entao arquivo SEM extensao nunca e
    # achado por mais que ~/.local/bin esteja no PATH - medido: which('hangar-codex-tui')=None ao
    # lado de which('hangar-engine')=...CMD. Sem estes artefatos, criar sessao Codex devolve 400.
    # O `-tui` e o subcomando `codex-tui` do hangar-server; o `hangar-codex` e shell POSIX, pelo bash
    # do Git for Windows (como o hangar-mcp-headers). Nenhum dos dois precisa de Python.
    $servidorTui = if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) { '%USERPROFILE%\.hangar\current\bin\hangar-server.exe' } else { $servidorCheckout }
    if (-not $servidorTui) {
        Falta 'lancadores do Codex nao criados - hangar-server nao encontrado (ver acima)'
        $sendOk = $false
        $sendMotivos += 'lancadores do Codex nao criados: hangar-server nao encontrado'
    } else {
        $servidorTuiMsys = $(if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) { "$shimRootMsys/bin/hangar-server.exe" } else { ($servidorCheckout -replace '\\', '/') -replace '^([A-Za-z]):', '/$1' })
        # O -tui tambem pela copia dos hooks quando ela existe: o binario da versao anterior nao tem codex-tui.
        $tuiCmd = "`"$servidorTui`" codex-tui %*"
        $tuiSh = "exec '$servidorTuiMsys' codex-tui `"`$@`""
        if (Test-Path -LiteralPath (Join-Path $HOME '.hangar\current')) {
            $tuiCmd = "set `"HANGAR_TUI=%USERPROFILE%\.hangar\bin\hangar-hooks.exe`"`r`n" +
                      "if not exist `"%HANGAR_TUI%`" set `"HANGAR_TUI=$servidorTui`"`r`n" +
                      "`"%HANGAR_TUI%`" codex-tui %*"
            $tuiSh = "b=`"`$HOME/.hangar/bin/hangar-hooks.exe`"; [ -f `"`$b`" ] || b='$servidorTuiMsys'; exec `"`$b`" codex-tui `"`$@`""
        }
        $lancadoresCodex = @(
            @('hangar-codex-tui', $tuiCmd, $tuiSh),
            @('hangar-codex', "`"$bash`" `"$raizAtalhos\scripts\hangar-codex`" %*", "exec sh '$shimRootMsys/scripts/hangar-codex' `"`$@`"")
        )
        foreach ($par in $lancadoresCodex) {
            $nome, $linhaCmd, $linhaSh = $par
            $cmdPath = Join-Path $binUsuario "$nome.cmd"
            $corpo = "@echo off`r`n" +
                     "set `"PATH=%USERPROFILE%\.local\bin;%PATH%`"`r`n" +
                     "$linhaCmd`r`n"
            if (Escrever-Lancador $cmdPath $corpo 'cmd') { Ok "lancador $nome.cmd criado em $binUsuario" }
            else { Ok "lancador $nome.cmd ja atualizado" }
            # Shim sh pro Git Bash, mesma razao do hangar-send/hangar-preview: o `ln -s` de la COPIA.
            $shPath = Join-Path $binUsuario $nome
            $corpoSh = "#!/bin/sh`n" +
                       "# Gerado pelo instalador do hangar (install.ps1 / install-hangar-send.sh).`n" +
                       "PATH='$binMsys':`$PATH; export PATH`n" +
                       "$linhaSh`n"
            if (Escrever-Lancador $shPath $corpoSh 'sh') { Ok "$nome do ~/.local/bin aponta pro lancador" }
            else { Ok "$nome do ~/.local/bin ja atualizado" }
        }
    }

    # (3) PATH do usuario, pra `hangar-send` funcionar de qualquer terminal (e pro bash achar o shim).
    # O diretorio vai ANTES do WindowsApps: os hooks do Claude Code rodam no bash com o PATH do
    # usuario, sem os lancadores acima, e la o python3.exe da Store responderia no lugar do shim.
    $pathUsuario = [Environment]::GetEnvironmentVariable('Path', 'User')
    $lista = New-Object System.Collections.Generic.List[string]
    $entrou = $false
    foreach ($p in ($pathUsuario -split ';')) {
        if (-not $p -or $p.TrimEnd('\') -ieq $binUsuario.TrimEnd('\')) { continue }
        if (-not $entrou -and $p -like '*\Microsoft\WindowsApps*') { $lista.Add($binUsuario); $entrou = $true }
        $lista.Add($p)
    }
    if (-not $entrou) { $lista.Add($binUsuario) }
    $novo = $lista -join ';'
    if ($novo -ne $pathUsuario) {
        Grava-PathUsuario $novo
        Atualiza-Path
        Ok "$binUsuario no PATH do usuario, antes do atalho do Python da Microsoft Store"
        Nota 'Vale nos terminais NOVOS.'
    } else { Ok 'PATH do usuario ja tem o diretorio' }

    # (4) o instalador de verdade, rodado pelo bash: link, skills e o bloco do CLAUDE.md.
    # A saida NAO passa pelo Nativo aqui: ele engole tudo, e num passo que pode falhar por dez
    # motivos diferentes (link, permissao, caminho) a saida E o diagnostico. Medido: falhou uma
    # vez e a mensagem util tinha sido descartada, sobrando so "falhou".
    $rota = ($raiz -replace '\\', '/') -replace '^([A-Za-z]):', '/$1'
    # O servidor abre a porta antes de terminar a preparacao e, ate la, responde 503 server_starting em
    # toda rota fora da saude. Nessa preparacao ele grava o settings.json, o .claude.json, agents\ e
    # skills\, os mesmos arquivos deste registro: so a porta aberta nao basta. Sem servidor no ar ninguem
    # disputa os arquivos. Estourou o prazo: o registro segue e a pendencia fica.
    if ((Test-HangarPortOpen $portaBack) -and -not (Wait-ServerReady $portaBack 120)) {
        Falta 'o servidor nao terminou de subir em 120 s; o registro segue assim mesmo'
        $sendOk = $false
        $sendMotivos += 'o servidor nao terminou de subir em 120 s'
    }
    # ErrorActionPreference volta pra Continue AQUI: com 'Stop', qualquer linha de stderr do
    # script vira excecao terminante (mesma armadilha que a funcao Nativo existe pra evitar) -
    # e este passo QUER a stderr, e ela e o diagnostico.
    $anterior = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $oldWarns = if ($serverOldWarns) { '1' } else { '0' }
        $saida = & $bash '-lc' "export PATH='$binMsys':`$PATH; cd '$rota' && HANGAR_SERVER_OLD_WARNS=$oldWarns ./scripts/install-hangar-send.sh" 2>&1
    } finally { $ErrorActionPreference = $anterior }
    # 3: tudo rodou, mas algo ficou pulado (hangar-server anterior a este codigo, ou conta que o
    # registro pulou): pendencia, com as linhas que dizem o que foi.
    $sendRc = $LASTEXITCODE
    $linhasErro = @(Get-PrefixedLines $saida 'erro')
    if ($sendRc -eq 3) {
        Falta 'hangar-send + skills: parte ficou pendente:'
        $saida | Where-Object { "$_" -match '^(erro|aviso):' } | ForEach-Object { Nota "  $_" }
        $sendOk = $false
        if ($linhasErro.Count -eq 0) { $linhasErro = @(Get-PrefixedLines $saida 'aviso') }
        $sendMotivos += $linhasErro
    }
    if ($sendRc -eq 0 -or $sendRc -eq 3) {
        # O `ln -s` do Git Bash COPIA em vez de linkar, e o hangar-send se localiza pelo proprio
        # caminho: `dirname $(realpath $0)/../backend/.env`. Com a copia em ~/.local/bin, ele
        # procura o .env em ~/.local/backend/ - que nao existe, e o --list falha dizendo que nao
        # acha o backend. Substituimos a copia por um lancador que chama o script NO REPO com
        # caminho absoluto: dentro dele, $0 volta a ser o do repo e a busca acerta.
        $cpSendSh = Join-Path $binUsuario 'hangar-send'
        # PATH aqui TAMBEM, nao so no hangar-send.cmd: quem chama por este caminho e o Git Bash
        # (a ferramenta Bash de uma sessao Claude no Windows usa ele), e sem a precedencia o
        # python3 volta a ser o atalho da Microsoft Store. Os dois pontos de entrada precisam
        # da mesma garantia - consertar so um deles foi o que deixou o bug de pe.
        $corpoCp = "#!/bin/sh`n" +
                   "# Gerado pelo instalador do hangar (install.ps1 / install-hangar-send.sh).`n" +
                   "PATH='$binMsys':`$PATH; export PATH`n" +
                   "exec '$shimRootMsys/scripts/hangar-send' `"`$@`"`n"
        if (Escrever-Lancador $cpSendSh $corpoCp 'sh') {
            Ok 'hangar-send do ~/.local/bin aponta pro script do repo'
        }
        # Mesmo conserto pro hangar-preview: o atalho sh acha a raiz pelo lugar do ARQUIVO, e a
        # copia em ~/.local/bin procuraria o hangar-server e o .env em ~/.local/. Volta de versao poe
        # ali o script Node antigo, cujo shebang o sh nao honra: esse vai pelo node.
        $cpPreviewSh = Join-Path $binUsuario 'hangar-preview'
        $corpoPreview = "#!/bin/sh`n" +
                        "# Gerado pelo instalador do hangar (install.ps1 / install-hangar-send.sh).`n" +
                        "PATH='$binMsys':`$PATH; export PATH`n" +
                        "case `$(head -n 1 '$shimRootMsys/scripts/hangar-preview' 2>/dev/null) in *node*) exec node '$shimRootMsys/scripts/hangar-preview' `"`$@`" ;; esac`n" +
                        "exec '$shimRootMsys/scripts/hangar-preview' `"`$@`"`n"
        if (Escrever-Lancador $cpPreviewSh $corpoPreview 'sh') {
            Ok 'hangar-preview do ~/.local/bin aponta pro script do repo'
        }
        # E pro hangar-bench, pelo mesmo motivo (a raiz sai do lugar do arquivo).
        $cpBenchSh = Join-Path $binUsuario 'hangar-bench'
        $corpoBench = "#!/bin/sh`n" +
                      "# Gerado pelo instalador do hangar (install.ps1 / install-hangar-send.sh).`n" +
                      "PATH='$binMsys':`$PATH; export PATH`n" +
                      "exec '$shimRootMsys/scripts/hangar-bench' `"`$@`"`n"
        if (Escrever-Lancador $cpBenchSh $corpoBench 'sh') {
            Ok 'hangar-bench do ~/.local/bin aponta pro script do repo'
        }
        if ($sendRc -eq 0) { Ok 'hangar-send + skills instalados' }
        Nota 'teste (em terminal NOVO):  hangar-send --list'
    } else {
        Falta 'install-hangar-send.sh falhou:'
        $sendOk = $false
        $saida | Select-Object -Last 12 | ForEach-Object { Nota "  $_" }
        if ($linhasErro.Count -eq 0) { $linhasErro = @($saida | ForEach-Object { "$_".Trim() } | Where-Object { $_ } | Select-Object -Last 1) }
        $sendMotivos += "install-hangar-send.sh saiu com $sendRc"
        $sendMotivos += $linhasErro
        Nota "rodar na mao:  & '$bash' -lc 'cd $rota && ./scripts/install-hangar-send.sh'"
    }
}

if ($sendOk) { Mark-Item 'hangar-send' 'ok' 'sessoes conversam entre si' }
else {
    Mark-Item 'hangar-send' 'pendente' 'sessoes conversam entre si'
    $sendFrase = (@($sendMotivos | Where-Object { $_ } | Select-Object -First 5) -join '; ') -replace '[\r\n]+', ' '
    if ($App) { Add-AppPending $(if ($sendFrase) { "hangar-send: $sendFrase" } else { 'hangar-send' }) 'hangar-send' }
}

# -- Passos de atualizacao: marcar como ja feitos ----------------------------
# Uma instalacao do ZERO ja satisfaz todo passo de docs\atualizacoes\ -- eles existem pra levar uma
# maquina ANTIGA ate aqui. Sem esta marca, o primeiro Atualizar no app rodaria a historia inteira de
# passos, todos ja cumpridos por este instalador. No -Update NAO se marca nada: ali a maquina e
# justamente a antiga, e os passos precisam rodar. No pacote quem marca e o hangar-server, depois da
# checagem de fumaca (so com a instalacao no fim); no checkout e o mesmo comando, pela raiz dele.
if (-not $Update -and -not $pacote) {
    Titulo 'Passos de atualizacao'
    if ((Nativo $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File $serverCommand install-package --mark-steps --root $raiz) -eq 0) {
        Ok 'marcados como ja aplicados (instalacao nova)'
    } else {
        Falha 'passos de atualizacao' "nao foram marcados como aplicados - rode:  powershell -File scripts\hangar-server-command.ps1 install-package --mark-steps --root `"$raiz`""
    }
}

# -- 7c/8 Atualizar sozinho no proximo git pull ------------------------------
# Hook post-merge: roda depois de todo `git pull` bem-sucedido e re-aplica o que o pull NAO atualiza
# sozinho (wrapper, build do front, tarefa agendada, config do multiplexador). No Linux quem instala
# e o install.sh (bloco HOOK la); no Windows NINGUEM instalava -- o -Update existia e era documentado
# (ver o cabecalho deste arquivo), mas o gatilho nunca era criado, entao TODO pull deixava codigo novo
# com wrapper/front/tarefa velhos e nada avisava: so aplicava quem lembrasse de rodar `-Update` na mao.
# Medido nesta maquina: .git/hooks tinha so os .sample. O CORPO do hook ja era cross-platform (ele
# ramifica por `uname -s` e chama ESTE script no MINGW), entao faltava apenas a INSTALACAO.
# ponytail: o corpo vive em scripts/post-merge.hook, FONTE UNICA pros dois instaladores -- inline nos
# dois arquivos, as copias divergiriam, que e a familia de bug mais caro deste projeto.
Titulo '7c/8 Atualizar sozinho no proximo git pull'
$hookAlvo = "$raiz\.git\hooks\post-merge"
$hookFonte = "$raiz\scripts\post-merge.hook"
$hookMarca = 'hangar-post-merge-hook'
if ($Update) {
    # O proprio hook pode ser quem esta chamando: nao se reinstala no meio da propria execucao.
    Nota 'pulado no -Update (o hook pode ser o proprio chamador)'
} elseif ($pacote) {
    Ok 'o pacote se atualiza pelo Atualizar do app, sem git pull'
} elseif (-not (Test-Path "$raiz\.git")) {
    Falta 'sem .git (copia sem historico?) - hook de atualizacao indisponivel'
} elseif (-not (Test-Path $hookFonte)) {
    Falta 'scripts\post-merge.hook nao encontrado - hook nao instalado'
} elseif ((Test-Path $hookAlvo) -and (Select-String -Path $hookAlvo -Pattern $hookMarca -Quiet)) {
    Ok 'hook de atualizacao ja instalado'
    Nota "desligar:  del `"$hookAlvo`""
} elseif (Test-Path $hookAlvo) {
    # Hook de terceiro (do usuario ou de outra ferramenta): nunca sobrescrever.
    Falta 'ja existe um .git\hooks\post-merge que nao e nosso - nao vou mexer nele'
    Nota 'pra somar, acrescente a linha:  powershell -ExecutionPolicy Bypass -File install.ps1 -Update'
} else {
    Nota 'Ele so roda no pull, que e voce quem da. Nada nele pede senha.'
    if (Pergunte "Deixar o proximo 'git pull' ja se atualizar sozinho?") {
        # LF e SEM BOM, obrigatorio: o bash do Git le o shebang literalmente, entao CRLF vira
        # "#!/usr/bin/env bash\r" -> "bad interpreter", e um BOM antes do #! quebra igual. Set-Content
        # e Out-File do PS 5.1 produzem CRLF (e utf8 COM BOM), por isso a escrita vai pelo .NET.
        # O .gitattributes ja forca LF no arquivo do repo; a normalizacao aqui cobre checkout antigo.
        $hookTexto = ([System.IO.File]::ReadAllText($hookFonte)) -replace "`r`n", "`n"
        New-Item -ItemType Directory -Force -Path (Split-Path $hookAlvo) | Out-Null
        [System.IO.File]::WriteAllText($hookAlvo, $hookTexto, (New-Object System.Text.UTF8Encoding($false)))
        # Confere o RESULTADO em vez de confiar na escrita: hook com CRLF/BOM falha CALADO no pull
        # (o git nem reclama), e reportar "instalei" sem verificar e o erro que este projeto pagou
        # caro em outros caminhos. Deu ruim -> remove, pra nao deixar hook quebrado no lugar.
        $hb = [System.IO.File]::ReadAllBytes($hookAlvo)
        $temBom = ($hb.Length -ge 3 -and $hb[0] -eq 0xEF -and $hb[1] -eq 0xBB -and $hb[2] -eq 0xBF)
        $temCr = ($hb -contains 0x0D)
        if ($temBom -or $temCr) {
            Erro "hook gravado com $(if ($temBom) { 'BOM' } else { 'CRLF' }) - o bash do Git recusaria; removido"
            Remove-Item $hookAlvo -Force
            Add-AppPending 'hook post-merge' 'outro'
        } else {
            Ok "hook instalado - o proximo 'git pull' ja se atualiza sozinho"
            Nota "desligar:  del `"$hookAlvo`""
        }
    } else {
        Nota 'pulado - depois de um git pull, rode:  powershell -ExecutionPolicy Bypass -File install.ps1 -Update'
    }
}

# O backend antigo pode ter subido um servidor do psmux sem a correcao antes de reiniciar no 7/8.
if ($script:psmuxConsole -eq 'fazer' -and -not $script:faltaRodaPsmux -and (Psmux-Antigos)) {
    if (-not (Psmux-Encerrar-Antigos)) {
        Falta 'roda do mouse: um servidor antigo do psmux voltou e nao encerrou; reinicie o Windows para valer'
        Add-AppPending 'roda do mouse (psmux)' 'outro'
    }
}

# -- 8/8 Checagem de fumaca --------------------------------------------------
# Ate aqui foi tudo instalacao. Este passo separa "instalou" de "funciona": o hangar-server que os
# atalhos e os hooks chamam precisa executar neste Windows.
Mark-Step 'instalar' 'ok'
Mark-Step 'final' 'fazendo'
Titulo '8/8 Checagem de fumaca'
$rc = Srv install-token
# Binario antigo sem o subcomando: a checagem nao rodou, e o item fica pendente, nunca ok.
$smokeSkipped = $false
if ($rc -ne 0) {
    if (-not (ServerTooOld $rc 'checagem do hangar-server' 'install-token')) {
        Pare 'o hangar-server nao executa neste Windows - sem ele os atalhos e os hooks param' @()
    }
    $smokeSkipped = $true
    Add-AppPending 'checagem do hangar-server (binario anterior a este codigo)' 'outro'
} else {
    Ok 'o hangar-server executa neste Windows'
}

# A orquestracao (skill orquestrar) ainda roda no python3 da maquina, ate o PR dela; sem um 3.10 ou
# mais novo ela nao roda. So aviso: o resto do Hangar nao usa Python. O python3 da Loja (WindowsApps)
# nao conta e nem e executado: ele abre a Loja.
if (Test-Path -LiteralPath (Join-Path $HOME '.claude\skills\orquestrar')) {
    $orqPython = Get-Command python3, python -CommandType Application -All -ErrorAction SilentlyContinue |
        Where-Object { $_.Source -notlike '*\WindowsApps\*' } | Select-Object -First 1
    $orqPythonVersion = ''
    $pythonTravou = $false
    if ($orqPython) {
        $rPython = Nativo-ComPrazo 30 $orqPython.Source '--version'
        $pythonTravou = ($null -eq $rPython.Rc)
        if ($pythonTravou) {
            Falta "o $($orqPython.Source) nao respondeu ao --version em 30s; parei o comando"
            Write-Host '##HANGAR-AVISO## o python3 nao respondeu em 30s; a orquestracao pode nao rodar'
        }
        $orqPythonVersion = $rPython.Saida | Out-String
    }
    if (-not $pythonTravou -and -not ($orqPythonVersion -match 'Python 3\.(\d+)' -and [int]$Matches[1] -ge 10)) {
        Falta 'a orquestracao (skill orquestrar) precisa de um python3 3.10 ou mais novo ate o PR dela; sem ele ela nao roda. O resto do Hangar nao usa Python.'
    }
}
if ($smokeSkipped) { Mark-Item 'backend-importa' 'pendente' 'as ferramentas abrem' }
else { Mark-Item 'backend-importa' 'ok' 'as ferramentas abrem' }

# Sobra de rodada anterior: o kill pode demorar, entao limpa antes de contar de novo.
# Sem servidor do psmux ainda (instalacao nova) o list-sessions avisa no stderr, que nao casa com o filtro.
$antigas = (Tmux-ComPrazo list-sessions -F '#{session_name}').Saida | Where-Object { $_ -like 'cp-fumaca-*' }
# A sessao que pode sobrar e a do comando que travou; travado no list-sessions, nenhuma.
$sobra = $null
foreach ($velha in $antigas) {
    Tmux-ComPrazo kill-session -t "=$velha" | Out-Null
    if ($script:tmuxTravou) { $sobra = $velha; break }
}

$sessao = "cp-fumaca-$PID"
if (-not $script:tmuxTravou) { $sobra = $sessao }
$rcSessao = (Tmux-ComPrazo new-session -d -s $sessao -c $env:TEMP 'cmd').Rc
if ($script:tmuxTravou) {
    # Sem o '=': o kill-session do psmux nao honra a busca exata.
    if ($sobra) { Nota "se sobrar a sessao de teste, limpar na mao:  tmux kill-session -t $sobra" }
} else {
    if ($rcSessao -ne 0) {
        Pare 'o psmux nao criou uma sessao de teste - o app nao vai abrir sessao' @()
    }
    Ok 'o multiplexador cria sessao'
    Mark-Item 'multiplexador' 'ok' 'sessoes abrem e fecham'

    # Matar e testado SEPARADO de criar, porque medido no psmux 3.3.7 eles falham separado: o
    # kill-session responde "session still present after 5s" com um `cmd` interativo no pane, enquanto
    # a criacao funciona. Isso importa alem do instalador - o botao de apagar sessao do app chama
    # exatamente este comando, e sessao que nao morre vira zumbi na lista.
    Tmux-ComPrazo kill-session -t "=$sessao" | Out-Null
    $morreu = $false
    foreach ($i in 1..15) {
        $rcHas = (Tmux-ComPrazo has-session -t "=$sessao").Rc
        if ($script:tmuxTravou) { break }
        if ($rcHas -ne 0) { $morreu = $true; break }
        Start-Sleep -Seconds 1
    }
    if (-not $morreu -and -not $script:tmuxTravou) {
        # O kill-session do psmux nao derruba o pane. Como a sessao e NOSSA e sabemos o pane_pid,
        # matamos o processo direto - sem `tmux kill-server`, que levaria junto as sessoes do usuario.
        # Limpar o proprio lixo e obrigacao do teste; deixar isso pra pessoa e transferir trabalho.
        $pids = (Tmux-ComPrazo list-panes -t "=$sessao" -F '#{pane_pid}').Saida
        foreach ($pane in $pids) {
            if ($pane -match '^\d+$') { Stop-Process -Id $pane -Force -ErrorAction SilentlyContinue }
        }
        Start-Sleep -Seconds 2
        $rcHas = (Tmux-ComPrazo has-session -t "=$sessao").Rc
        $morreu = (-not $script:tmuxTravou -and $rcHas -ne 0)
        if ($morreu) { Nota 'kill-session nao funcionou; a sessao de teste foi encerrada pelo PID' }
    }
    if ($morreu) {
        Ok 'o multiplexador mata sessao'
    } else {
        # NAO aborta: tudo o que o app precisa pra FUNCIONAR ja passou. Mas tem que aparecer, porque
        # o sintoma no uso e sessao apagada que reaparece na lista.
        if (-not $script:tmuxTravou) { Falta "a sessao de teste '$sessao' nao morreu em 15s - apagar sessao pelo app pode deixar zumbi" }
        Nota "limpar na mao:  tmux kill-session -t $sessao"
    }
}

# Instalacao do zero pelo pacote ja cumpre todo passo de docs\atualizacoes\: o hangar-server os
# registra como aplicados, so agora que a instalacao chegou ao fim. A saida fica visivel: ela avisa
# passo malformado.
if ($pacote -and -not $Update -and -not $pacoteNovo) {
    Nota 'instalacao que ja existia: nenhum passo de atualizacao marcado; os pendentes rodam no Atualizar do app'
} elseif ($pacote -and -not $Update) {
    $saidaPassos = & { $ErrorActionPreference = 'Continue'; & "$raiz\bin\hangar-server.exe" install-package --mark-steps 2>&1 } | ForEach-Object { "$_" }
    $rcPassos = $LASTEXITCODE
    foreach ($l in $saidaPassos) { Nota $l }
    if ($rcPassos -eq 0) {
        Ok 'passos de atualizacao marcados como ja aplicados (instalacao nova)'
        # O marcador do bootstrap so sai com os passos marcados: falhou, a proxima execucao tenta de novo.
        $marcadorNovo = Join-Path $HOME '.hangar\fresh-package'
        # Sobrando, a proxima execucao marcaria como aplicados passos que ainda estao pendentes.
        try { if (Test-Path -LiteralPath $marcadorNovo) { Remove-Item -LiteralPath $marcadorNovo -Force -ErrorAction Stop } }
        catch { Falha 'marcador de instalacao nova' "nao consegui apagar $marcadorNovo - apague-o antes de rodar o instalador de novo" }
    }
    else { Falha 'passos de atualizacao' 'nao foram marcados como aplicados - rode:  ~\.hangar\current\bin\hangar-server.exe install-package --mark-steps' }
}

# -- Confere e entrega o acesso -----------------------------------------------
# CONFERE, nao anuncia — mesma regra do `Pronto` condicional. So quando ha tarefa registrada: quem
# recusou o passo 7 nao deve esperar 20s por algo que ninguem pediu pra subir.
# Nao repete o poll: $subiu ja e o resultado do mesmo `Test-HangarPortOpen $portaBack` la em cima
# (lista de portas, com a saude do hangar-server quando ela vem vazia), so mesmo $registrou/$jaAgendado - um
# segundo loop pagaria os mesmos ate ~40s de novo e imprimiria uma segunda mensagem (Ok/Erro) sobre o
# MESMO fato que o Ok/Falta de la em cima ja anunciou. $subiu so alimentava a tela; aqui ele passa
# a alimentar $pendencias tambem, que e o que falta pro gate do fim do script barrar de verdade.
$vivo = $false
if ($jaAgendado -or $registrou) {
    $vivo = $subiu
    if (-not $vivo) {
        if ($iniciou) { Falha 'backend no ar' "a porta $portaBack nao abriu depois do reinicio (veja $((Get-LogBackend).FullName))" }
        else { Falha 'backend no ar' 'nenhuma tarefa chegou a ser reiniciada; o processo na porta e o ANTERIOR' }
    }
}
if ($jaAgendado -or $registrou) {
    if ($vivo) { Mark-Item 'backend-no-ar' 'ok' 'servidor respondendo' }
    else { Mark-Item 'backend-no-ar' 'falhou' 'servidor respondendo' }
}

# O QR saiu daqui: hoje ele e desenhado UMA vez, na tela final, junto do "o que fazer agora".
# Nunca no -Update: ele roda do hook post-merge, e um `git pull` que abre janela de navegador e
# hostil. try/catch porque $ErrorActionPreference='Stop' (install.ps1:24) transformaria "sem
# navegador padrao" em aborto do ultimo passo.
# No -App o proprio app ja esta aberto e conecta sozinho.
if ($vivo -and -not $Update -and -not $App) {
    # Com o TOKEN na URL, o mesmo mecanismo do QR: o app le o `?token=`, grava a credencial (e o
    # cookie cp_token que o SSE usa) e APAGA o parametro do historico da aba. Sem isto o instalador
    # abria a tela de login e mandava digitar na mao um token de 48 caracteres no proprio PC onde
    # ele acabou de ser gerado.
    #
    # O token continua OBRIGATORIO em todo acesso, inclusive no loopback: nao ha isencao por IP e
    # nao e isso que este bloco faz. O motivo de nao ter isencao esta em auth.py — este backend cria
    # sessao que roda comando na maquina, e QUALQUER pagina aberta no navegador consegue falar com
    # 127.0.0.1. O que muda aqui e so a conveniencia de nao digitar no PC; o celular segue digitando
    # (ou lendo o QR).
    $tokenAgora = Token-Do-Env
    $base = if ($script:cpPublicUrl) { $script:cpPublicUrl } else { "http://127.0.0.1:$portaBack" }
    $abrir = if ($tokenAgora) { "$base/?token=$([uri]::EscapeDataString($tokenAgora))" } else { $base }
    Pausa-Log   # a URL de fallback carrega o token
    # O app nativo; o navegador so como reserva. O nativo ja nasce conectado (o install-native.ps1
    # grava a conexao com o token), e a tela de login do navegador guarda o `?token=` igual ao QR.
    $abriuApp = $false
    $nativoExe = Join-Path $env:LOCALAPPDATA 'Programs\Hangar\Hangar.exe'
    if (Test-Path $nativoExe) {
        try {
            $procApp = Start-Process -FilePath $nativoExe -PassThru
            # Lancar nao prova que abriu: um crash na largada sai depois.
            Start-Sleep 2
            if ($procApp -and -not $procApp.HasExited) { $abriuApp = $true; Retoma-Log; Ok 'abri o app Hangar' }
            else { Nota 'o app nativo fechou logo ao abrir; abrindo no navegador' }
        } catch { Nota "nao consegui abrir o app nativo: $($_.Exception.Message)" }
    }
    if (-not $abriuApp) {
        try { Start-Process $abrir | Out-Null; Retoma-Log; Ok "abri $base no navegador (ja autenticado)" }
        catch { Nota "abra na mao: $abrir"; Retoma-Log }
    }
}

# -- Fim ---------------------------------------------------------------------
# `Pronto` SO quando nada falhou. Antes, um passo com X no meio ainda terminava com 'Pronto' e o
# texto de boas-vindas abaixo — e quem le a ultima linha acredita nela. Foi assim que o `npm ci`
# quebrado de 08/08/2026 passou por atualizacao bem-sucedida: o front velho ainda estava no ar
# servindo da memoria, entao nem a tela desmentia. Falha silenciosa e falha silenciosa em qualquer
# lugar, inclusive num instalador.
if ($pendencias.Count -gt 0) {
    Titulo "NAO terminou: $(($pendencias | Select-Object -Unique) -join ', ')"
    Mark-Step 'final' 'pendente'; $script:finalState = 'pendente'
    if ($App) {
        foreach ($p in ($pendencias | Select-Object -Unique)) {
            # A que passou pelo Add-AppPending ja saiu na hora.
            if ($script:pendingSent -and $script:pendingSent.ContainsKey($p)) { continue }
            $codigoPend = $script:pendingCodes[$p]
            if (-not $codigoPend) { $codigoPend = 'outro' }
            Write-Host "##HANGAR-PENDENCIA## $codigoPend $p"
        }
    }
    # Pendencia que entrou sem motivo ainda precisa chegar a tela do Atualizar.
    foreach ($p in ($pendencias | Select-Object -Unique)) {
        if ($p -notin $script:falhasMarcadas) { Write-Host "##HANGAR-FALHA## $p" }
    }
    Write-Host @"
  Um ou mais passos falharam e estao listados acima com X. O que ja estava no ar continua no ar —
  e e por isso que isto precisa ser dito alto: a tela pode seguir funcionando servindo o build
  ANTERIOR, e a instalacao parecer boa por horas, ate a proxima vez que o processo cair.

  Resolva o que esta na lista e rode de novo:  .\install.ps1 -Update
"@
    # A mesma pausa do fim feliz: sem ela, a janela aberta por duplo clique fecha no exit e
    # ninguem le o que faltou.
    Pausa-Fim
    Pausa-Log
    exit 1
}
Titulo 'Pronto'
Mark-Step 'final' 'ok'
$qrMostrado = $false
if ($script:Interativo -and -not $Update) {
    Pausa-Log   # a URL do QR carrega o token (a legenda quem escreve e o proprio hangar-server doctor)
    # Sem UTF-8 no console os blocos do QR viram '?' na codepage OEM; e o preference baixa pra
    # Continue porque qualquer linha no stderr viraria NativeCommandError com 'Stop'.
    $eapAnt = $ErrorActionPreference
    $encAnt = [Console]::OutputEncoding
    Push-Location (Join-Path $raiz 'backend')   # o .env e lido em caminho relativo
    try {
        $ErrorActionPreference = 'Continue'
        [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
        & (Join-Path $raiz 'scripts\hangar-server-command.ps1') doctor --backend (Join-Path $raiz 'backend') --qr
        # Exit 0 e a prova: com o preference em 'Continue' um hangar-server doctor que falha nao levanta nada,
        # e a tela final mandaria ler um QR que nunca foi desenhado.
        # 2 = o hangar-server doctor achou que nao ha terminal e so imprimiu a URL: nao ha QR a ler, e nao
        # ha nada a consertar - a tela final ja cai na linha "abra <url> e digite o token".
        if ($LASTEXITCODE -eq 0) { $qrMostrado = $true }
        elseif ($LASTEXITCODE -ne 2) { Falta "nao consegui desenhar o QR (hangar-server doctor saiu $LASTEXITCODE)" }
    } catch {
        Nota "nao consegui desenhar o QR: $_"
    } finally {
        if ($encAnt) { [Console]::OutputEncoding = $encAnt }
        $ErrorActionPreference = $eapAnt
        Pop-Location
    }
    Retoma-Log
}
# $cpPublicUrl vazio = "so nesta maquina" ou LAN sem IP: nos dois o unico endereco que existe e o
# loopback, e mandar o celular num IP que nao ha e o QR morto que este passo evita.
$urlCel = if ($script:cpPublicUrl) { $script:cpPublicUrl } else { "http://127.0.0.1:$portaBack" }
if ($qrMostrado) { $linha2 = "No celular: leia o QR acima (ou abra $urlCel e digite o token)." }
elseif ($script:cpPublicUrl) { $linha2 = "No celular: abra $urlCel e digite o token." }
else { $linha2 = "Neste PC: abra $urlCel. Pro celular entrar, veja 'acesso pelo celular' no guia." }
$primeiroAgente = @($todosAgentes | ForEach-Object { Programa-Agente $_ } | Where-Object { Tem $_ }) | Select-Object -First 1
if (-not $primeiroAgente) { $primeiroAgente = 'claude' }
Write-Host @"

  O QUE FAZER AGORA
   1. No PC: abra um terminal, digite  $primeiroAgente  e faca o login (so na primeira vez).
   2. $linha2
"@
if ($script:querTailscale -and -not $Update) { Write-Host '   3. No celular: instale o app Tailscale e entre com a MESMA conta do PC.' }
elseif ($script:accessChoice -eq 'connect' -and -not $Update -and -not $App) {
    Write-Host '   3. Fora de casa: no app, abra Configuracoes > Maquinas e acesso > Connect e ligue o Connect desta maquina.'
}
Write-Host @"
   Algo nao abriu?  hangar-doctor   (diz o que falta e como consertar)
   Log desta instalacao: $logInstall
   Guia completo: docs\USAGE.md
"@

# -- Resumo (o que a pessoa precisa ter na mao quando a janela fechar) --------
# A janela do instalador FECHA sozinha quando ele foi aberto com duplo clique ou por
# `irm ... | iex` num processo proprio, e ate aqui a unica copia do token era uma linha no meio da
# saida. Este bloco existe pra ser a ULTIMA coisa na tela: token, endereco local e endereco do
# Tailscale, os tres juntos.
$tokenFim = Token-Do-Env
Write-Host ""
Write-Host "  ---------------------------------------------------------------" -ForegroundColor Cyan
Write-Host "   RESUMO" -ForegroundColor Cyan
if ($tokenFim -and $App) {
    # O app ja conectou com ele; a saida vai para um arquivo que o relatorio de falha le.
    Write-Host "   token   : (em $envFile)"
} elseif ($tokenFim) {
    Pausa-Log   # o token nao entra no install.log; la fica so a linha mascarada abaixo
    Write-Host "   token   : " -NoNewline; Write-Host $tokenFim -ForegroundColor Yellow
    Write-Host "             (e o que voce digita no celular; fica em $envFile)"
    # Enquanto o transcript esta PAUSADO: com ele rodando o arquivo esta aberto pelo PowerShell.
    if ($script:temLog) { Add-Content -Path $logInstall -Value "   token   : (em $envFile)" }
    Retoma-Log
} else {
    Write-Host "   token   : nao consegui ler de $envFile - veja o passo 3/8 acima" -ForegroundColor Red
}
Write-Host "   local   : http://127.0.0.1:$portaBack"
if ($script:cpPublicUrl) { Write-Host "   celular : $($script:cpPublicUrl)" }
elseif ($script:accessChoice -eq 'connect' -and -not $App -and -not $Update) { Write-Host '   celular : fora de casa, ligue o Hangar Connect no app (Configuracoes > Maquinas e acesso)' }
else { Write-Host "   celular : nao publicado no Tailscale (passo 6/8 pulado ou 'so nesta maquina')" }
Write-Host "  ---------------------------------------------------------------" -ForegroundColor Cyan
Write-Host ""

# Pausa SO com console interativo: com o stdin vindo de um pipe (irm|iex chamado por outro
# processo, SSH, tarefa agendada) o Read-Host voltaria na hora e a pausa nao seguraria nada; e no
# -Update ela travaria um `git pull` esperando por uma tecla que ninguem vai apertar.
$script:finalState = 'ok'
Pausa-Fim
Pausa-Log
} catch {
    # -App: o erro sai antes da FIM, que tem de ser a ultima linha (sem o catch ele sairia depois).
    if (-not $App) { throw }
    # Com codigo e frase: sem eles a tela e o relatorio diziam "falha nao prevista".
    $motivo = $_.Exception.Message
    $codigo = $script:errorCode
    if (-not $codigo) { $codigo = 'inesperado'; $motivo = "$motivo (install.ps1 linha $($_.InvocationInfo.ScriptLineNumber))" }
    Write-Host "##HANGAR-ERRO## $codigo"
    Write-Host "##HANGAR-FALHA## $motivo"
    exit 1
} finally {
    # A trava de outra instalacao falha antes de a funcao existir, e ai nao ha o que liberar.
    try { if (Get-Command Liberar-Instalacao -ErrorAction SilentlyContinue) { Liberar-Instalacao } }
    catch {
        if (-not $App) { throw }
        Write-Host '##HANGAR-ERRO## inesperado'
        Write-Host "##HANGAR-FALHA## nao consegui liberar a instalacao: $($_.Exception.Message)"
        $script:finalState = 'falhou'
    }
    finally {
        # Ultima linha no -App: sem ela o app sabe que a instalacao foi interrompida.
        if ($App) {
            if ($script:finalState -eq 'falhou' -and $script:currentStep) { Write-Host "##HANGAR-PASSO## $($script:currentStep) falhou" }
            Write-Host "##HANGAR-FIM## $($script:finalState)"
        }
    }
}
