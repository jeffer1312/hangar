# Vigia dos testes no CI do Windows: o executável de teste que passa de $Minutes minutos tem a pilha de todas
# as threads (e as dos filhos) gravada pelo cdb sem parar o processo, para a trava mostrar onde parou.
param([Parameter(Mandatory)][string]$Out, [int]$Minutes = 15)

$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe'
if (-not (Test-Path $cdb)) {
    Set-Content -Path $Out -Value 'cdb.exe ausente no runner: teste travado sai sem pilha'
    exit 0
}
$seen = @{}
while ($true) {
    $limit = (Get-Date).AddMinutes(-$Minutes)
    $stuck = Get-Process | Where-Object {
        $_.Path -like '*\target\debug\*' -and $_.Name -notlike 'build-script*' -and $_.StartTime -lt $limit -and -not $seen.ContainsKey($_.Id)
    }
    foreach ($test in $stuck) {
        $seen[$test.Id] = $true
        $ids = @($test.Id) + @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($test.Id)" | ForEach-Object ProcessId)
        foreach ($id in $ids) {
            $path = (Get-Process -Id $id -ErrorAction SilentlyContinue).Path
            Add-Content -Path $Out -Value "=== $(Get-Date -Format o) pid $id $path"
            $dump = Join-Path ([IO.Path]::GetTempPath()) "cdb-$id.txt"
            $attach = Start-Process -FilePath $cdb -ArgumentList "-pv -p $id -c `".reload /f; ~*kn 80; qd`"" -NoNewWindow -PassThru -RedirectStandardOutput $dump
            $null = $attach.Handle
            # O cdb preso no anexo pararia a vigia: os outros travados ficariam sem pilha.
            if (-not $attach.WaitForExit(120000)) {
                $attach.Kill()
                Add-Content -Path $Out -Value 'cdb passou de 2 min e foi encerrado'
            }
            $text = Get-Content -Path $dump -Raw -ErrorAction SilentlyContinue
            if ([string]::IsNullOrWhiteSpace($text)) {
                Add-Content -Path $Out -Value "cdb não produziu pilha (saída $($attach.ExitCode))"
            } else {
                Add-Content -Path $Out -Value $text
            }
        }
    }
    Start-Sleep -Seconds 30
}
