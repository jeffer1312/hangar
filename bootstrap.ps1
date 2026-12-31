# hangar - instalar numa linha so, no Windows.
#
#   irm https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.ps1 | iex
#
# Por padrao instala o PACOTE pronto do canal `latest`, sem git: baixa o hangar-server.exe da release
# `server-<canal>`, confere o sha256 pelo `server-latest.json` dela, roda o `install-package` dele (que
# poe o pacote em ~\.hangar\current) e depois o install.ps1 que vem dentro do pacote.
#
# Opcoes por variavel, definidas ANTES da linha acima (sob `irm | iex` nao existe argumento):
#
#   $env:CP_CANAL = 'beta'       canal de teste (`server-beta`/`package-beta`; pelo git, a branch beta)
#   $env:CP_DEV = '1'            instala pelo git como sempre foi (clona e roda o install.ps1 do
#                                checkout); a maquina fica em modo desenvolvedor quando a migracao
#                                para o pacote chegar
#   $env:CP_DESTINO = 'D:\hangar'  pasta do checkout; vale o git, como o CP_DEV (padrao: $HOME\hangar)
#
# Sistema sem pacote publicado segue pelo git, com o motivo na tela.
#
# O assistente do app nativo roda este arquivo por -File, e ai o param() abaixo recebe as opcoes e
# as repassa ao install.ps1. -Destino e a pasta do Hangar que o app encontrou, e vale o git como o
# CP_DESTINO:
#
#   powershell -ExecutionPolicy Bypass -File bootstrap.ps1 -Destino D:\hangar -App -Tailscale sim
#
# Sob `irm | iex` o script nao sabe o proprio caminho ($MyInvocation.MyCommand.Path vem vazio),
# entao nada aqui depende dele.
#
# Escrito pra Windows PowerShell 5.1 (o que vem no Windows), igual ao install.ps1: nada de
# operador ternario, `??` nem API de .NET Core.
#
# Este arquivo e ASCII puro e SEM BOM: o `irm` do 5.1 nao tira o BOM, e a primeira linha
# viraria "\uFEFF# ..." - que o iex tenta executar como comando.
#
# Instale num disco LOCAL. Numa pasta compartilhada por rede (`\\servidor\...`) o
# `backend\.env` e os binarios sao da maquina de origem: instalar de uma segunda quebra a
# instalacao da primeira.
#
# Sem [ValidateSet] no -Tailscale: sob `irm | iex` o param() vira declaracao de variavel, e o
# atributo recusa o valor vazio do padrao ("would no longer be valid"), derrubando o iex inteiro.
param(
    [string]$Destino,
    [switch]$App,
    [string]$Tailscale,
    [switch]$SemNativo,
    [string]$Agentes,
    [switch]$SoChecar,
    [switch]$Sim,
    [switch]$Avancado,
    [switch]$ConsertarRoda
)

$ErrorActionPreference = 'Stop'

# Senha do celular e auxiliar de administrador do app: so o install.ps1 as recebe, nao o git nem o winget.
$appEnv = @{}
foreach ($nome in @('HANGAR_TOKEN', 'HANGAR_ASKPASS', 'HANGAR_ASKPASS_CODE')) {
    $valor = [Environment]::GetEnvironmentVariable($nome)
    if ($valor) { $appEnv[$nome] = $valor }
    Remove-Item "Env:$nome" -ErrorAction SilentlyContinue
}
# So esta execucao diz ao install.ps1 que acabou de criar a instalacao: herdada, marcaria passos pendentes.
Remove-Item Env:HANGAR_FRESH_PACKAGE -ErrorAction SilentlyContinue

$repoUrl = 'https://github.com/jeffer1312/hangar.git'
$ramo    = 'main'
# HANGAR_RELEASE_BASE so existe para o teste servir releases falsas (file://).
$releases = if ($env:HANGAR_RELEASE_BASE) { $env:HANGAR_RELEASE_BASE.TrimEnd('/') } else { 'https://github.com/jeffer1312/hangar/releases/download' }
$canal = if ($env:CP_CANAL) { $env:CP_CANAL } else { 'latest' }
$dev = ($env:CP_DEV -eq '1')
# O USERPROFILE, e nao o $HOME: e a pasta que o hangar-server le.
$perfil = $env:USERPROFILE
$pacote = Join-Path $perfil '.hangar\current'
$marcadorNovo = Join-Path $perfil '.hangar\fresh-package'

function Titulo($m) { Write-Host "`n$m" -ForegroundColor Cyan }
function Ok($m)     { Write-Host "  ok  $m" -ForegroundColor Green }
function Nota($m)   { Write-Host "      $m" -ForegroundColor DarkGray }
function Erro($m)   { Write-Host "  X   $m" -ForegroundColor Red }
function Tem($cmd)  { return [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }

# O codigo vem antes da mensagem (o app troca o texto pela frase e pelo botao dele), e no -App a
# ultima linha diz ao assistente que parou aqui, antes do install.ps1. Sem codigo conhecido vale
# 'inesperado', e a FALHA leva a frase: sem as duas a tela dizia "falha nao prevista".
function Stop-Bootstrap($mensagem, $codigo) {
    if (-not $codigo) { $codigo = 'inesperado' }
    Write-Host "##HANGAR-ERRO## $codigo"
    Erro $mensagem
    Write-Host "##HANGAR-FALHA## $mensagem"
    if ($App) { Write-Host '##HANGAR-FIM## falhou' }
    exit 1
}
# Programa nativo com teto: devolve o codigo de saida, ou $null quando passou do prazo e a arvore dele
# foi morta (um MSI do winget pode abrir UAC escondido e esperar para sempre). A saida aparece no fim.
function Invoke-WithDeadline([int]$segundos, [string]$programa, [string]$argumentos) {
    $exe = Get-Command $programa -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $exe) { return -1 }
    $info = New-Object Diagnostics.ProcessStartInfo $exe.Source, $argumentos
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($info)
    $lerSaida = $p.StandardOutput.ReadToEndAsync()
    $lerErro = $p.StandardError.ReadToEndAsync()
    $rc = $null
    if ($p.WaitForExit($segundos * 1000)) { $rc = $p.ExitCode }
    else {
        $eap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try { & taskkill /PID $p.Id /T /F 2>&1 | Out-Null } finally { $ErrorActionPreference = $eap }
        Nota "$programa passou de $segundos s e foi parado"
    }
    foreach ($leitura in $lerSaida, $lerErro) {
        if (-not $leitura.Wait(2000)) { continue }
        # Sem a barra de progresso (blocos) e o giro: so as linhas com texto.
        $leitura.Result -split '\r?\n' | Where-Object { $_ -match '[A-Za-z]' -and $_ -notmatch '[\u2580-\u259F]' } | ForEach-Object { Nota $_.Trim() }
    }
    return $rc
}
# git sem esperar teclado nem janela de credencial (o repositorio e publico) e sem ficar parado numa
# conexao que nao anda: menos de 1 KB/s por 60 s desiste. Pelo ambiente (GIT_CONFIG_*), so nesta
# chamada: sob irm | iex o ambiente e o do terminal de quem rodou. O lowSpeed nao limita a duracao: o
# prazo total (1 h, um clone lento ainda cabe) mata a arvore do git. Devolve o codigo, $null no prazo.
function Invoke-GitNetwork([string[]]$gitArgs) {
    $vars = [ordered]@{
        GIT_TERMINAL_PROMPT = '0'; GIT_CONFIG_COUNT = '3'
        GIT_CONFIG_KEY_0 = 'http.lowSpeedLimit'; GIT_CONFIG_VALUE_0 = '1000'
        GIT_CONFIG_KEY_1 = 'http.lowSpeedTime'; GIT_CONFIG_VALUE_1 = '60'
        GIT_CONFIG_KEY_2 = 'credential.interactive'; GIT_CONFIG_VALUE_2 = 'never'
    }
    $antes = @{}
    foreach ($nome in $vars.Keys) {
        $antes[$nome] = [Environment]::GetEnvironmentVariable($nome)
        [Environment]::SetEnvironmentVariable($nome, $vars[$nome])
    }
    # Uma linha de comando so: caminho com espaco ou aspas vai entre aspas, como o argv do Windows espera.
    $linha = (@($gitArgs) | ForEach-Object {
        if ($_ -and $_ -notmatch '[\s"]') { $_ }
        else { '"' + (($_ -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"' }
    }) -join ' '
    try { return Invoke-WithDeadline 3600 git $linha }
    finally { foreach ($nome in $vars.Keys) { [Environment]::SetEnvironmentVariable($nome, $antes[$nome]) } }
}
# Codigo da falha de rede do git: sem internet, ou o prazo total que estourou ($null).
function Get-GitCode($rc) {
    $codigo = Get-NetworkCode
    if (-not $codigo -and $null -eq $rc) { $codigo = 'download-parado' }
    return $codigo
}
# 'sem-internet' quando o github.com nao responde; vazio = a falha e de outra coisa. Mesma conta do
# install.ps1, repetida porque aqui o repositorio ainda nao existe.
function Get-NetworkCode {
    $c = New-Object Net.Sockets.TcpClient
    try { if ($c.ConnectAsync('github.com', 443).Wait(10000)) { return '' } } catch { } finally { $c.Dispose() }
    return 'sem-internet'
}

function Atualiza-Path {
    # winget grava o PATH no registro, mas o PowerShell JA ABERTO segue com o antigo -> o git
    # recem-instalado "nao existe". Mesmo truque do install.ps1.
    # Expandir e ACRESCENTAR, nunca substituir: PATH gravado como REG_SZ volta com %SYSTEMROOT%
    # cru, e um %VAR% literal dentro de $env:Path nao resolve nada - substituir o PATH por isso
    # some com o proprio powershell.exe.
    $registro = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
                [Environment]::GetEnvironmentVariable('Path', 'User')
    $tudo = ($env:Path + ';' + [Environment]::ExpandEnvironmentVariables($registro)) -split ';' |
            Where-Object { $_ } | Select-Object -Unique
    $env:Path = $tudo -join ';'
}

if ($Tailscale -and @('sim', 'nao') -notcontains $Tailscale) { Stop-Bootstrap '-Tailscale aceita sim ou nao' }
if (@('latest', 'beta') -notcontains $canal) { Stop-Bootstrap "CP_CANAL aceita latest ou beta (veio: $canal)" }
if ($canal -eq 'beta') { $ramo = 'beta' }
# Uma pasta pedida (pelo app ou pelo CP_DESTINO) e um checkout: vale o git, como o CP_DEV.
$pelaPasta = [bool]($Destino -or $env:CP_DESTINO)
if (-not $Destino) { $Destino = $env:CP_DESTINO }
# $destino, abaixo, e o mesmo $Destino: o PowerShell nao diferencia caixa no nome.
if (-not $Destino) { $Destino = Join-Path $perfil 'hangar' }

# $true = o remoto desta pasta e o hangar. Checar o REMOTO, nao so a existencia da
# pasta: "tem um .git aqui" nao quer dizer que e este projeto, e dar pull no repo errado e pior
# que parar.
function EhEsteRepo($pasta) {
    if (-not (Test-Path (Join-Path $pasta '.git')) -or -not (Tem 'git')) { return $false }
    $url = & git -C $pasta remote get-url origin 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $url) { return $false }
    $url = ([string]$url).Trim().TrimEnd('/')
    if ($url.EndsWith('.git')) { $url = $url.Substring(0, $url.Length - 4) }
    return ($url -match 'github\.com[:/]jeffer1312/hangar$')
}

function Clona {
    Titulo "Clonando em $destino"
    $rc = Invoke-GitNetwork @('clone', '--branch', $ramo, $repoUrl, $destino)
    if ($rc -ne 0) { Stop-Bootstrap 'git clone falhou' (Get-GitCode $rc) }
    Ok 'clonado'
}

# Roda o install.ps1 de <pasta> com as opcoes de quem chamou; nao volta.
function Invoke-Installer($pasta) {
    Titulo 'Instalando'
    $instalador = Join-Path $pasta 'install.ps1'
    if (-not (Test-Path $instalador)) { Stop-Bootstrap "install.ps1 nao encontrado em $pasta" }
    Set-Location $pasta
    # O que o app (ou quem chamou por -File) pediu vai inteiro ao install.ps1.
    $repasse = @()
    if ($App)       { $repasse += '-App' }
    if ($Tailscale) { $repasse += @('-Tailscale', $Tailscale) }
    if ($SemNativo) { $repasse += '-SemNativo' }
    if ($Agentes)   { $repasse += @('-Agentes', $Agentes) }
    if ($SoChecar)  { $repasse += '-SoChecar' }
    if ($Sim)       { $repasse += '-Sim' }
    if ($Avancado)  { $repasse += '-Avancado' }
    if ($ConsertarRoda) { $repasse += '-ConsertarRoda' }
    # Num processo proprio com -ExecutionPolicy Bypass: sob `irm | iex` a politica desta sessao
    # pode ser Restricted, e ai um script EM ARQUIVO nao roda. O console e o mesmo, entao os
    # Read-Host do install.ps1 continuam perguntando a voce normalmente.
    # Pelo $PSHOME, nao pelo PATH: e o proprio host que esta rodando este texto. Sob pwsh 7 o
    # $PSHOME nao tem powershell.exe, e ai vale o caminho fixo do 5.1, que todo Windows tem.
    $ps = Join-Path $PSHOME 'powershell.exe'
    if (-not (Test-Path $ps)) { $ps = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" }
    foreach ($nome in $appEnv.Keys) { Set-Item "Env:$nome" $appEnv[$nome] }
    & $ps -NoProfile -ExecutionPolicy Bypass -File $instalador @repasse
    exit $LASTEXITCODE
}

# O instalador do pacote; com o marcador presente, a instalacao ainda nao marcou os passos de atualizacao
# (a conferencia nunca marca, e uma instalacao pode ter parado antes). Nao volta.
function Invoke-PackageInstaller {
    if (Test-Path -LiteralPath $marcadorNovo) { $env:HANGAR_FRESH_PACKAGE = '1' }
    Invoke-Installer $pacote
}

# O caminho pelo git: clona (ou atualiza) o checkout e roda o install.ps1 dele. Nao volta.
function Install-FromGit {
    if (Test-Path -LiteralPath (Join-Path $pacote 'manifest.json')) {
        # A tarefa segue chamando o pacote: o install.ps1 de um checkout por cima misturaria as versoes.
        Stop-Bootstrap 'esta maquina ja roda o Hangar pelo pacote; para usar um checkout: hangar-server dev-mode on <checkout>'
    }
    Atualiza-Path
    if (Tem 'git') {
        Ok 'git'
    } else {
        # Aqui o git nao e opcional como no install.ps1 (la ele so alimenta o painel de branch):
        # sem git nao ha como clonar, e nao ha o que instalar depois.
        if (-not (Tem 'winget')) {
            Nota 'https://git-scm.com/download/win - e rode esta linha de novo'
            Stop-Bootstrap 'sem git e sem winget - instale o "App Installer" pela Microsoft Store, ou o Git' 'sem-winget'
        }
        Write-Host '  .. instalando Git (Git.Git)'
        $rcGit = Invoke-WithDeadline 900 winget 'install --id Git.Git --exact --silent --accept-package-agreements --accept-source-agreements'
        Atualiza-Path
        if (-not (Tem 'git')) {
            $codigoGit = Get-NetworkCode
            if (-not $codigoGit) { $codigoGit = if ($null -eq $rcGit) { 'download-parado' } else { 'winget-falhou' } }
            Stop-Bootstrap 'o Git nao instalou - instale na mao e rode de novo' $codigoGit
        }
        Ok 'Git instalado'
    }

    if (-not (Test-Path $destino)) {
        Clona
    } elseif (EhEsteRepo $destino) {
        Ok "$destino ja e este repositorio - atualizando em vez de clonar"
        # No -App o merge nao roda o hook post-merge: ele faria um -Update inteiro, sem marcas, antes do
        # ##HANGAR-PROTOCOLO##; o install.ps1 -App logo abaixo ja faz o mesmo trabalho.
        $semHooks = @()
        if ($App) { $semHooks = @('-c', ('core.hooksPath=' + (Join-Path $env:TEMP 'hangar-sem-hooks'))) }
        # O pull em duas partes: so a rede (fetch) tem o prazo do git; o merge e local e o hook dele e o
        # install.ps1 -Update, cujos comandos ja tem prazo proprio.
        $rcFetch = Invoke-GitNetwork @('-C', $destino, 'fetch', 'origin', $ramo)
        $rcMerge = $null
        if ($rcFetch -eq 0) { & git @semHooks -C $destino merge --ff-only FETCH_HEAD; $rcMerge = $LASTEXITCODE }
        if ($rcMerge -ne 0) {
            # Mudanca local e o caso comum, e tem frase e botao proprios no app.
            $mudancas = $null
            if ($rcFetch -eq 0) { $mudancas = & git -C $destino status --porcelain --untracked-files=no 2>$null }
            if ($mudancas) { Stop-Bootstrap "git pull falhou em $destino (ha mudanca local) - resolva na mao e rode de novo" 'checkout-sujo' }
            Stop-Bootstrap "git pull falhou em $destino - resolva na mao e rode de novo" (Get-GitCode $rcFetch)
        }
        Ok 'atualizado'
    } elseif (Get-ChildItem -Force -LiteralPath $destino -ErrorAction SilentlyContinue) {
        Nota 'outro destino: $env:CP_DESTINO = "D:\hangar" e rode de novo'
        Stop-Bootstrap "$destino ja existe e NAO e o hangar - nao vou mexer no que e seu"
    } else {
        Clona   # pasta existe mas esta vazia: o git clona pra dentro dela
    }
    # A migracao para o pacote le esta marca e deixa a maquina em modo desenvolvedor.
    if ($dev) {
        New-Item -ItemType Directory -Force -Path (Join-Path $perfil '.hangar') | Out-Null
        [IO.File]::WriteAllText((Join-Path $perfil '.hangar\dev-requested'), '')
    }
    Invoke-Installer $destino
}

# Sistema sem pacote: o motivo na tela e o git.
function Install-WithoutPackage($motivo) {
    Titulo "Sem pacote: $motivo"
    Nota 'instalando pelo git'
    Install-FromGit
}

# Baixa <url> em <arquivo>. https nunca segue redirecionamento para http (o `--proto =https` do
# bootstrap.sh); file:// so serve ao teste.
# $segundos e o teto do download inteiro (o `--max-time` do curl), nao de cada leitura; 60 s
# sem receber nada tambem encerram. Com -Resume, continua o que ja estiver em $arquivo e mostra o andamento.
function Get-Download([string]$url, [string]$arquivo, [int]$segundos, [switch]$Resume) {
    $https = $url.StartsWith('https://')
    $prazo = [DateTime]::UtcNow.AddSeconds($segundos)
    $resta = { $ms = [int]($prazo - [DateTime]::UtcNow).TotalMilliseconds; if ($ms -le 0) { throw "o download passou de $segundos s" }; $ms }
    [long]$offset = if ($Resume) { Get-FileSize $arquivo } else { 0 }
    for ($salto = 0; $salto -lt 6; $salto++) {
        $req = [Net.WebRequest]::Create($url)
        # Proxy ou antivirus que examina o arquivo inteiro segura a resposta: ela espera mais que uma leitura.
        $req.Timeout = [Math]::Min((& $resta), 300000)
        if ($req -is [Net.HttpWebRequest]) {
            $req.AllowAutoRedirect = $false
            $req.ReadWriteTimeout = & $resta
            $req.UserAgent = 'hangar-bootstrap'
            if ($offset -gt 0) { $req.AddRange($offset) }
        }
        $resp = $null
        $partial = $false
        try {
            try { $resp = $req.GetResponse() }
            catch [Net.WebException] { $resp = $_.Exception.Response; if (-not $resp) { throw } }
            if ($resp -is [Net.HttpWebResponse]) {
                $status = [int]$resp.StatusCode
                if ($status -ge 300 -and $status -lt 400) {
                    $url = (New-Object Uri ((New-Object Uri $url), $resp.Headers['Location'])).AbsoluteUri
                    if ($https -and -not $url.StartsWith('https://')) { throw "redirecionamento para fora do https: $url" }
                    continue
                }
                if ($status -ge 400) { throw "HTTP $status" }
                $partial = ($status -eq 206)
            }
            [long]$received = if ($partial) { $offset } else { 0 }
            [long]$total = if ($resp.ContentLength -ge 0) { $received + $resp.ContentLength } else { -1 }
            $nextNote = [DateTime]::UtcNow.AddSeconds(30)
            $fluxo = $resp.GetResponseStream()
            try { $gravado = if ($partial) { [IO.File]::Open($arquivo, [IO.FileMode]::Append) } else { [IO.File]::Create($arquivo) } }
            catch { throw "nao consegui gravar em $($arquivo): $($_.Exception.Message)" }
            try {
                $buf = New-Object byte[] 65536
                while ($true) {
                    if ($fluxo.CanTimeout) { $fluxo.ReadTimeout = [Math]::Min((& $resta), 60000) }
                    $n = $fluxo.Read($buf, 0, $buf.Length)
                    if ($n -le 0) { break }
                    try { $gravado.Write($buf, 0, $n) }
                    catch {
                        $reason = "nao consegui gravar em $($arquivo): $($_.Exception.Message)"
                        # Com o disco cheio o Dispose falha de novo, e o erro dele taparia este.
                        try { $gravado.Dispose() } catch { }
                        throw $reason
                    }
                    $received += $n
                    if ($Resume -and [DateTime]::UtcNow -ge $nextNote) {
                        Nota "baixados $(Format-Received $received $total)"
                        $nextNote = [DateTime]::UtcNow.AddSeconds(30)
                    }
                    $null = & $resta
                }
                if ($received -lt $total) { throw "a conexao caiu em $(Format-Received $received $total)" }
                # O fim do arquivo so chega ao disco aqui.
                try { $gravado.Dispose() } catch { throw "nao consegui gravar em $($arquivo): $($_.Exception.Message)" }
            } finally { $gravado.Dispose(); $fluxo.Dispose() }
            return
        } finally { if ($resp) { $resp.Close() } }
    }
    throw "redirecionamentos demais em $url"
}

function Get-FileSize([string]$path) {
    if (Test-Path -LiteralPath $path) { return (Get-Item -LiteralPath $path).Length }
    return 0
}
function Format-Received([long]$received, [long]$total = -1) {
    $mb = [Math]::Floor($received / 1MB)
    if ($total -gt 0) { return "$mb de $([Math]::Ceiling($total / 1MB)) MB" }
    return "$mb MB"
}
# Arquivo grande em conexao lenta ou que cai: continua de onde parou, e so desiste depois de 3 tentativas
# seguidas sem receber nada ou no $deadline. Falha passageira que venceu sai como "parou em ...".
function Get-LargeDownload([string]$url, [string]$path, [DateTime]$deadline) {
    $stalls = 0
    while ($true) {
        $before = Get-FileSize $path
        try {
            Get-Download $url $path ([Math]::Max(1, [int]($deadline - [DateTime]::UtcNow).TotalSeconds)) -Resume
            return
        } catch {
            $reason = $_.Exception.Message
            # Recusa do servidor, disco e certificado se repetem iguais; o 404 passa, porque a publicacao
            # apaga o arquivo antes de subir o novo.
            if ($reason -match '^(HTTP 4(?!04|08|16|29)|nao consegui gravar|redirecionamento)' -or
                $_.Exception.GetBaseException() -is [Security.Authentication.AuthenticationException]) { throw $reason }
        }
        # 416: o que ja veio nao serve mais para continuar.
        if ($reason -eq 'HTTP 416') { Remove-Item -Force -LiteralPath $path -ErrorAction SilentlyContinue }
        $after = Get-FileSize $path
        if ($after -gt $before) { $stalls = 0 } else { $stalls++ }
        if ($stalls -ge 3 -or [DateTime]::UtcNow.AddSeconds(5) -ge $deadline) { throw "parou em $(Format-Received $after): $reason" }
        Nota "o download parou em $(Format-Received $after); tentando continuar"
        Start-Sleep -Seconds 3
    }
}
function Expand-Gzip([string]$source, [string]$target) {
    $in = [IO.File]::OpenRead($source)
    try {
        $gzip = New-Object IO.Compression.GZipStream $in, ([IO.Compression.CompressionMode]::Decompress)
        $out = [IO.File]::Create($target)
        try { $gzip.CopyTo($out) } finally { $out.Dispose(); $gzip.Dispose() }
    } finally { $in.Dispose() }
}

$jaInstalado = 'ja ha uma instalacao do Hangar nesta maquina: para atualizar, use o Atualizar do app; para seguir pelo git, rode com $env:CP_DEV = ''1'''

# O caminho pelo pacote. Nao volta.
function Install-FromPackage {
    # Re-rodar continua de onde parou: o pacote ja instalado roda o instalador dele de novo.
    if ((Test-Path -LiteralPath (Join-Path $pacote 'manifest.json')) -and -not (Test-Path -LiteralPath (Join-Path $pacote '.git'))) {
        Ok 'o Hangar ja esta instalado pelo pacote - rodando o instalador dele de novo (atualizar e pelo app)'
        Invoke-PackageInstaller
    }
    # Checkout instalado e nunca iniciado nao deixa tarefa nem anotacao para o install-package ver.
    if (EhEsteRepo $destino) { Stop-Bootstrap "o Hangar esta em $destino, pelo git; $jaInstalado" 'ja-instalado' }
    if ("$env:PROCESSOR_ARCHITEW6432$env:PROCESSOR_ARCHITECTURE" -notmatch 'AMD64') {
        Install-WithoutPackage "sem pacote para Windows $env:PROCESSOR_ARCHITECTURE"
    }
    $plat = 'windows-x86_64'

    Titulo "Baixando o Hangar (canal $canal)"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $url = "$releases/server-$canal"
    # Em ~\.hangar e nao no %TEMP%: o mesmo lugar do bootstrap.sh, e o hangar-server sai dali no fim.
    $cache = Join-Path $perfil '.hangar\cache'
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $tmp = Join-Path $cache ('bootstrap.' + [IO.Path]::GetRandomFileName())
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        # O indice antes do hangar-server: num canal sem pacote, a release server-<canal> pode ter um
        # binario de antes do `install-package`, que subiria como servidor em vez de dizer o motivo.
        $urlIndice = "$releases/package-$canal/package-$canal.json"
        try { Get-Download $urlIndice (Join-Path $tmp 'indice.json') 60 }
        catch {
            if ($_.Exception.Message -eq 'HTTP 404') { Install-WithoutPackage "o canal $canal ainda nao publica pacote ($urlIndice nao existe)" }
            Stop-Bootstrap "nao consegui ler $urlIndice ($($_.Exception.Message))" (Get-NetworkCode)
        }
        try { $indice = [IO.File]::ReadAllText((Join-Path $tmp 'indice.json')) | ConvertFrom-Json }
        catch { Stop-Bootstrap "o $urlIndice nao e JSON legivel: $($_.Exception.Message)" }
        if (-not ($indice.platforms -and $indice.platforms.PSObject.Properties[$plat])) {
            Install-WithoutPackage "o canal $canal nao tem pacote para $plat"
        }
        $exe = Join-Path $tmp 'hangar-server.exe'
        $deadline = [DateTime]::UtcNow.AddHours(1)
        for ($round = 1; ; $round++) {
            try { Get-Download "$url/server-latest.json" (Join-Path $tmp 'server-latest.json') 60 }
            catch { Stop-Bootstrap "nao consegui ler $url/server-latest.json ($($_.Exception.Message))" (Get-NetworkCode) }
            try { $manifesto = [IO.File]::ReadAllText((Join-Path $tmp 'server-latest.json')) | ConvertFrom-Json }
            catch { Stop-Bootstrap "o $url/server-latest.json nao e JSON legivel: $($_.Exception.Message)" }
            $entrada = $null
            if ($manifesto.files) { $entrada = $manifesto.files.PSObject.Properties["$plat/hangar-server"] }
            if (-not $entrada) { Install-WithoutPackage "a release server-$canal nao publica o hangar-server para $plat" }
            $nome = "$($entrada.Value.name)"
            $sha = "$($entrada.Value.sha256)".ToLower()
            if ($nome -notmatch '^[A-Za-z0-9._-]+$' -or $sha -notmatch '^[0-9a-f]{64}$') {
                Stop-Bootstrap "a release server-$canal tem o hangar-server para $plat, mas nao consegui ler o nome e o sha256 da entrada: $($entrada.Value | ConvertTo-Json -Compress)"
            }
            $gzipped = "$($entrada.Value.gzip)" -match '^[A-Za-z0-9._-]+$'
            if ($gzipped) { $nome = "$($entrada.Value.gzip)" }
            $download = if ($gzipped) { "$exe.gz" } else { $exe }
            try { Get-LargeDownload "$url/$nome" $download $deadline }
            catch {
                $reason = $_.Exception.Message
                $code = Get-NetworkCode
                if (-not $code -and $reason -like 'parou em *' -and $reason -notlike '*: HTTP 404') { $code = 'download-parado' }
                Stop-Bootstrap "o download de $nome falhou ($reason)" $code
            }
            $recebido = ''
            try {
                if ($gzipped) { Expand-Gzip $download $exe }
                $recebido = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLower()
            } catch {
                if ($_.Exception.GetBaseException() -is [IO.IOException]) { Stop-Bootstrap "nao consegui abrir o hangar-server em $($tmp): $($_.Exception.Message)" }
                $recebido = "ilegivel: $($_.Exception.Message)"
            }
            if ($recebido -eq $sha) { break }
            if ($round -ge 2) { Stop-Bootstrap "o hangar-server baixado nao confere com o publicado (sha256 $recebido, esperado $sha)" }
            # A release e reescrita a cada push, e o manifesto por ultimo: a espera cobre a troca em andamento.
            Nota 'o arquivo baixado nao confere com o publicado; baixando de novo'
            Remove-Item -Force -LiteralPath $download, $exe -ErrorAction SilentlyContinue
            Start-Sleep -Seconds 20
        }
        Ok 'hangar-server conferido (sha256)'

        Nota 'baixando e conferindo o pacote (pode levar alguns minutos)'
        # A saida aparece enquanto roda; a ultima linha e o motivo quando ele sai 3.
        $linhas = @(& { $ErrorActionPreference = 'Continue'; & $exe install-package --channel $canal --release-base $releases 2>&1 } |
                    ForEach-Object { $l = "$_"; Write-Host "  $l"; $l })
        $rc = $LASTEXITCODE
    } finally {
        Remove-Item -Recurse -Force -LiteralPath $tmp -ErrorAction SilentlyContinue
    }
    switch ($rc) {
        0 { }
        # 3 = o indice nao tem pacote para este sistema; a ultima linha e o motivo.
        3 { Install-WithoutPackage (@($linhas | Where-Object { "$_".Trim() }) | Select-Object -Last 1) }
        4 {
            $motivo = (@($linhas | Where-Object { "$_".Trim() }) | Select-Object -Last 1)
            Nota $jaInstalado
            if ($motivo) { Stop-Bootstrap $motivo 'ja-instalado' }
            Stop-Bootstrap $jaInstalado 'ja-instalado'
        }
        default { Stop-Bootstrap 'a instalacao do pacote parou (motivo acima)' }
    }
    # Instalacao criada agora: o marcador fica ate o install.ps1 marcar os passos como ja aplicados.
    [IO.File]::WriteAllText($marcadorNovo, '')
    Invoke-PackageInstaller
}

# Erro nao previsto (excecao com o Stop) tambem sai com codigo, frase e FIM: sem isto o app via o
# processo sumir sem motivo. As saidas previstas passam pelo Stop-Bootstrap, que nao volta.
try {
    Titulo 'hangar - instalacao em uma linha'
    if ($dev -or $pelaPasta) {
        Install-FromGit
    } else {
        Install-FromPackage
    }
} catch {
    Stop-Bootstrap "erro inesperado: $($_.Exception.Message) (linha $($_.InvocationInfo.ScriptLineNumber))" 'inesperado'
}
