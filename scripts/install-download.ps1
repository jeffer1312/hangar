# Download com teto para o arquivo inteiro, para os scripts\install-*.ps1 (dot-source). O -TimeoutSec do
# Invoke-WebRequest vale por pedido, nao pelo download: uma transferencia parada no meio segurava o
# instalador sem nada na tela. Mesma regra do Get-Download do bootstrap.ps1, que nao pode depender
# deste arquivo (roda por irm | iex, antes de existir checkout ou pacote).
# Arquivo so em ASCII: o PowerShell 5.1 le sem BOM como cp1252.

# Baixa <url> em <arquivo>. https nunca segue redirecionamento para http; file:// so serve ao teste.
# $segundos e o teto do download inteiro, nao de cada leitura. Falha = excecao com o motivo.
function Get-Download([string]$url, [string]$arquivo, [int]$segundos) {
    $https = $url.StartsWith('https://')
    $prazo = [DateTime]::UtcNow.AddSeconds($segundos)
    $resta = { $ms = [int]($prazo - [DateTime]::UtcNow).TotalMilliseconds; if ($ms -le 0) { throw "o download passou de $segundos s" }; $ms }
    for ($salto = 0; $salto -lt 6; $salto++) {
        $req = [Net.WebRequest]::Create($url)
        $req.Timeout = & $resta
        if ($req -is [Net.HttpWebRequest]) {
            $req.AllowAutoRedirect = $false
            $req.ReadWriteTimeout = & $resta
            $req.UserAgent = 'hangar-install'
        }
        $resp = $null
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
            }
            $fluxo = $resp.GetResponseStream()
            $gravado = [IO.File]::Create($arquivo)
            try {
                $buf = New-Object byte[] 65536
                while ($true) {
                    if ($fluxo.CanTimeout) { $fluxo.ReadTimeout = & $resta }
                    $n = $fluxo.Read($buf, 0, $buf.Length)
                    if ($n -le 0) { break }
                    $gravado.Write($buf, 0, $n)
                    $null = & $resta
                }
            } finally { $gravado.Dispose(); $fluxo.Dispose() }
            return
        } finally { if ($resp) { $resp.Close() } }
    }
    throw "redirecionamentos demais em $url"
}

# O texto (UTF-8) de <url>, pelo mesmo teto. Para os manifestos .json das releases.
function Get-DownloadText([string]$url, [int]$segundos) {
    $tmp = [IO.Path]::GetTempFileName()
    try {
        Get-Download $url $tmp $segundos
        return [IO.File]::ReadAllText($tmp, [Text.Encoding]::UTF8)
    } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}
