# png2ico.ps1 - single 256x256 PNG-payload ICO (Windows accepts PNG at 256 only)
param([Parameter(Mandatory)][string]$Png, [string]$Out)
Add-Type -AssemblyName System.Drawing
if (-not $Out) { $Out = [IO.Path]::ChangeExtension($Png,'.ico') }
$src = [System.Drawing.Image]::FromFile((Resolve-Path $Png).Path)
$bmp = New-Object System.Drawing.Bitmap 256,256
$g   = [System.Drawing.Graphics]::FromImage($bmp)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.DrawImage($src,0,0,256,256)
$g.Dispose(); $src.Dispose()
$ms = New-Object System.IO.MemoryStream
$bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
[byte[]]$payload = $ms.ToArray()
$ms.Dispose()

$head = New-Object System.Collections.Generic.List[byte]
$head.AddRange([byte[]](0,0))            # reserved
$head.AddRange([byte[]](1,0))            # type: icon
$head.AddRange([byte[]](1,0))            # count
$head.AddRange([byte[]](0,0,0,0))        # 256x256, no palette, reserved
$head.AddRange([byte[]](1,0))            # planes
$head.AddRange([byte[]](32,0))           # bpp
$head.AddRange([BitConverter]::GetBytes([uint32]$payload.Length))
$head.AddRange([byte[]](22,0,0,0))       # offset

$file = New-Object System.Collections.Generic.List[byte]
$file.AddRange($head)
$file.AddRange($payload)
[IO.File]::WriteAllBytes((Join-Path (Get-Location) $Out), $file.ToArray())
"wrote $Out ($((Get-Item $Out).Length) bytes, payload $($payload.Length))"