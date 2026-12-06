# Testa o Nativo-ComPrazo e o Tmux-ComPrazo do install.ps1 com processos de verdade, sem instalar nada.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-install-prazo.ps1
$ErrorActionPreference = 'Stop'
$installer = Join-Path (Split-Path -Parent $PSScriptRoot) 'install.ps1'
$tokens = $null
$parseErrors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($installer, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw ($parseErrors | Out-String) }

$script:falhas = 0
function Assert($condition, $message) {
    if ($condition) { [Console]::WriteLine("ok    $message") }
    else { [Console]::WriteLine("FALHA $message"); $script:falhas++ }
}
foreach ($name in 'Nativo', 'Nativo-ComPrazo', 'Tmux-ComPrazo') {
    $definition = $ast.Find({ param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
    }, $true)
    if (-not $definition) { [Console]::WriteLine("FALHA funcao ausente: $name"); exit 1 }
    . ([scriptblock]::Create($definition.Extent.Text))
}
$script:avisos = [Collections.Generic.List[string]]::new()
function Falta($m) { $script:avisos.Add($m) }
$script:itens = [Collections.Generic.List[string]]::new()
function Mark-Item($id, $estado, $texto) { $script:itens.Add("$id $estado") }

$ps = Join-Path $PSHOME 'powershell.exe'
$dir = Join-Path $env:TEMP "hangar-test-prazo-$PID"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
try {
    $eco = Join-Path $dir 'eco.ps1'
    Set-Content -LiteralPath $eco -Value 'foreach ($a in $args) { [Console]::WriteLine("<$a>") }; exit 7'
    $r = Nativo-ComPrazo 60 $ps '-NoProfile', '-File', $eco, 'a b', '#{session_name}'
    Assert ($r.Rc -eq 7) 'devolve o codigo de saida do programa'
    Assert (($r.Saida -join '|') -eq '<a b>|<#{session_name}>') 'argumento com espaco e com chaves chega inteiro'

    # O filho abre um neto e espera por ele: so o prazo solta o teste.
    $marca = Join-Path $dir 'neto.pid'
    $marcaLiteral = $marca.Replace("'", "''")
    $trava = Join-Path $dir 'trava.ps1'
    Set-Content -LiteralPath $trava -Value "`$n = Start-Process ping -ArgumentList '-n','600','127.0.0.1' -NoNewWindow -PassThru; Set-Content -LiteralPath '$marcaLiteral' -Value `$n.Id; `$n.WaitForExit()"
    $r = Nativo-ComPrazo 20 $ps '-NoProfile', '-File', $trava
    Assert ($null -eq $r.Rc) 'prazo estourado devolve codigo nulo'
    $neto = if (Test-Path -LiteralPath $marca) { [int](Get-Content -LiteralPath $marca) }
    Assert ($neto) 'o filho abriu o neto antes do prazo'
    if ($neto) {
        try { Wait-Process -Id $neto -Timeout 10 -ErrorAction Stop } catch { }
        Assert (-not (Get-Process -Id $neto -ErrorAction SilentlyContinue)) 'o neto morre junto com o filho'
    }

    $cmd = Join-Path $env:SystemRoot 'System32\cmd.exe'
    $codigos = @(foreach ($i in 1..20) { (Nativo-ComPrazo 30 $cmd '/d', '/c', 'exit 3').Rc })
    Assert (@($codigos | Where-Object { $_ -ne 3 }).Count -eq 0) 'programa que sai na hora devolve o codigo todas as vezes'

    # O filho sai e o neto fica vivo, como o servidor que o new-session deixa: o codigo do filho volta.
    $marca2 = Join-Path $dir 'neto2.pid'
    $marca2Literal = $marca2.Replace("'", "''")
    $sai = Join-Path $dir 'sai.ps1'
    Set-Content -LiteralPath $sai -Value "`$n = Start-Process ping -ArgumentList '-n','600','127.0.0.1' -NoNewWindow -PassThru; Set-Content -LiteralPath '$marca2Literal' -Value `$n.Id; exit 5"
    $r = Nativo-ComPrazo 60 $ps '-NoProfile', '-File', $sai
    Assert ($r.Rc -eq 5) 'filho que sai deixando o neto vivo devolve o codigo dele'
    if (Test-Path -LiteralPath $marca2) { Stop-Process -Id ([int](Get-Content -LiteralPath $marca2)) -Force -ErrorAction SilentlyContinue }

    $r = Nativo-ComPrazo 5 'hangar-programa-que-nao-existe'
    Assert ($null -ne $r.Rc -and $r.Rc -ne 0) 'programa ausente e falha, nao prazo estourado'

    $script:chamadas = [Collections.Generic.List[string]]::new()
    $script:respostas = [Collections.Generic.Queue[object]]::new()
    function Nativo-ComPrazo($Prazo, $Programa, $Argumentos) {
        $script:chamadas.Add("$Programa $($Argumentos -join ' ')")
        $script:respostas.Dequeue()
    }
    $script:tmuxTravou = $false
    $script:respostas.Enqueue([pscustomobject]@{ Rc = 0; Saida = @('cp-fumaca-1') })
    $script:respostas.Enqueue([pscustomobject]@{ Rc = $null; Saida = @() })
    $a = Tmux-ComPrazo list-sessions -F '#{session_name}'
    $b = Tmux-ComPrazo new-session -d -s x
    $c = Tmux-ComPrazo has-session -t '=x'
    Assert ($a.Rc -eq 0 -and $a.Saida -eq 'cp-fumaca-1') 'tmux: devolve codigo e saida'
    Assert ($script:chamadas[0] -eq 'tmux list-sessions -F #{session_name}') 'tmux: repassa os argumentos'
    Assert ($null -eq $b.Rc -and $null -eq $c.Rc) 'tmux: estouro devolve codigo nulo'
    Assert ($script:chamadas.Count -eq 2) 'tmux: depois de um estouro o tmux nao e chamado de novo'
    Assert ($script:avisos.Count -eq 1 -and $script:avisos[0] -match 'new-session') 'tmux: o estouro vira um aviso so, com o comando'
    Assert (@($script:itens) -contains 'multiplexador pendente') 'tmux: o estouro deixa o item do multiplexador pendente'
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
}
if ($script:falhas) { [Console]::WriteLine("$($script:falhas) falha(s)"); exit 1 }
[Console]::WriteLine('todos os testes passaram')
