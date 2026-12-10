<#
    Generates assets/patate-fip.ico, the Windows icon of the executable.

    The mark is the player's own ASCII logo -- a sweet potato broadcasting
    radio waves -- drawn as vectors so every size in the .ico is crisp.

    Usage:
        powershell -ExecutionPolicy Bypass -File assets/make-icon.ps1
        powershell -ExecutionPolicy Bypass -File assets/make-icon.ps1 -PreviewDir out

    -PreviewDir also writes a PNG per size, which is handy for checking the
    result at 16x16 without opening the .ico in Explorer.
#>
param(
    [string]$Output = (Join-Path $PSScriptRoot 'patate-fip.ico'),
    [string]$PreviewDir = ''
)

Add-Type -AssemblyName System.Drawing

$Sizes = @(16, 24, 32, 48, 64, 128, 256)

# Flat palette, warm like a sweet potato on a dark terminal.
$TileTop    = [System.Drawing.Color]::FromArgb(255, 0x24, 0x1E, 0x19)
$TileBottom = [System.Drawing.Color]::FromArgb(255, 0x10, 0x0D, 0x0B)
$PotatoFill = [System.Drawing.Color]::FromArgb(255, 0xF3, 0xD7, 0xA3)
$PotatoEye  = [System.Drawing.Color]::FromArgb(255, 0xC2, 0x9B, 0x63)
$WaveInner  = [System.Drawing.Color]::FromArgb(255, 0xFF, 0xB2, 0x4D)
$WaveOuter  = [System.Drawing.Color]::FromArgb(255, 0xE0, 0x5C, 0x2C)

function New-RoundedRectPath([single]$X, [single]$Y, [single]$W, [single]$H, [single]$R) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $R * 2
    $p.AddArc($X, $Y, $d, $d, 180, 90)
    $p.AddArc($X + $W - $d, $Y, $d, $d, 270, 90)
    $p.AddArc($X + $W - $d, $Y + $H - $d, $d, $d, 0, 90)
    $p.AddArc($X, $Y + $H - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

# An irregular closed blob: a lumpy ellipse, which is what a potato is.
# Four anchors on an ellipse, each with its own radius multiplier, joined by
# cubic segments whose control points sit near the tangent points.
function New-PotatoPath([single]$Cx, [single]$Cy, [single]$Rx, [single]$Ry, [single]$TiltDeg) {
    $lobes = @(1.06, 0.93, 1.01, 0.90)
    $tilt = $TiltDeg * [Math]::PI / 180

    function Point([single]$Angle, [single]$Mul) {
        return New-Object System.Drawing.PointF (
            [single]($Cx + [Math]::Cos($Angle) * $Rx * $Mul)),
            ([single]($Cy + [Math]::Sin($Angle) * $Ry * $Mul))
    }

    $anchors = @()
    for ($i = 0; $i -lt 4; $i++) {
        $anchors += Point ($tilt + $i * [Math]::PI / 2) $lobes[$i]
    }

    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $p.StartFigure()
    for ($i = 0; $i -lt 4; $i++) {
        $j = ($i + 1) % 4
        $a1 = $anchors[$i]
        $a2 = $anchors[$j]
        $c1 = Point ($tilt + $i * [Math]::PI / 2 + 0.50) $lobes[$i]
        $c2 = Point ($tilt + $j * [Math]::PI / 2 - 0.50) $lobes[$j]
        $p.AddBezier($a1, $c1, $c2, $a2)
    }
    $p.CloseFigure()
    return $p
}

function Draw-Icon([int]$Size) {
    $bmp = New-Object System.Drawing.Bitmap $Size, $Size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # Work in a 256x256 design space and scale to the requested size.
    $s = $Size / 256.0
    $g.ScaleTransform($s, $s)

    # Tile
    $tile = New-RoundedRectPath 0 0 256 256 54
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush (
        (New-Object System.Drawing.PointF 128, 0), (New-Object System.Drawing.PointF 128, 256),
        $TileTop, $TileBottom)
    $g.FillPath($brush, $tile)
    $brush.Dispose()

    # Broadcast waves, two on each side of the potato.
    $penWidth = [Math]::Max(18.0, 2.0 / $s * 0.9)
    foreach ($wave in @(@(68, $WaveInner), @(97, $WaveOuter))) {
        $r = $wave[0]
        $pen = New-Object System.Drawing.Pen ($wave[1]), ([single]$penWidth)
        $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
        $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
        $box = New-Object System.Drawing.RectangleF ([single](128 - $r)), ([single](128 - $r)), ([single]($r * 2)), ([single]($r * 2))
        $g.DrawArc($pen, $box, -34, 68)
        $g.DrawArc($pen, $box, 146, 68)
        $pen.Dispose()
    }

    # Potato
    $potato = New-PotatoPath 128 128 44 35 -20
    $fill = New-Object System.Drawing.SolidBrush $PotatoFill
    $g.FillPath($fill, $potato)
    $fill.Dispose()

    # Eyes are only legible from 24 px up.
    if ($Size -ge 24) {
        $eyeBrush = New-Object System.Drawing.SolidBrush $PotatoEye
        foreach ($e in @(@(140, 120, 3.4), @(124, 139, 3.0), @(150, 137, 2.6))) {
            $g.FillEllipse($eyeBrush, ([single]($e[0] - $e[2])), ([single]($e[1] - $e[2])), ([single]($e[2] * 2)), ([single]($e[2] * 2)))
        }
        $eyeBrush.Dispose()
    }

    $potato.Dispose()
    $tile.Dispose()
    $g.Dispose()
    return $bmp
}

# Build every size, then pack the PNGs into an .ico container.
$frames = @()
foreach ($size in $Sizes) {
    $bmp = Draw-Icon $size
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $frames += , @{ Size = $size; Data = $ms.ToArray() }
    if ($PreviewDir) {
        if (-not (Test-Path $PreviewDir)) { New-Item -ItemType Directory -Path $PreviewDir -Force | Out-Null }
        $bmp.Save((Join-Path $PreviewDir ("icon-{0}.png" -f $size)), [System.Drawing.Imaging.ImageFormat]::Png)
    }
    $ms.Dispose()
    $bmp.Dispose()
}

$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
$w.Write([uint16]0)                       # reserved
$w.Write([uint16]1)                       # type: icon
$w.Write([uint16]$frames.Count)

$offset = 6 + 16 * $frames.Count
foreach ($frame in $frames) {
    $dim = if ($frame.Size -ge 256) { 0 } else { $frame.Size }
    $w.Write([byte]$dim)                  # width  (0 means 256)
    $w.Write([byte]$dim)                  # height (0 means 256)
    $w.Write([byte]0)                     # palette entries
    $w.Write([byte]0)                     # reserved
    $w.Write([uint16]1)                   # colour planes
    $w.Write([uint16]32)                  # bits per pixel
    $w.Write([uint32]$frame.Data.Length)
    $w.Write([uint32]$offset)
    $offset += $frame.Data.Length
}
foreach ($frame in $frames) { $w.Write($frame.Data) }
$w.Flush()

$dir = Split-Path -Parent $Output
if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
[System.IO.File]::WriteAllBytes($Output, $out.ToArray())
$w.Dispose()
$out.Dispose()

Write-Host ("wrote {0} ({1} bytes, sizes: {2})" -f $Output, (Get-Item $Output).Length, ($Sizes -join ', '))


