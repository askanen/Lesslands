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

function Get-Bounded([string]$Url, [int]$Max) {
    try {
        $response = Invoke-WebRequest -Uri $Url -UseBasicParsing -MaximumRedirection 0 `
            -TimeoutSec 15 -UserAgent "lesslands-fetch-jwks" -Headers @{ "Accept-Encoding" = "identity" }
    } catch {
        Fail "cannot fetch ${Url}: $($_.Exception.Message)"
    }
    if ($response.StatusCode -ne 200) { Fail "$Url answered $($response.StatusCode)" }
    $content = $response.Content
    if ($content -is [byte[]]) { $body = [Text.Encoding]::UTF8.GetString($content) } else { $body = [string]$content }
    if ([Text.Encoding]::UTF8.GetByteCount($body) -gt $Max) { Fail "$Url answered more than $Max bytes" }
    return $body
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
