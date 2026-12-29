$ErrorActionPreference = "Stop"

$Repo = "fang-unknown/xiaoju-desk-app"
$ApiUrl = "https://api.github.com/repos/$Repo/releases/latest"

Write-Host "==> Checking latest XiaoJu Desk release on GitHub..." -ForegroundColor Cyan
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$Headers = @{ "Accept" = "application/vnd.github+json"; "User-Agent" = "xiaoju-desk-installer" }

try {
    $Release = Invoke-RestMethod -Uri $ApiUrl -Headers $Headers
} catch {
    Write-Host "[ERROR] Failed to fetch latest release from $ApiUrl" -ForegroundColor Red
    Write-Host "        No published GitHub Release found yet (or network/rate-limit error)." -ForegroundColor Yellow
    Write-Host "        Check: https://github.com/$Repo/releases" -ForegroundColor Yellow
    exit 1
}

$Tag = $Release.tag_name
if ($Tag -notmatch '^v[0-9]+[.][0-9]+[.][0-9]+$') { throw "Invalid release tag" }
if (-not [Environment]::Is64BitOperatingSystem) { throw "Windows x64 required" }
$Name = "XiaoJu.Desk_$($Tag.Substring(1))_x64-setup.exe"
$Url = "https://github.com/$Repo/releases/download/$Tag/$Name"
$Asset = $Release.assets | Where-Object { $_.browser_download_url -ceq $Url } | Select-Object -First 1
if (-not $Asset -or $Asset.digest -notmatch '^sha256:[a-f0-9]{64}$') {
    throw "No verified Windows x64 package available"
}
$BaseUrl = "https://github.com/$Repo/releases/download/$Tag"
$Client = New-Object Net.WebClient
$Rsa = [System.Security.Cryptography.RSA]::Create()
try {
    $Key = New-Object System.Security.Cryptography.RSAParameters
    $Key.Modulus = [Convert]::FromBase64String([IO.File]::ReadAllText((Join-Path $PSScriptRoot "release-modulus.b64")))
    $Key.Exponent = [byte[]](1,0,1)
    $Rsa.ImportParameters($Key)
    $Manifest = $Client.DownloadData("$BaseUrl/SHA256SUMS")
    $Signature = $Client.DownloadData("$BaseUrl/SHA256SUMS.sig")
    if (-not $Rsa.VerifyData($Manifest, $Signature, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)) {
        throw "Invalid release signature"
    }
    if (([Text.Encoding]::UTF8.GetString($Manifest) -split "`n") -cnotcontains "$($Asset.digest.Substring(7))  $Name") {
        throw "Package missing from signed release"
    }
} finally {
    $Rsa.Dispose()
    $Client.Dispose()
}
$TmpFile = Join-Path $env:TEMP ("xiaoju-" + [guid]::NewGuid().ToString() + ".exe")
try {
    Invoke-WebRequest -Uri $Url -OutFile $TmpFile -UseBasicParsing
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $TmpFile).Hash -ne $Asset.digest.Substring(7)) {
        throw "SHA-256 mismatch. Install cancelled."
    }
    $Proc = Start-Process -FilePath $TmpFile -Wait -PassThru
    if ($Proc.ExitCode -ne 0) { throw "Installer exited with code $($Proc.ExitCode)" }
} finally {
    Remove-Item -LiteralPath $TmpFile -Force -ErrorAction SilentlyContinue
}
Write-Host "[OK] XiaoJu Desk $Tag installed successfully!" -ForegroundColor Green
