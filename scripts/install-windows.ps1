$ErrorActionPreference = "Stop"

$Repo = "fang-unknown/xiaoju-desk-app"
$ApiUrl = "https://api.github.com/repos/$Repo/releases/latest"

Write-Host "==> 正在查询 GitHub Releases 最新版本..." -ForegroundColor Cyan
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$Headers = @{ "Accept" = "application/vnd.github+json"; "User-Agent" = "xiaoju-desk-installer" }
$Release = Invoke-RestMethod -Uri $ApiUrl -Headers $Headers
$Tag = $Release.tag_name

$Asset = $Release.assets | Where-Object { $_.name -match 'setup\.exe$|\.exe$' } | Select-Object -First 1
if (-not $Asset) {
    $Asset = $Release.assets | Where-Object { $_.name -match '\.msi$' } | Select-Object -First 1
}

if (-not $Asset) {
    Write-Error "未在最新 Release ($Tag) 中找到 Windows 安装包，请前往 https://github.com/$Repo/releases 查看。"
    exit 1
}

$TmpFile = Join-Path $env:TEMP $Asset.name
Write-Host "==> 正在下载 $Tag ($($Asset.name))..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $TmpFile -UseBasicParsing

# Stop running instance cleanly so installer can replace files
$Running = Get-Process -Name "xiaoju-desk-app" -ErrorAction SilentlyContinue
if ($Running) {
    Write-Host "==> 正在关闭运行中的 XiaoJu Desk..." -ForegroundColor Yellow
    $Running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 800
}

Write-Host "==> 正在安装 $Tag..." -ForegroundColor Cyan
if ($TmpFile.ToLower().EndsWith(".msi")) {
    $Proc = Start-Process -FilePath "msiexec.exe" -ArgumentList "/i `"$TmpFile`" /passive" -Wait -PassThru
    if ($Proc.ExitCode -ne 0 -and $Proc.ExitCode -ne 3010) {
        Write-Error "MSI 安装退出码异常: $($Proc.ExitCode)"
        exit $Proc.ExitCode
    }
} else {
    $Proc = Start-Process -FilePath $TmpFile -Wait -PassThru
    if ($Proc.ExitCode -ne 0) {
        Write-Error "安装程序退出码异常: $($Proc.ExitCode)"
        exit $Proc.ExitCode
    }
}

Remove-Item -Path $TmpFile -Force -ErrorAction SilentlyContinue
Write-Host "✓ XiaoJu Desk $Tag 安装完成！" -ForegroundColor Green
