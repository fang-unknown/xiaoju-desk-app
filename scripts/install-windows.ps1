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
$Asset = $Release.assets | Where-Object { $_.name -match 'setup\.exe$|\.exe$' } | Select-Object -First 1
if (-not $Asset) {
    $Asset = $Release.assets | Where-Object { $_.name -match '\.msi$' } | Select-Object -First 1
}

if (-not $Asset) {
    Write-Host "[ERROR] No Windows installer (.exe/.msi) found in release $Tag." -ForegroundColor Red
    Write-Host "        Check: https://github.com/$Repo/releases" -ForegroundColor Yellow
    exit 1
}

$TmpFile = Join-Path $env:TEMP $Asset.name
Write-Host "==> Downloading $Tag ($($Asset.name))..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $TmpFile -UseBasicParsing

# Stop running instance cleanly so installer can replace files
$Running = Get-Process -Name "xiaoju-desk-app" -ErrorAction SilentlyContinue
if ($Running) {
    Write-Host "==> Stopping running XiaoJu Desk..." -ForegroundColor Yellow
    $Running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 800
}

Write-Host "==> Installing $Tag..." -ForegroundColor Cyan
if ($TmpFile.ToLower().EndsWith(".msi")) {
    $Proc = Start-Process -FilePath "msiexec.exe" -ArgumentList "/i `"$TmpFile`" /passive" -Wait -PassThru
    if ($Proc.ExitCode -ne 0 -and $Proc.ExitCode -ne 3010) {
        Write-Error "MSI installer exited with code: $($Proc.ExitCode)"
        exit $Proc.ExitCode
    }
} else {
    $Proc = Start-Process -FilePath $TmpFile -Wait -PassThru
    if ($Proc.ExitCode -ne 0) {
        Write-Error "Installer exited with code: $($Proc.ExitCode)"
        exit $Proc.ExitCode
    }
}

Remove-Item -Path $TmpFile -Force -ErrorAction SilentlyContinue
Write-Host "[OK] XiaoJu Desk $Tag installed successfully!" -ForegroundColor Green
