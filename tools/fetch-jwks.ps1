param(
    [string]$Out = "jwks.json",
    [string]$Version = "1.26.70"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$DiscoveryMax = 262144
$DocumentMax = 65536

function Fail([string]$Message) {
    Write-Error "fetch-jwks: $Message" -ErrorAction Continue
    exit 1
}

function Test-Trusted([string]$Url) {
    $uri = $null
    if (-not [Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri)) { return $false }
    return $uri.Scheme -eq "https" -and $uri.IsDefaultPort -and
        $uri.Host.EndsWith(".minecraft-services.net", [StringComparison]::OrdinalIgnoreCase) -and
        [string]::IsNullOrEmpty($uri.Query) -and [string]::IsNullOrEmpty($uri.UserInfo)
}

Add-Type -AssemblyName System.Net.Http

function Get-Bounded([string]$Url, [int]$Max) {
    $handler = New-Object System.Net.Http.HttpClientHandler
    $handler.AllowAutoRedirect = $false
    $handler.AutomaticDecompression = [Net.DecompressionMethods]::None
    $client = New-Object System.Net.Http.HttpClient($handler)
    $client.Timeout = [TimeSpan]::FromSeconds(15)
    $client.DefaultRequestHeaders.UserAgent.ParseAdd("lesslands-fetch-jwks")
    $client.DefaultRequestHeaders.AcceptEncoding.ParseAdd("identity")
    $deadline = New-Object System.Threading.CancellationTokenSource ([TimeSpan]::FromSeconds(30))
    $response = $null
    $stream = $null
    try {
        try {
            $response = $client.GetAsync($Url, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $deadline.Token).GetAwaiter().GetResult()
        } catch {
            Fail "cannot fetch ${Url}: $($_.Exception.Message)"
        }
        $status = [int]$response.StatusCode
        if ($status -ne 200) { Fail "$Url answered $status" }
        $declared = $response.Content.Headers.ContentLength
        if ($null -ne $declared -and $declared -gt $Max) { Fail "$Url answered more than $Max bytes" }
        $buffer = New-Object byte[] ($Max + 1)
        $total = 0
        try {
            $stream = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
            while ($total -le $Max) {
                $read = $stream.ReadAsync($buffer, $total, $buffer.Length - $total, $deadline.Token).GetAwaiter().GetResult()
                if ($read -le 0) { break }
                $total += $read
            }
        } catch {
            Fail "cannot read ${Url}: $($_.Exception.Message)"
        }
        if ($total -gt $Max) { Fail "$Url answered more than $Max bytes" }
        return [Text.Encoding]::UTF8.GetString($buffer, 0, $total)
    } finally {
        if ($null -ne $stream) { $stream.Dispose() }
        if ($null -ne $response) { $response.Dispose() }
        $client.Dispose()
        $deadline.Dispose()
    }
}

if ($Version -notmatch '^[0-9]+(\.[0-9]+)*$') { Fail "bad game version '$Version'" }
if ($PSVersionTable.PSVersion.Major -lt 6) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
}

$discoveryUrl = "https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/$Version"
$discovery = Get-Bounded $discoveryUrl $DiscoveryMax
try {
    $issuer = [string]($discovery | ConvertFrom-Json).result.serviceEnvironments.auth.prod.issuer
} catch {
    Fail "the discovery answer has no auth issuer"
}
if ([string]::IsNullOrEmpty($issuer)) { Fail "no auth issuer in the discovery answer" }
$issuer = $issuer.TrimEnd("/")
if (-not (Test-Trusted $issuer)) { Fail "unexpected issuer '$issuer'" }

$document = Get-Bounded "$issuer/.well-known/openid-configuration" $DocumentMax
try {
    $parsed = $document | ConvertFrom-Json
    $jwksUri = [string]$parsed.jwks_uri
    $declared = [string]$parsed.issuer
} catch {
    Fail "the OpenID document has no jwks_uri or issuer"
}
if (-not (Test-Trusted $jwksUri)) { Fail "unexpected jwks_uri '$jwksUri'" }
if ($declared.TrimEnd("/") -ne $issuer) { Fail "the OpenID document names issuer '$declared'" }

$keys = Get-Bounded $jwksUri $DocumentMax
try {
    $rsa = @(($keys | ConvertFrom-Json).keys | Where-Object { $_.kty -eq "RSA" })
} catch {
    Fail "the key set is not a JSON key set"
}
if ($rsa.Count -eq 0) { Fail "the key set has no RSA key" }

$target = [IO.Path]::GetFullPath([IO.Path]::Combine((Get-Location -PSProvider FileSystem).ProviderPath, $Out))
$dir = [IO.Path]::GetDirectoryName($target)
if (-not (Test-Path -LiteralPath $dir -PathType Container)) { Fail "folder $dir does not exist" }
$tmp = Join-Path $dir (".jwks." + [Guid]::NewGuid().ToString("N"))
try {
    [IO.File]::WriteAllText($tmp, $keys.Trim() + "`n", (New-Object Text.UTF8Encoding $false))
    if (Test-Path -LiteralPath $target) {
        [IO.File]::Replace($tmp, $target, [NullString]::Value)
    } else {
        [IO.File]::Move($tmp, $target)
    }
} finally {
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
}
Write-Output "fetch-jwks: wrote $($rsa.Count) keys to $target"
