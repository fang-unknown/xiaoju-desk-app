# XiaoJu Desk Windows SMTC (System Media Transport Controls) Watcher
# Zero-dependency WinRT script invoked silently by apps/desktop on Windows 10/11.
$ErrorActionPreference = 'SilentlyContinue'
$outJson = Join-Path $env:TEMP 'xiaoju_now_playing.json'
$outArt  = Join-Path $env:TEMP 'xiaoju_now_playing_art.bin'

Add-Type -AssemblyName System.Runtime.WindowsRuntime
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class WinTitleHelper {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int count);
    public static string GetActiveTitle() {
        var h = GetForegroundWindow();
        if (h == IntPtr.Zero) return "";
        var sb = new StringBuilder(256);
        return GetWindowText(h, sb, sb.Capacity) > 0 ? sb.ToString() : "";
    }
}
"@ -ErrorAction SilentlyContinue
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]

function Await-WinRT($op, $resultType) {
    $netTask = $asTaskGeneric.MakeGenericMethod($resultType).Invoke($null, @($op))
    $netTask.Wait(3000) | Out-Null
    if ($netTask.IsCompletedSuccessfully) { return $netTask.Result }
    return $null
}

$mgrType = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
$propType = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties, Windows.Media.Control, ContentType = WindowsRuntime]
$streamType = [Windows.Storage.Streams.IRandomAccessStreamWithContentType, Windows.Storage.Streams, ContentType = WindowsRuntime]
$readerType = [Windows.Storage.Streams.DataReader, Windows.Storage.Streams, ContentType = WindowsRuntime]
$uintType = [System.UInt32]

$mgr = Await-WinRT ($mgrType::RequestAsync()) $mgrType
if (-not $mgr) { exit 0 }

$lastArtKey = ''
while ($true) {
    try {
        $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() / 1000.0
        $session = $mgr.GetCurrentSession()
        if ($session) {
            $pb = $session.GetPlaybackInfo()
            $tl = $session.GetTimelineProperties()
            $props = Await-WinRT ($session.TryGetMediaPropertiesAsync()) $propType
            $isPlaying = ($pb -and $pb.PlaybackStatus -eq 4)
            $title = if ($props -and $props.Title) { [string]$props.Title } else { '' }
            $artist = if ($props -and $props.Artist) { [string]$props.Artist } else { '' }
            $album = if ($props -and $props.AlbumTitle) { [string]$props.AlbumTitle } else { '' }
            $dur = if ($tl -and $tl.EndTime) { [double]$tl.EndTime.TotalSeconds } else { 0.0 }
            $pos = if ($tl -and $tl.Position) { [double]$tl.Position.TotalSeconds } else { 0.0 }
            $client = if ($session.SourceAppUserModelId) { [string]$session.SourceAppUserModelId } else { 'Windows Media' }
            $pbType = if ($pb -and $pb.PlaybackType) { [string]$pb.PlaybackType } else { '' }
            $mediaType = if ($pbType -match 'Video|2') { 'video' } elseif ($pbType -match 'Music|1') { 'music' } else { '' }
            $winTitle = try { [WinTitleHelper]::GetActiveTitle() } catch { '' }

            $artHash = ''
            $artKey = "$artist|$title|$album"
            if ($props -and $props.Thumbnail) {
                $artHash = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($artKey)).Substring(0, [Math]::Min(16, [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($artKey)).Length))
                if ($artKey -ne $lastArtKey) {
                    $s = Await-WinRT ($props.Thumbnail.OpenReadAsync()) $streamType
                    if ($s -and $s.Size -gt 0 -and $s.Size -lt 5242880) {
                        $sz = [uint32]$s.Size
                        $dr = [Windows.Storage.Streams.DataReader]::new($s.GetInputStreamAt(0))
                        $loadOp = $dr.LoadAsync($sz)
                        Await-WinRT $loadOp $uintType | Out-Null
                        $bytes = New-Object byte[] $sz
                        $dr.ReadBytes($bytes)
                        [System.IO.File]::WriteAllBytes($outArt, $bytes)
                        $dr.Dispose()
                        $s.Dispose()
                        $lastArtKey = $artKey
                    }
                }
            }

            $obj = @{
                is_playing  = [bool]$isPlaying
                title       = $title
                artist      = $artist
                album       = $album
                duration    = $dur
                elapsed     = $pos
                rate        = if ($isPlaying) { 1.0 } else { 0.0 }
                ts          = $now
                art_hash     = $artHash
                client_bundle = $client
                client_name  = $client
                media_type   = $mediaType
                window_title = $winTitle
                updated_at   = $now
            }
        } else {
            $obj = @{
                is_playing = $false; title = ''; artist = ''; album = ''
                duration = 0.0; elapsed = 0.0; rate = 0.0; ts = $now
                art_hash = ''; client_bundle = ''; client_name = ''; media_type = ''; window_title = ''; updated_at = $now
            }
        }
        $json = $obj | ConvertTo-Json -Compress
        [System.IO.File]::WriteAllText($outJson, $json, [System.Text.UTF8Encoding]::new($false))
    } catch {}
    Start-Sleep -Milliseconds 900
}
