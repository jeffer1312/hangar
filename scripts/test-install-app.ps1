# Testa as decisoes do modo -App do install.ps1 sem instalar nada: extrai as funcoes pelo AST e
# roda cada uma com dubles. Uso (Windows PowerShell 5.1):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-install-app.ps1
$ErrorActionPreference = 'Stop'
$installer = Join-Path (Split-Path -Parent $PSScriptRoot) 'install.ps1'
$tokens = $null
$parseErrors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($installer, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw ($parseErrors | Out-String) }

$script:falhas = 0
function Assert($condition, $message) {
    if ($condition) { [Console]::WriteLine("ok   $message") } else { [Console]::WriteLine("FAIL $message"); $script:falhas++ }
}
# Dubles: Write-Host vira lista (as marcas sao conferidas por linha) e nada pode esperar teclado.
$script:saida = New-Object 'System.Collections.Generic.List[string]'
function Write-Host { param([Parameter(Position = 0)]$Object, $ForegroundColor, [switch]$NoNewline) $script:saida.Add("$Object") }
function Read-Host { throw 'Read-Host chamado: o -App nao pode esperar teclado' }
function Limpa { $script:saida.Clear() }

foreach ($name in @('Nota', 'Ok', 'Falta', 'Erro', 'Pergunte-Mesmo', 'Pergunte', 'Eleva-E-Roda', 'Mark-Step', 'Add-AppPending',
                   'Nativo', 'Start-NativeProcess', 'Invoke-NativeLines', 'Send-ServeLink', 'Send-Alive', 'Start-ElevatedAsync')) {
    $def = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true)
    if (-not $def) { throw "Funcao ausente: $name" }
    . ([scriptblock]::Create($def.Extent.Text))
}

# Comando nativo linha a linha: repassa cada linha, devolve o codigo e, no prazo, mata a arvore
$App = $false
$script:linhasVistas = @()
$r = Invoke-NativeLines 30 cmd.exe @('/c', 'echo um& echo dois& exit 3') { param($l) $script:linhasVistas += $l.Trim() }
Assert ($r.Rc -eq 3 -and ($script:linhasVistas -join '|') -eq 'um|dois') "Invoke-NativeLines repassa as linhas e o codigo (veio: $($r.Rc) $($script:linhasVistas -join '|'))"
$inicio = Get-Date
$r = Invoke-NativeLines 2 cmd.exe @('/c', 'echo antes& ping -n 30 127.0.0.1 >nul& echo depois')
$segundos = ((Get-Date) - $inicio).TotalSeconds
Assert ($null -eq $r.Rc -and $segundos -lt 10) "Invoke-NativeLines: estouro do prazo devolve Rc nulo e nao espera o filho ($([int]$segundos)s)"
Assert (($r.Saida -contains 'antes') -and -not ($r.Saida -contains 'depois')) 'Invoke-NativeLines: a linha de antes do estouro chega, a de depois nao'

# Link do serve: so o login.tailscale.com, uma vez
$App = $true; $script:serveLink = ''; Limpa
Send-ServeLink 'To enable, visit: https://login.tailscale.com/f/serve?node=abc'
Send-ServeLink '         https://login.tailscale.com/f/serve?node=abc'
Send-ServeLink 'https://maquina.exemplo.ts.net/'
Assert (($script:saida -join '|') -eq '##HANGAR-LINK## tailscale-https https://login.tailscale.com/f/serve?node=abc') "LINK tailscale-https sai uma vez e so do login.tailscale.com (veio: $($script:saida -join '|'))"

# Parametros novos
$params = @{}
foreach ($p in $ast.ParamBlock.Parameters) { $params[$p.Name.VariablePath.UserPath] = $p }
Assert ($params.ContainsKey('App') -and $params['App'].StaticType -eq [switch]) 'install.ps1 aceita -App (switch)'
Assert ($params.ContainsKey('SemNativo') -and $params['SemNativo'].StaticType -eq [switch]) 'install.ps1 aceita -SemNativo (switch)'
$vs = @($params['Tailscale'].Attributes | Where-Object { $_.TypeName.Name -eq 'ValidateSet' })
Assert ($vs.Count -eq 1 -and (($vs[0].PositionalArguments | ForEach-Object { $_.Value }) -join ',') -eq 'sim,nao') '-Tailscale so aceita sim ou nao'

# Respostas pela tabela
$App = $true; $Sim = $false; $Avancado = $false; $script:Interativo = $false
Assert ((Pergunte-Mesmo 'Ligar o Modo Desenvolvedor?') -eq $true) '-App: Pergunte-Mesmo responde sim sem ler teclado'
Assert ((Pergunte 'Instalar (recomendado)?') -eq $true) '-App: Pergunte responde sim'
$App = $false
Assert ((Pergunte-Mesmo 'Ligar?') -eq $false) 'sem -App e sem terminal: Pergunte-Mesmo continua nao'
Assert ((Pergunte 'Instalar?') -eq $false) 'sem -App e sem terminal: Pergunte continua nao'

# UAC sem terminal
function EhAdmin { return $false }
$script:startCalls = 0
# O processo elevado responde ao WaitForExit; o $script:elevadoSai decide se ele sai a tempo.
$script:elevadoSai = $true
# O pid do elevado vai para a pasta do app: aqui uma pasta temporaria no lugar do LOCALAPPDATA.
$localAppDataReal = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path ([IO.Path]::GetTempPath()) ('hangar-teste-' + [guid]::NewGuid().ToString('N'))
$script:pidElevadoTeste = Join-Path $env:LOCALAPPDATA 'hangar\logs\privado\setup\elevado.pid'
$script:pidVisto = $null
# O lancador de verdade: o runspace devolve o processo vivo a esta thread, e com o handle lido o ExitCode vem
# preenchido. O mesmo Start-Process sem RunAs, para nao pedir UAC aqui.
$l = Start-ElevatedAsync 'cmd.exe' @('/c', 'ping -n 2 127.0.0.1 >nul& exit 3') 'param($e, $a) Start-Process $e -ArgumentList $a -PassThru -WindowStyle Hidden'
$pronto = $l.Async.AsyncWaitHandle.WaitOne(30000)
$p = @($l.Shell.EndInvoke($l.Async))[0]
$l.Shell.Runspace.Dispose(); $l.Shell.Dispose()
$null = $p.Handle
$null = $p.WaitForExit(30000)
Assert ($pronto -and $p.ExitCode -eq 3) "Start-ElevatedAsync devolve o processo do runspace com o codigo de saida (veio: $($p.ExitCode))"
# Dubles do lancador: $script:uacRespondido decide se o Start-Process ja voltou (UAC respondido) e o processo
# so preenche o ExitCode se o Handle foi lido antes, como o Start-Process -PassThru do PowerShell 5.1.
$script:uacRespondido = $true
# Com $script:rodaElevado o processo elevado roda de verdade o comando que recebeu, enquanto o instalador espera.
$script:rodaElevado = $false
function Start-ElevatedAsync {
    param($exe, $argumentos)
    $script:startCalls++
    $script:ultimoComando = @($argumentos)[-1]
    $p = [pscustomobject]@{ Id = 4242; HandleRead = $false; Ran = $false }
    $p | Add-Member ScriptProperty Handle { $this.HandleRead = $true; [IntPtr]::Zero }
    $p | Add-Member ScriptProperty ExitCode { if ($this.HandleRead) { 0 } else { $null } }
    $p | Add-Member ScriptMethod WaitForExit {
        param($ms)
        if (Test-Path -LiteralPath $script:pidElevadoTeste) { $script:pidVisto = [IO.File]::ReadAllText($script:pidElevadoTeste) }
        if ($script:rodaElevado -and -not $this.Ran) { $this.Ran = $true; & powershell.exe -NoProfile -ExecutionPolicy Bypass -Command $script:ultimoComando }
        return $script:elevadoSai
    }
    $p | Add-Member ScriptProperty HasExited { $script:elevadoSai }
    $p | Add-Member ScriptMethod Kill { }
    $script:ultimoElevado = $p
    $rs = [pscustomobject]@{}
    $rs | Add-Member ScriptMethod Dispose { }
    $shell = [pscustomobject]@{ Process = $p; Runspace = $rs }
    $shell | Add-Member ScriptMethod EndInvoke { param($a) return $this.Process }
    $shell | Add-Member ScriptMethod Dispose { }
    return [pscustomobject]@{ Shell = $shell; Async = [pscustomobject]@{ AsyncWaitHandle = (New-Object Threading.ManualResetEvent $script:uacRespondido) } }
}
$script:nativoCalls = 0
function Nativo { $script:nativoCalls++; return 0 }
$PowerShellExe = 'powershell.exe'
$App = $true; $script:Interativo = $false
Assert ((Eleva-E-Roda 'liberar a porta' 'exit 0') -eq $true) '-App: Eleva-E-Roda pede UAC mesmo sem terminal'
Assert ($script:startCalls -eq 1) '-App: o UAC foi de fato pedido'
Assert ($script:ultimoElevado.HandleRead) '-App: o handle do elevado e guardado logo que o UAC volta (ExitCode do PowerShell 5.1)'
Assert ($script:pidVisto -eq '4242') "-App: o pid do elevado fica no arquivo do app enquanto ele roda (veio: $($script:pidVisto))"
Assert (-not (Test-Path -LiteralPath $script:pidElevadoTeste)) '-App: o arquivo do pid sai quando o elevado termina'
# UAC aberto alem do prazo: o Start-Process nao volta, e mesmo assim o prazo e o VIVO valem
$script:uacRespondido = $false; $script:startCalls = 0; Limpa
$script:nextAlive = @{ 'tailscale-https' = (Get-Date).AddSeconds(-1) }
$inicio = Get-Date
$r = Eleva-E-Roda 'publicar o backend' 'exit 0' $null 1 'tailscale-https'
$segundos = ((Get-Date) - $inicio).TotalSeconds
Assert ($r -eq $false -and $script:elevatedTimedOut -and $script:startCalls -eq 1) '-App: UAC aberto alem do prazo volta falso pelo prazo'
Assert ($segundos -lt 10) "-App: UAC aberto nao segura a instalacao alem do prazo ($([int]$segundos)s)"
Assert ($script:saida -contains '##HANGAR-VIVO## tailscale-https') '-App: marca de vida sai enquanto o UAC esta aberto'
Assert (-not (Test-Path -LiteralPath $script:pidElevadoTeste)) '-App: sem processo elevado, nenhum pid gravado'
Assert ($script:nativoCalls -eq 0) '-App: sem processo elevado, nada a matar'
# O UAC aprovado depois do prazo nao roda o comando; dentro do prazo, roda.
$marcaElevado = Join-Path $env:TEMP ('hangar-test-elevado-' + [guid]::NewGuid().ToString('N'))
$cmdMarca = "[IO.File]::WriteAllText('$($marcaElevado.Replace("'", "''"))', 'rodou')"
Limpa
$null = Eleva-E-Roda 'publicar o backend' $cmdMarca $null 1
& powershell.exe -NoProfile -ExecutionPolicy Bypass -Command $script:ultimoComando
Assert ($LASTEXITCODE -eq 5 -and -not (Test-Path -LiteralPath $marcaElevado)) "-App: UAC aprovado depois do prazo sai sem rodar o comando (saiu $LASTEXITCODE)"
$script:uacRespondido = $true; $script:rodaElevado = $true; Limpa
$okElevado = Eleva-E-Roda 'publicar o backend' $cmdMarca
$script:rodaElevado = $false
Assert ($okElevado -and (Test-Path -LiteralPath $marcaElevado)) '-App: UAC aprovado dentro do prazo roda o comando'
Remove-Item -LiteralPath $marcaElevado -Force -ErrorAction SilentlyContinue
$script:uacRespondido = $true
# Comando elevado parado: o prazo devolve a vez, sem -Wait pendurado
$script:elevadoSai = $false; Limpa
Assert ((Eleva-E-Roda 'liberar a porta' 'exit 0' $null 0) -eq $false -and $script:elevatedTimedOut) '-App: comando elevado parado estoura o prazo e volta falso'
Assert (Test-Path -LiteralPath $script:pidElevadoTeste) '-App: elevado que sobreviveu ao kill segue no arquivo do pid, para o app encerrar'
Remove-Item -LiteralPath $env:LOCALAPPDATA -Recurse -Force -ErrorAction SilentlyContinue
$env:LOCALAPPDATA = $localAppDataReal
$script:elevadoSai = $true
$App = $false; $script:startCalls = 0
Assert ((Eleva-E-Roda 'liberar a porta' 'exit 0') -eq $false) 'sem -App e sem terminal: Eleva-E-Roda recusa'
Assert ($script:startCalls -eq 0) 'sem -App: nenhum UAC pedido'

# Marcas de etapa
$script:currentStep = ''
$App = $false; Limpa; Mark-Step 'preparar' 'fazendo'
Assert ($script:saida.Count -eq 0) 'sem -App: nenhuma marca de etapa'
$App = $true; Limpa; Mark-Step 'preparar' 'fazendo'; Mark-Step 'preparar' 'ok'
Assert (($script:saida -join '|') -eq '##HANGAR-PASSO## preparar fazendo|##HANGAR-PASSO## preparar ok') '-App: marcas de etapa na sintaxe do contrato'
Assert ($script:currentStep -eq 'preparar') 'fazendo guarda a etapa que vai no PASSO falhou'

# Guardas no texto
$texto = [IO.File]::ReadAllText($installer)
Assert ($texto.Contains('if ($vivo -and -not $Update -and -not $App) {')) '-App nao abre app nem navegador no fim'
Assert ($texto.Contains('if ($tokenFim -and $App) {')) '-App nao imprime o token no resumo'
Assert ($texto.Contains('Remove-Item Env:HANGAR_TOKEN')) 'HANGAR_TOKEN sai do ambiente'
Assert ($texto.Contains('Write-Host "##HANGAR-FIM## $($script:finalState)"')) 'a FIM sai no finally'
Assert ($texto.Contains('$HangarProtocol = 2')) 'install.ps1 fala o protocolo 2 (LINK tailscale-https e VIVO)'
$bytes = [IO.File]::ReadAllBytes($installer)
Assert ($bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) 'install.ps1 continua UTF-8 com BOM'

# Senha do celular: o que o python-dotenv reinterpreta e recusado no -App e na pergunta do terminal
$def = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-ForbiddenToken' }, $true)
if (-not $def) { throw 'Funcao ausente: Test-ForbiddenToken' }
. ([scriptblock]::Create($def.Extent.Text))
foreach ($ruim in @('senha#forte', 'senha$forte', "senha'forte", 'senha"forte', 'senha\forte', ' senhaforte', 'senha boa 123', "senhaforte`t", ("senha " + [char]0xE7 + [char]0xE3 + "o"))) {
    Assert (Test-ForbiddenToken $ruim) "senha recusada: [$ruim]"
}
Assert (-not (Test-ForbiddenToken 'senha+boa&123')) 'simbolo comum continua valendo'
Assert ($texto.Contains('if (Test-ForbiddenToken $token) { Erro $tokenForbiddenText; continue }')) 'a pergunta do terminal recusa os mesmos caracteres'

$tokenIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq '$temToken' }, $true)
$tokenForbiddenText = 'FRASE-PROIBIDA'
$script:gravado = $null
$script:pare = $null
function Set-EnvKey { param($Chave, $Valor) $script:gravado = $Valor }
function Pare($mensagem, $dicas) { $script:pare = $mensagem; throw 'PARE' }
foreach ($n in @('Token-Aleatorio')) {
    $d = $ast.Find({ param($x) $x -is [Management.Automation.Language.FunctionDefinitionAst] -and $x.Name -eq $n }, $true)
    . ([scriptblock]::Create($d.Extent.Text))
}
function Run-TokenStep($valor) {
    $script:gravado = $null; $script:pare = $null; Limpa
    $temToken = $false; $App = $true; $tokenDoApp = $valor
    try { . ([scriptblock]::Create($tokenIf.Extent.Text)) } catch { if ("$_" -ne 'PARE') { throw } }
}
Run-TokenStep 'senha#forte'
Assert ($script:pare -and $script:pare.Contains('FRASE-PROIBIDA') -and -not $script:gravado) '-App: senha com # para a instalacao sem gravar'
Assert (-not $script:pare.Contains('senha#forte') -and -not ($script:saida -join '|').Contains('senha#forte')) '-App: a senha recusada nao aparece na saida'
Run-TokenStep 'curta'
Assert ($script:pare -and -not $script:gravado) '-App: senha curta para a instalacao'
Run-TokenStep 'senha+boa&123'
Assert (-not $script:pare -and $script:gravado -eq 'senha+boa&123') '-App: senha valida gravada como veio'
Run-TokenStep ''
Assert (-not $script:pare -and $script:gravado -match '^[0-9a-f]{48}$') '-App: senha vazia gera a aleatoria'

# Roda do mouse: no -App o psmux so e reiniciado com -ConsertarRoda
$askIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq "`$script:psmuxConsole -eq 'perguntar'" }, $true)
$runIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq "`$script:psmuxConsole -eq 'pular'" }, $true)
$script:conptyCalls = 0
function FakePowerShell { if ("$args" -match 'install-psmux-conpty\.ps1') { $script:conptyCalls++ }; $global:LASTEXITCODE = 1 }
# O ramo 'fazer' so encerra o psmux se o console instalou; o duble garante que nada real e derrubado.
function Psmux-Encerrar-Antigos { throw 'Psmux-Encerrar-Antigos chamado no teste' }
$PowerShellExe = 'FakePowerShell'
$raiz = 'C:\hangar-falso'
$script:psmuxSessoes = 2
$App = $true
foreach ($caso in @(@{ roda = $false; esperado = 0 }, @{ roda = $true; esperado = 1 })) {
    $ConsertarRoda = $caso.roda; $script:conptyCalls = 0; $script:faltaRodaPsmux = $false; Limpa
    $script:pendencias = @(); $script:pendingCodes = @{}
    $script:psmuxConsole = 'perguntar'
    . ([scriptblock]::Create($askIf.Extent.Text))
    . ([scriptblock]::Create($runIf.Extent.Text))
    Assert ($script:conptyCalls -eq $caso.esperado) "-App -ConsertarRoda:$($caso.roda): install-psmux-conpty.ps1 chamado $($caso.esperado) vez(es)"
}

# Preambulo do -App: a codepage dos .cmd e lida antes da troca para UTF-8
$iCp = $texto.IndexOf('$script:launcherCodePage = [Console]::OutputEncoding.CodePage')
$iUtf = $texto.IndexOf('try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { }')
Assert ($iCp -ge 0 -and $iCp -lt $iUtf) 'a codepage dos .cmd e guardada antes da troca para UTF-8'
$appIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq '$App' -and $n.Extent.Text.Contains('HANGAR-PROTOCOLO') }, $true)
Assert (-not $texto.Contains('PYTHONIOENCODING')) 'o instalador nao prepara mais o Python'
Assert ($appIf -and $appIf.Extent.Text.Contains("`$script:launcherCodePage = [int](Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Nls\CodePage').OEMCP")) '-App: os .cmd vao na OEM do sistema, nao na do console herdado'
$d = $ast.Find({ param($x) $x -is [Management.Automation.Language.FunctionDefinitionAst] -and $x.Name -eq 'Escrever-Lancador' }, $true)
. ([scriptblock]::Create($d.Extent.Text))
$cmdFile = Join-Path $env:TEMP ("hangar-test-" + [guid]::NewGuid().ToString('N') + '.cmd')
$encAnt = [Console]::OutputEncoding
try {
    $script:launcherCodePage = 850
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
    [void](Escrever-Lancador $cmdFile ("@echo C:\Users\Jo" + [char]0x00E3 + "o") -Tipo cmd)
    $b = [IO.File]::ReadAllBytes($cmdFile)
    Assert ($b -contains 0xC6 -and -not ($b -contains 0xC3)) '-App: o .cmd sai na codepage guardada (850), nao em UTF-8'
} finally {
    [Console]::OutputEncoding = $encAnt
    Remove-Item $cmdFile -ErrorAction SilentlyContinue
}

# Outra instalacao segurando a trava: a FIM continua sendo a ultima linha
$mutex = New-Object Threading.Mutex($false, 'Local\HangarInstall')
$segurou = $false
try { $segurou = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $segurou = $true }
if ($segurou) {
    $out = Join-Path $env:TEMP ("hangar-test-" + [guid]::NewGuid().ToString('N') + '.txt')
    try {
        & cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File `"$installer`" -App -Tailscale nao > `"$out`" 2>&1 < NUL"
        $linhas = @(Get-Content $out | Where-Object { $_.Trim() })
        Assert ($linhas.Count -and $linhas[-1] -eq '##HANGAR-FIM## falhou') "-App com a trava ocupada: ultima linha FIM falhou (veio: $($linhas[-1]))"
        Assert ($linhas -contains '##HANGAR-ERRO## instalacao-ocupada') '-App com a trava ocupada: codigo instalacao-ocupada'
        $motivoTrava = @($linhas | Where-Object { $_ -match 'Outra instalacao' })
        Assert ($motivoTrava.Count -eq 1 -and $motivoTrava[0].StartsWith('##HANGAR-FALHA## ')) '-App com a trava ocupada: o motivo aparece uma vez, na FALHA'
    } finally {
        $mutex.ReleaseMutex()
        Remove-Item $out -ErrorAction SilentlyContinue
    }
} else {
    [Console]::WriteLine('skip trava ocupada: ha uma instalacao de verdade rodando')
}
$mutex.Dispose()

# --- Itens, codigos, pendencias e link ---
foreach ($name in @('Mark-Item', 'Mark-ItemSince', 'Add-AppPending', 'Send-TailscaleLink', 'Policy-Locked', 'Instale', 'Invoke-WingetInstall',
                   'Get-DepsCode', 'Get-PrefixedLines')) {
    $def = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true)
    if (-not $def) { throw "Funcao ausente: $name" }
    . ([scriptblock]::Create($def.Extent.Text))
}
$App = $true; Limpa
Mark-Item 'psmux' 'fila' 'psmux (multiplexador)'
Assert ($script:saida[0] -eq '##HANGAR-ITEM## psmux fila psmux (multiplexador)') 'ITEM na sintaxe do contrato'
$App = $false; Limpa; Mark-Item 'psmux' 'ok' 'psmux'
Assert ($script:saida.Count -eq 0) 'sem -App: nenhum ITEM'
$App = $true

Limpa
Send-TailscaleLink 'To authenticate, visit: https://login.tailscale.com/a/abc123'
Send-TailscaleLink 'Success.'
Assert (($script:saida -join '|') -eq '##HANGAR-LINK## tailscale-login https://login.tailscale.com/a/abc123') 'LINK do login sai so da linha com o link'

$script:pendencias = @(); $script:pendingCodes = @{}; $script:pendingSent = @{}; Limpa
Add-AppPending 'tailscale serve' 'tailscale-https'
Add-AppPending 'tailscale serve' 'tailscale-https'
Assert (($script:pendencias -contains 'tailscale serve') -and $script:pendingCodes['tailscale serve'] -eq 'tailscale-https') 'pendencia guarda o codigo'
Assert (($script:saida -join '|') -eq '##HANGAR-PENDENCIA## tailscale-https tailscale serve') "-App: PENDENCIA sai na hora e uma vez so (veio: $($script:saida -join '|'))"
Limpa; Mark-ItemSince 'servicos' 0 'inicio automatico'
Assert ($script:saida[0] -eq '##HANGAR-ITEM## servicos pendente inicio automatico') 'parte que somou pendencia fica pendente'
Limpa; Mark-ItemSince 'servicos' 1 'inicio automatico'
Assert ($script:saida[0] -eq '##HANGAR-ITEM## servicos ok inicio automatico') 'parte sem pendencia nova fica ok'
Limpa; $script:nextAlive = @{}
Send-Alive 'rust'; Send-Alive 'rust'
Assert ($script:saida.Count -eq 0) 'VIVO: a primeira chamada so marca a hora'
$script:nextAlive['rust'] = (Get-Date).AddSeconds(-1)
Send-Alive 'rust'; Send-Alive 'rust'; Send-Alive ''
Assert (($script:saida -join '|') -eq '##HANGAR-VIVO## rust') "VIVO: uma marca por 15 s, so com item (veio: $($script:saida -join '|'))"
$linhas = @(Get-PrefixedLines @('erro:  trava ocupada ', 'aviso: pulado', 'outra linha', 'erro: sem MCP') 'erro')
Assert (($linhas -join '|') -eq 'trava ocupada|sem MCP') "Get-PrefixedLines tira o prefixo e os espacos (veio: $($linhas -join '|'))"

function Get-ExecutionPolicy { param($Scope) if ($Scope -eq 'MachinePolicy') { return 'AllSigned' } return 'Undefined' }
Assert (Policy-Locked) 'regra da TI (AllSigned na maquina) conta como travada'
function Get-ExecutionPolicy { param($Scope) return 'Undefined' }
Assert (-not (Policy-Locked)) 'sem regra da TI nao esta travada'

function Tem($cmd) { return $false }
$script:rcWinget = 1
function Invoke-NativeLines { return [pscustomobject]@{ Rc = $script:rcWinget; Saida = @() } }
function Atualiza-Path { }
function Test-Internet { return $false }
$SoChecar = $false; $Update = $false; $script:depsError = ''; $script:pendencias = @(); Limpa
[void](Instale 'psmux (multiplexador)' 'psmux' 'marlocarlo.psmux' 'sem ele nao existe sessao')
Assert ($script:depsError -eq 'sem-internet') 'Instale sem internet guarda sem-internet'
$itensFalha = @($script:saida | Where-Object { $_ -like '##HANGAR-ITEM## psmux *' })
function Test-Internet { return $true }
$script:depsError = ''; $script:pendencias = @()
[void](Instale 'psmux (multiplexador)' 'psmux' 'marlocarlo.psmux' 'sem ele nao existe sessao')
Assert ($script:depsError -eq 'winget-falhou') 'winget que falha com internet: winget-falhou'
$script:rcWinget = $null; $script:depsError = ''; $script:pendencias = @()
[void](Instale 'psmux (multiplexador)' 'psmux' 'marlocarlo.psmux' 'sem ele nao existe sessao')
Assert ($script:depsError -eq 'download-parado') 'winget que passa do prazo: download-parado'
$script:rcWinget = 1
function Test-Internet { return $false }
$script:saida.Clear(); foreach ($i in $itensFalha) { $script:saida.Add($i) }
$itens = @($script:saida | Where-Object { $_ -like '##HANGAR-ITEM## psmux *' })
Assert (($itens -join '|') -eq '##HANGAR-ITEM## psmux fazendo psmux (multiplexador)|##HANGAR-ITEM## psmux falhou psmux (multiplexador)') 'Instale marca fazendo e falhou'
$SoChecar = $true; Limpa
[void](Instale 'Node LTS (minimo 20)' 'node' 'OpenJS.NodeJS.LTS' 'statusline do Claude')
Assert ($script:saida -contains '##HANGAR-ITEM## node fila Node LTS (minimo 20)') 'no -SoChecar o que falta fica na fila'
Assert (-not ($texto -match "Instale '(Python|uv)'")) 'o instalador nao instala Python nem uv'
$SoChecar = $false

$pare = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Pare' }, $true).Extent.Text
$iErro = $pare.IndexOf('##HANGAR-ERRO##'); $iMsg = $pare.IndexOf('Erro $mensagem')
Assert ($iErro -ge 0 -and $iErro -lt $iMsg) 'Pare imprime o codigo antes da mensagem'
$falha = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Falha' }, $true).Extent.Text
Assert ($falha.Contains('Write-Host "##HANGAR-FALHA## ${rotulo}: $motivo"')) '##HANGAR-FALHA## com o texto de sempre (atualizar.py)'
Assert ($texto -match "Pare 'winget nao encontrado[^\r\n]*'sem-winget'") 'sem winget sai com codigo e frase'
$catchApp = $ast.Find({ param($n) $n -is [Management.Automation.Language.CatchClauseAst] -and $n.Body.Extent.Text.Contains('if (-not $App) { throw }') -and $n.Body.Extent.Text.Contains('$script:errorCode') }, $true)
Assert ($catchApp -and $catchApp.Body.Extent.Text.Contains('##HANGAR-ERRO## $codigo') -and $catchApp.Body.Extent.Text.Contains('##HANGAR-FALHA## $motivo')) 'erro inesperado no -App sai com ERRO e FALHA'

# Falha no -App: a pendencia sai na hora, como no Linux, com o codigo ja guardado (ou outro), uma vez so
. ([scriptblock]::Create($falha))
$App = $true; $script:pendencias = @(); $script:pendingCodes = @{}; $script:pendingSent = @{}; $script:falhasMarcadas = @(); Limpa
Falha 'tarefas agendadas' 'motivo um'
Falha 'tarefas agendadas' 'motivo dois'
Assert (@($script:saida | Where-Object { $_ -eq '##HANGAR-PENDENCIA## outro tarefas agendadas' }).Count -eq 1) "Falha no -App: PENDENCIA outro na hora e uma vez so (veio: $($script:saida -join '|'))"
Assert (@($script:pendencias | Where-Object { $_ -eq 'tarefas agendadas' }).Count -eq 1) 'Falha: a pendencia entra uma vez na lista do portao'
$script:pendingCodes['binarios Rust'] = 'download-parado'; Limpa
Falha 'binarios Rust' 'o download passou do prazo'
Assert ($script:saida -contains '##HANGAR-PENDENCIA## download-parado binarios Rust') 'Falha no -App: usa o codigo ja guardado'
# Depois do portao do 1/7 toda pendencia passa pelo Add-AppPending: nenhuma espera o fim para chegar a tela.
$depoisPortao = $texto.Substring($texto.IndexOf('$essenciais = @('))
Assert (-not ($depoisPortao -match 'pendencias \+=')) 'depois do portao do 1/7 nenhuma pendencia fica so para o fim'

# --- Portao do 1/7: extra com codigo segue ate o fim; dependencia essencial para ---
# Roda num processo filho: o portao e o fim chamam exit. Trechos reais do install.ps1, dubles no resto.
function Get-Def($name) { $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true).Extent.Text }
function Get-If($cond, $contains) {
    $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq $cond -and $n.Extent.Text.Contains($contains) }, $true).Extent.Text
}
$gate1 = Get-If '$essenciais.Count -gt 0' 'faltam:'
$gateEnd = Get-If '$pendencias.Count -gt 0' 'NAO terminou'
$devModeIf = Get-If '$script:faltaDevMode' 'modo-desenvolvedor'
$rodaFailIf = Get-If '$script:faltaRodaPsmux' 'roda do mouse'
$iEss = $texto.IndexOf('$essenciais = @(')
$essLine = $texto.Substring($iEss, $texto.IndexOf("`n", $iEss) - $iEss).TrimEnd("`r")
Assert (-not (Get-Def 'Instale').Contains('Add-AppPending') -and -not (Get-Def 'Instale-ClaudeCode').Contains('Add-AppPending')) 'dependencia essencial do 1/7 nao ganha codigo de pendencia'
$defs = (@('Nota', 'Ok', 'Falta', 'Erro', 'Titulo', 'Mark-Step', 'Mark-Item', 'Add-AppPending', 'Send-TailscaleLink', 'Instale', 'Loga-Tailscale', 'Pergunte-Mesmo', 'Policy-Locked',
    'Pare', 'Tem', 'EhAdmin', 'Nativo', 'Start-NativeProcess', 'Nativo-ComPrazo', 'Invoke-NativeLines', 'Invoke-WingetInstall', 'Eleva-E-Roda', 'Start-ElevatedAsync',
    'Send-ServeLink', 'Read-TailscaleStatus', 'Get-Proxy443', 'Publica-Tailscale', 'Send-Alive', 'Get-DepsCode') | ForEach-Object { Get-Def $_ }) -join "`n"
$preamble = @'
$ErrorActionPreference = 'Stop'
$App = $true; $Sim = $false; $SoChecar = $false; $Update = $false; $script:Interativo = $false
$script:pendencias = @(); $script:pendingCodes = @{}; $script:falhasMarcadas = @(); $script:depsError = ''
$script:currentStep = ''; $script:finalState = 'falhou'
function Pausa-Log { }
function Pausa-Fim { }
function FakePowerShell { $global:LASTEXITCODE = 1 }
$PowerShellExe = 'FakePowerShell'; $raiz = 'C:\hangar-falso'; $script:psmuxSessoes = 2
$serverCommand = Join-Path $raiz 'scripts\hangar-server-command.ps1'
'@
function Run-Gate($caso, $corpo, $depois) {
    $child = Join-Path $env:TEMP ("hangar-test-" + [guid]::NewGuid().ToString('N') + '.ps1')
    $out = "$child.txt"
    $script1 = $preamble + "`n" + $defs + "`n" + $caso + "`ntry {`nMark-Step 'preparar' 'fazendo'`n" + $corpo + "`n" + $essLine + "`n" + $gate1 + "`n" +
        $devModeIf + "`n" + $rodaFailIf + "`nWrite-Host 'PASSOU-PORTAO'`n" + $depois + "`n" + $gateEnd + "`n`$script:finalState = 'ok'`n} finally {`n" +
        "if (`$script:finalState -eq 'falhou' -and `$script:currentStep) { Write-Host `"##HANGAR-PASSO## `$(`$script:currentStep) falhou`" }`n" +
        "Write-Host `"##HANGAR-FIM## `$(`$script:finalState)`"`n}`n"
    [IO.File]::WriteAllText($child, $script1, (New-Object Text.UTF8Encoding $true))
    try {
        & cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File `"$child`" > `"$out`" 2>&1 < NUL"
        return @(Get-Content $out | Where-Object { $_.Trim() })
    } finally { Remove-Item $child, $out -ErrorAction SilentlyContinue }
}
$askIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq "`$script:psmuxConsole -eq 'perguntar'" }, $true).Extent.Text
$runIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq "`$script:psmuxConsole -eq 'pular'" }, $true).Extent.Text
$rodaCorpo = "`$script:psmuxConsole = 'perguntar'`n" + $askIf + "`n" + $runIf

# (1) roda do mouse
$l = Run-Gate '$ConsertarRoda = $false' $rodaCorpo
Assert ($l -contains '##HANGAR-PENDENCIA## roda-do-mouse roda do mouse (psmux)') '-App sem -ConsertarRoda: pendencia roda-do-mouse'
Assert (($l -contains 'PASSOU-PORTAO') -and $l[-1] -eq '##HANGAR-FIM## pendente') "-App sem -ConsertarRoda: nao para no 1/7 e termina pendente (ultima: $($l[-1]))"
$l = Run-Gate '$ConsertarRoda = $true' $rodaCorpo
Assert (-not @($l | Where-Object { $_ -like '##HANGAR-PENDENCIA## roda-do-mouse *' }).Count) '-App -ConsertarRoda: sem pendencia roda-do-mouse'
# O duble faz o install-psmux-conpty.ps1 falhar: o conserto que falhou continua pendente, sem o botao de repetir.
Assert ($l -contains '##HANGAR-PENDENCIA## outro roda do mouse (psmux)') '-App -ConsertarRoda que falha: pendencia outro'

# (2) login da Tailscale que nao conclui no 1/7 (o tailscale up estoura o prazo)
$tsCaso = @'
function Invoke-NativeLines { param($Prazo, $Programa, $Argumentos, $OnLine, $AliveItem)
    & $OnLine 'To authenticate, visit: https://login.tailscale.com/a/teste1'
    return [pscustomobject]@{ Rc = $null; Saida = @() } }
function Read-TailscaleStatus { throw 'status relido depois de um login que nao terminou' }
'@
$l = Run-Gate $tsCaso 'Loga-Tailscale'
Assert ($l -contains '##HANGAR-LINK## tailscale-login https://login.tailscale.com/a/teste1') 'login da Tailscale: LINK sai'
Assert (@($l | Where-Object { $_ -eq '##HANGAR-PENDENCIA## tailscale-login login do Tailscale' }).Count -eq 1) 'login da Tailscale sem concluir: pendencia tailscale-login, uma vez so'
Assert (($l -contains 'PASSOU-PORTAO') -and $l[-1] -eq '##HANGAR-FIM## pendente') "login da Tailscale sem concluir: nao para no 1/7 (ultima: $($l[-1]))"
# O tailscale up terminou, mas so o status relido prova a conta
$upTerminou = @'
function Invoke-NativeLines { param($Prazo, $Programa, $Argumentos, $OnLine, $AliveItem) return [pscustomobject]@{ Rc = 0; Saida = @() } }
'@
$l = Run-Gate ($upTerminou + "`nfunction Read-TailscaleStatus { return [pscustomobject]@{ BackendState = 'NeedsLogin' } }") 'Loga-Tailscale'
Assert (($l -contains '##HANGAR-ITEM## tailscale-conta pendente conta Tailscale') -and ($l -contains '##HANGAR-PENDENCIA## tailscale-login login do Tailscale')) 'tailscale up que termina sem conta conectada: pendencia tailscale-login'
$l = Run-Gate ($upTerminou + "`nfunction Read-TailscaleStatus { return [pscustomobject]@{ BackendState = 'Running'; Self = [pscustomobject]@{ DNSName = 'pc.exemplo.ts.net.' } } }") 'Loga-Tailscale'
Assert (($l -contains '##HANGAR-ITEM## tailscale-conta ok conta Tailscale') -and $l[-1] -eq '##HANGAR-FIM## ok') "tailscale up com a conta conectada: item ok e FIM ok (ultima: $($l[-1]))"

# (3) dependencia essencial faltando continua parando no 1/7
$depCaso = @'
function Tem($cmd) { return $false }
function Invoke-NativeLines { return [pscustomobject]@{ Rc = 1; Saida = @() } }
function Atualiza-Path { }
function Test-Internet { return $false }
'@
$l = Run-Gate $depCaso "[void](Instale 'psmux (multiplexador)' 'psmux' 'marlocarlo.psmux' 'sem ele nao existe sessao')"
Assert (-not ($l -contains 'PASSOU-PORTAO') -and ($l -contains '##HANGAR-ERRO## sem-internet')) 'dependencia essencial faltando: para no 1/7 com o codigo'
Assert ($l[-2] -eq '##HANGAR-PASSO## preparar falhou' -and $l[-1] -eq '##HANGAR-FIM## falhou') "dependencia essencial faltando: FIM falhou (ultima: $($l[-1]))"

# (3b) Git e opcional: o winget que falha nao para no 1/7, e o -Update nem tenta instalar
$gitIf = Get-If "-not (Tem 'git')" 'Git.Git'
$gitCaso = $depCaso + "`n" + (Get-Def 'Pergunte')
$l = Run-Gate $gitCaso $gitIf
Assert (($l -contains 'PASSOU-PORTAO') -and -not ($l -like '##HANGAR-ERRO##*')) 'Git que nao instalou: passa pelo portao do 1/7 sem ERRO'
Assert (@($l | Where-Object { $_ -like '##HANGAR-ITEM## git *' })[-1] -eq '##HANGAR-ITEM## git pendente git') 'Git que nao instalou: item git termina pendente'
Assert ($l[-1] -eq '##HANGAR-FIM## ok') "Git que nao instalou: FIM ok (ultima: $($l[-1]))"
$l = Run-Gate ($gitCaso + "`n`$Update = `$true; `$Sim = `$true`nfunction Invoke-WingetInstall { Write-Host 'WINGET-CHAMADO'; return [pscustomobject]@{ Rc = 1 } }") $gitIf
Assert (($l -contains 'PASSOU-PORTAO') -and -not ($l -contains 'WINGET-CHAMADO')) '-Update sem Git: nao chama o winget e passa pelo portao'

# (4) Tailscale que nao instalou no 1/7 e extra: o portao deixa passar e a etapa fecha pendente
$ts18 = Get-If "`$script:querTailscale -and -not (Tem 'tailscale')" 'Loga-Tailscale'
$l = Run-Gate ($depCaso + "`n`$script:querTailscale = `$true`nfunction Loga-Tailscale { }`nfunction Nota { }") $ts18
Assert ($l -contains '##HANGAR-PASSO## tailscale pendente') 'Tailscale que nao instalou: etapa tailscale pendente'
Assert (($l -contains 'PASSOU-PORTAO') -and ($l -contains '##HANGAR-PENDENCIA## outro Tailscale')) 'Tailscale que nao instalou: nao para no 1/7 e vira pendencia outro'
Assert ($l[-1] -eq '##HANGAR-FIM## pendente') "Tailscale que nao instalou: FIM pendente (ultima: $($l[-1]))"

# --- Rodada de correcao 1: a tela diz o que aconteceu ---
# Login da Tailscale sem concluir no 1/7 e o 4d sem nome de no: a etapa fecha pendente.
$ts5d = Get-If '$script:skipTailscale' "Mark-Step 'tailscale' 'fazendo'"
$tsClose = Get-If '$null -ne $antesTs' "Mark-Step 'tailscale'"
$tsCaso5d = $tsCaso + @'

$Tailscale = 'sim'; $script:querTailscale = $true; $script:skipTailscale = $false
function Tem($c) { return $true }
function Publica-Tailscale { Nota 'tailscale sem nome de no (nao logado?)' }
'@
$l = Run-Gate $tsCaso5d 'Loga-Tailscale' ("`$antesTs = `$null`n" + $ts5d + "`n" + $tsClose)
$passosTs = @($l | Where-Object { $_ -like '##HANGAR-PASSO## tailscale *' })
Assert ($passosTs.Count -and $passosTs[-1] -eq '##HANGAR-PASSO## tailscale pendente') "login da Tailscale sem concluir no 1/7: etapa tailscale pendente (veio: $($passosTs -join '|'))"
# 4d sem nome de no: a pendencia do login so entra no fim do passo 5, que ainda pode logar e publicar.
$tsNoNodeIf = Get-If '$script:tsNoNode -and -not $script:tsNodeSeen' 'tailscale-login'
$semNo = @'
function Tem($c) { return $true }
function Read-TailscaleStatus { $script:tsStatusTimedOut = $false; return [pscustomobject]@{ BackendState = 'NeedsLogin' } }
$portaBack = 8765
'@
$l = Run-Gate $semNo 'Publica-Tailscale' $tsNoNodeIf
$pendLogin = @($l | Where-Object { $_ -eq '##HANGAR-PENDENCIA## tailscale-login login do Tailscale' })
Assert ($pendLogin.Count -eq 1 -and [array]::IndexOf($l, $pendLogin[0]) -gt [array]::IndexOf($l, 'PASSOU-PORTAO') -and $l[-1] -eq '##HANGAR-FIM## pendente') "4d sem nome de no e sem nova tentativa: pendencia tailscale-login no fim (ultima: $($l[-1]))"
$l = Run-Gate $semNo 'Publica-Tailscale' ("`$script:tsNodeSeen = `$true`n" + $tsNoNodeIf)
Assert (-not ($l -contains '##HANGAR-PENDENCIA## tailscale-login login do Tailscale') -and $l[-1] -eq '##HANGAR-FIM## ok') "4d sem nome de no e o passo 5 logou: nenhuma pendencia de login (ultima: $($l[-1]))"

# 6b: o bash ausente deixa o item hangar-send pendente, mesmo sem somar pendencia.
$iSend = $texto.IndexOf('$sendOk = $true')
$send7b = $texto.Substring($iSend, $texto.IndexOf('# -- Passos de atualizacao: marcar') - $iSend)
. ([scriptblock]::Create((Get-Def 'Titulo')))
function Tem($cmd) { return $false }
$App = $true; Limpa
$script:pendencias = @(); $script:pendingCodes = @{}
. ([scriptblock]::Create($send7b))
Assert ($script:saida -contains '##HANGAR-ITEM## hangar-send pendente sessoes conversam entre si') '6b sem bash: ITEM hangar-send pendente'
$pendSend = 'hangar-send: bash do Git for Windows nao encontrado'
Assert ($script:pendencias -contains $pendSend -and $script:pendingCodes[$pendSend] -eq 'hangar-send') '6b sem bash: -App termina pendente (pendencia hangar-send com o motivo)'
Assert ($script:saida -contains "##HANGAR-PENDENCIA## hangar-send $pendSend") '6b sem bash: a pendencia sai na hora com o codigo hangar-send'

# Firewall nao liberado: mesma regra, so no -App.
Assert ($texto -match "(?s)Mark-Item 'firewall' 'pendente'[^\n]*\n\s*if \(\`$App\) \{ Add-AppPending 'firewall' 'outro' \}") 'firewall recusado: -App termina pendente (pendencia outro)'

# Tailscale ja instalada e logada: itens tailscale e tailscale-conta (como no Linux).
Assert ($texto -match "(?s)# Instalada e logada.*?Mark-Item 'tailscale' 'ok' 'Tailscale'\s*Mark-Item 'tailscale-conta' 'ok' 'conta Tailscale'\s*\`$proxy443 = Get-Proxy443") '4d: itens tailscale e tailscale-conta quando ja logada'

# Claude Code que nao instalou: sem rede o codigo e sem-internet.
. ([scriptblock]::Create((Get-Def 'Instale-ClaudeCode')))
$script:rcClaude = 1
function Invoke-NativeLines { return [pscustomobject]@{ Rc = $script:rcClaude; Saida = @() } }
$SoChecar = $false; $Update = $false
function Test-Internet { return $false }
$script:depsError = ''; $script:pendencias = @(); Limpa
[void](Instale-ClaudeCode 'agente escolhido')
Assert ($script:depsError -eq 'sem-internet') 'Claude Code sem rede: sem-internet'
function Test-Internet { return $true }
$script:depsError = ''; $script:pendencias = @(); Limpa
[void](Instale-ClaudeCode 'agente escolhido')
Assert ($script:depsError -eq 'agente-nao-instalou') 'Claude Code com rede: agente-nao-instalou'
$script:rcClaude = $null; $script:depsError = ''; $script:pendencias = @(); Limpa
[void](Instale-ClaudeCode 'agente escolhido')
Assert ($script:depsError -eq 'download-parado') 'Claude Code que passa do prazo: download-parado'

# Politica travada pela TI (AllSigned por GPO): item vermelho sempre com a pendencia politica-travada.
$polIf = Get-If '$App' 'politica-scripts'
$soChecarIf = Get-If '$SoChecar' 'Nada faltando'
$polCaso = @'
function Get-ExecutionPolicy { param($Scope) if ($Scope -eq 'MachinePolicy') { return 'AllSigned' } return 'Undefined' }
'@
$l = Run-Gate $polCaso $polIf
Assert ($l -contains '##HANGAR-ITEM## politica-scripts falhou permissao de scripts (travada pela TI)') 'AllSigned por GPO: item politica-scripts falhou'
Assert (($l -contains '##HANGAR-PENDENCIA## politica-travada permissao de scripts') -and $l[-1] -eq '##HANGAR-FIM## pendente') "AllSigned por GPO: pendencia politica-travada e FIM pendente (ultima: $($l[-1]))"
# O -SoChecar roda o doctor pelo hangar-server-command.ps1 da raiz: aqui um falso que passa.
$raizFalsa = Join-Path $env:TEMP ('hangar-test-raiz-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path (Join-Path $raizFalsa 'scripts') | Out-Null
[IO.File]::WriteAllText((Join-Path $raizFalsa 'scripts\hangar-server-command.ps1'), 'exit 0', (New-Object Text.ASCIIEncoding))
try {
    $l = Run-Gate ($polCaso + "`n`$SoChecar = `$true; `$raiz = '$($raizFalsa.Replace("'", "''"))'") ($polIf + "`n" + $soChecarIf)
} finally { Remove-Item -LiteralPath $raizFalsa -Recurse -Force -ErrorAction SilentlyContinue }
Assert (($l -contains '##HANGAR-PASSO## preparar pendente') -and $l[-1] -eq '##HANGAR-FIM## pendente') "-SoChecar com AllSigned por GPO: preparar e FIM pendente (ultima: $($l[-1]))"

# Pergunta do terminal: 1 Connect (padrao), 2 Tailscale, 3 so no Wi-Fi
$acessoIf = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq "`$Tailscale -eq 'nao'" -and $n.Extent.Text.Contains('Hangar Connect') }, $true).Extent.Text
function Tem($cmd) { return $false }
$App = $false; $Tailscale = ''; $script:Interativo = $true
function Read-Host { param($Prompt) return $script:resposta }
foreach ($caso in @(@{ r = ''; acesso = 'connect'; ts = $false; pula = $true }, @{ r = '2'; acesso = 'tailscale'; ts = $true; pula = $false },
                    @{ r = '3'; acesso = 'wifi'; ts = $false; pula = $true })) {
    $script:resposta = $caso.r
    $script:querTailscale = $false; $script:accessChoice = 'connect'; $script:skipTailscale = $false
    . ([scriptblock]::Create($acessoIf))
    Assert ($script:accessChoice -eq $caso.acesso -and [bool]$script:querTailscale -eq $caso.ts -and [bool]$script:skipTailscale -eq $caso.pula) "pergunta de acesso, resposta [$($caso.r)]: $($caso.acesso)"
}
function Read-Host { throw 'Read-Host chamado: o -App nao pode esperar teclado' }
$script:Interativo = $false
Assert ($texto.Contains('Configuracoes > Maquinas e acesso > Connect')) 'o fim diz onde ligar o Connect no app'

# Prova: tailscale serve que imprime o link de habilitar e fica esperando (HTTPS desligado no tailnet).
# Um tailscale.cmd falso na frente do PATH; a etapa volta em ~60 s como pendencia, com o link no log e na tela.
$fakeDir = Join-Path $env:TEMP ('hangar-test-ts-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fakeDir | Out-Null
$fakeCmd = @'
@echo off
if "%1"=="status" (
  echo {"BackendState":"Running","Self":{"DNSName":"maquina.exemplo.ts.net."}}
  exit /b 0
)
if "%2"=="status" (
  echo {}
  exit /b 0
)
echo Serve is not enabled on your tailnet.
echo To enable, visit:
echo.
echo          https://login.tailscale.com/f/serve?node=teste123
ping -n 120 127.0.0.1 >nul
'@
[IO.File]::WriteAllText((Join-Path $fakeDir 'tailscale.cmd'), ($fakeCmd -replace "`r?`n", "`r`n"), (New-Object Text.ASCIIEncoding))
try {
    $serveCaso = "`$env:Path = '$($fakeDir.Replace("'", "''"));' + `$env:Path`n`$portaBack = 8765`n`$envFile = Join-Path `$env:TEMP 'hangar-test-nao-existe.env'"
    $serveCorpo = "`$t0 = Get-Date`nMark-Step 'tailscale' 'fazendo'`nPublica-Tailscale`nWrite-Host ('SEGUNDOS ' + [int]((Get-Date) - `$t0).TotalSeconds)"
    $l = Run-Gate $serveCaso $serveCorpo
    $linkServe = 'https://login.tailscale.com/f/serve?node=teste123'
    $segundosServe = [int]((@($l | Where-Object { $_ -like 'SEGUNDOS *' }) + @('SEGUNDOS -1'))[0] -replace '^SEGUNDOS ', '')
    Assert ($segundosServe -ge 55 -and $segundosServe -le 90) "serve esperando o HTTPS: a etapa volta em ~60 s (levou $segundosServe s)"
    Assert ($l -contains '##HANGAR-ITEM## tailscale-https fazendo endereco seguro (HTTPS)') 'serve esperando o HTTPS: item tailscale-https em andamento'
    Assert ($l -contains "##HANGAR-LINK## tailscale-https $linkServe") 'serve esperando o HTTPS: o link chega a tela (LINK tailscale-https)'
    Assert (@($l | Where-Object { -not $_.StartsWith('##') -and $_.Contains($linkServe) }).Count -ge 1) 'serve esperando o HTTPS: o link aparece no log'
    Assert (@($l | Where-Object { $_ -eq '##HANGAR-PENDENCIA## tailscale-https tailscale serve' }).Count -eq 1) 'serve esperando o HTTPS: pendencia tailscale-https, uma vez'
    Assert (@($l | Where-Object { $_ -eq '##HANGAR-VIVO## tailscale-https' }).Count -ge 3) 'serve esperando o HTTPS: VIVO a cada 15 s'
    Assert (($l -contains '##HANGAR-ITEM## tailscale-https pendente endereco seguro (HTTPS)') -and $l[-1] -eq '##HANGAR-FIM## pendente') "serve esperando o HTTPS: item pendente e FIM pendente (ultima: $($l[-1]))"
} finally {
    Remove-Item -LiteralPath $fakeDir -Recurse -Force -ErrorAction SilentlyContinue
}

# --- 6b: espera do servidor e pendencia do registro ---
# Wait-ServerReady de verdade contra um servidor HTTP minimo (TcpListener, sem ACL de URL): os 503 e o
# 401 chegam como excecao, e a espera so segue quando a resposta deixa de ser 503.
. ([scriptblock]::Create((Get-Def 'Wait-ServerReady')))
function Start-FakeHttp($codigos) {
    $listener = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $estado = [hashtable]::Synchronized(@{ n = 0 })
    $ps = [powershell]::Create()
    [void]$ps.AddScript({
        param($l, $codigos, $estado)
        foreach ($codigo in $codigos) {
            $c = $l.AcceptTcpClient()
            $s = $c.GetStream()
            $r = New-Object IO.StreamReader($s)
            while ($r.ReadLine()) { }
            $b = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 $codigo X`r`nContent-Length: 0`r`nConnection: close`r`n`r`n")
            $s.Write($b, 0, $b.Length); $s.Flush(); $c.Close()
            $estado.n += 1
        }
    }).AddArgument($listener).AddArgument($codigos).AddArgument($estado)
    return [pscustomobject]@{ Listener = $listener; Porta = $listener.LocalEndpoint.Port; Ps = $ps; Handle = $ps.BeginInvoke(); Estado = $estado }
}
function Stop-FakeHttp($srv) {
    # Parar o listener solta o AcceptTcpClient de um servidor que ainda esperava pedido.
    $srv.Listener.Stop()
    [void]$srv.Handle.AsyncWaitHandle.WaitOne(5000)
    $srv.Ps.Dispose()
}
$App = $true
$srv = Start-FakeHttp @(503, 503, 401)
try {
    $t0 = Get-Date
    $pronto = Wait-ServerReady $srv.Porta 30
    $segundos = ((Get-Date) - $t0).TotalSeconds
} finally { Stop-FakeHttp $srv }
Assert ($pronto -eq $true -and $srv.Estado.n -eq 3 -and $segundos -lt 15) "Wait-ServerReady: 503, 503 e 401 -> segue no terceiro pedido (pedidos: $($srv.Estado.n), $([int]$segundos) s)"
$srv = Start-FakeHttp @(1..30 | ForEach-Object { 503 })
try {
    $t0 = Get-Date
    $pronto = Wait-ServerReady $srv.Porta 3
    $segundos = ((Get-Date) - $t0).TotalSeconds
} finally { Stop-FakeHttp $srv }
Assert ($pronto -eq $false -and $segundos -ge 3 -and $segundos -lt 15) "Wait-ServerReady: so 503 ate o prazo -> falso ($([int]$segundos) s)"

# O trecho do registro (do $rota ao fim do ramo com bash) e a marca do item, com dubles para o servidor,
# o bash e os lancadores: nada e escrito no HOME nem no PATH de quem roda.
$semBash = $ast.Find({ param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Clauses[0].Item1.Extent.Text -eq '-not $bash' -and $n.Extent.Text.Contains('install-hangar-send.sh') }, $true)
$depoisBash = @($semBash.ElseClause.Statements)
$iRota = 0
while ($iRota -lt $depoisBash.Count -and -not $depoisBash[$iRota].Extent.Text.StartsWith('$rota = ')) { $iRota++ }
$registro = (@($depoisBash[$iRota..($depoisBash.Count - 1)] | ForEach-Object { $_.Extent.Text }) -join "`n") + "`n" +
    (Get-If '$sendOk' "Mark-Item 'hangar-send'")
Assert ($iRota -lt $depoisBash.Count -and $registro.Contains('Wait-ServerReady $portaBack 120')) '6b: o registro espera o servidor por 120 s'
function Test-HangarPortOpen($porta) { return $true }
function Wait-ServerReady([int]$port, [int]$Prazo) { $script:prazoVisto = $Prazo; return $script:servidorPronto }
function Escrever-Lancador { return $false }
function FakeBash { foreach ($linha in $script:bashLinhas) { $linha }; $global:LASTEXITCODE = $script:bashRc }
function Run-Registro($pronto, $rc) {
    $script:servidorPronto = $pronto; $script:bashRc = $rc; $script:prazoVisto = $null
    $script:bashLinhas = @('aviso: conta antiga pulada', 'erro: /x/.claude.json: MCP hangar nao registrado: trava ocupada', 'erro: alguma conta ficou sem o MCP hangar')
    $script:pendencias = @(); $script:pendingCodes = @{}; $script:pendingSent = @{}; Limpa
    $App = $true; $bash = 'FakeBash'; $raiz = 'C:\hangar-falso'; $portaBack = 8765; $serverOldWarns = $false
    $binUsuario = Join-Path $env:TEMP 'hangar-test-bin-nao-existe'; $binMsys = '/c/x'; $shimRootMsys = '/c/hangar-falso'
    $sendOk = $true; $sendMotivos = @()
    . ([scriptblock]::Create($registro))
}
$linhasErro = '/x/.claude.json: MCP hangar nao registrado: trava ocupada; alguma conta ficou sem o MCP hangar'
Run-Registro $false 3
$pendEspera = "hangar-send: o servidor nao terminou de subir em 120 s; $linhasErro"
Assert ($script:prazoVisto -eq 120) '6b: a espera do servidor usa o prazo de 120 s'
Assert ($script:saida -contains "##HANGAR-PENDENCIA## hangar-send $pendEspera") "6b, espera estourada e saida 3: pendencia hangar-send com as duas causas (veio: $(@($script:saida | Where-Object { $_ -like '##HANGAR-PENDENCIA##*' }) -join '|'))"
Assert ($script:saida -contains '##HANGAR-ITEM## hangar-send pendente sessoes conversam entre si') '6b, espera estourada: item pendente'
Run-Registro $true 3
Assert ($script:saida -contains "##HANGAR-PENDENCIA## hangar-send hangar-send: $linhasErro") "6b, saida 3: pendencia com as linhas erro: (veio: $(@($script:saida | Where-Object { $_ -like '##HANGAR-PENDENCIA##*' }) -join '|'))"
Run-Registro $true 1
Assert ($script:saida -contains "##HANGAR-PENDENCIA## hangar-send hangar-send: install-hangar-send.sh saiu com 1; $linhasErro") "6b, saida 1: pendencia com o codigo e as linhas erro: (veio: $(@($script:saida | Where-Object { $_ -like '##HANGAR-PENDENCIA##*' }) -join '|'))"
Run-Registro $true 0
Assert (($script:saida -contains '##HANGAR-ITEM## hangar-send ok sessoes conversam entre si') -and -not @($script:saida | Where-Object { $_ -like '##HANGAR-PENDENCIA##*' }).Count) '6b, servidor pronto e saida 0: item ok, sem pendencia'

# --- fim dos casos ---
if ($script:falhas) { [Console]::WriteLine("$($script:falhas) falha(s)"); exit 1 }
[Console]::WriteLine('tudo ok')
