<#
.SYNOPSIS
    Draws SwitchForm's app icon (assets\SwitchForm.ico, 16-256 px) and a preview sheet.

.DESCRIPTION
    A rounded square with a violet-to-sky gradient and a soft top sheen, white headphones, and from 32 px up a
    round badge with swap arrows. Every shape is drawn here (no font glyphs, so the icon is the project's own).
    Each size is drawn at 4x and scaled down, and the small sizes (16-24 px) drop the badge and use heavier
    strokes so they stay readable. The .ico holds PNG images (Windows Vista and later read them at every size).

.PARAMETER Preview
    Also write assets\icon-preview.png: every size at 1x, and the large ones on dark and light backgrounds.
#>
param([switch]$Preview)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$assets = Join-Path $PSScriptRoot '..\assets'
New-Item -ItemType Directory -Force $assets | Out-Null

$top = [System.Drawing.Color]::FromArgb(255, 0x7B, 0x5C, 0xFA)     # violet
$bottom = [System.Drawing.Color]::FromArgb(255, 0x1F, 0xA8, 0xF0)  # sky
$deep = [System.Drawing.Color]::FromArgb(255, 0x5A, 0x3F, 0xE0)

function New-RoundRect([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $p = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    $p
}

# Headphones centred on (cx, cy), `size` wide: a band over the top and two ear cups. `weight` scales the strokes.
function Draw-Headphones($g, [System.Drawing.Color]$color, [single]$cx, [single]$cy, [single]$size, [single]$weight) {
    $r = $size * 0.40                       # the band's radius
    $band = $size * 0.095 * $weight
    $cupW = $size * 0.23 * [math]::Min($weight, 1.15)
    $cupH = $size * 0.40
    $bandY = $cy + $size * 0.02             # the band's centre: its ends are level with the cups' tops
    $pen = [System.Drawing.Pen]::new($color, $band)
    $pen.StartCap = 'Round'; $pen.EndCap = 'Round'
    $g.DrawArc($pen, $cx - $r, $bandY - $r, 2 * $r, 2 * $r, 180, 180)
    $brush = [System.Drawing.SolidBrush]::new($color)
    foreach ($side in -1, 1) {
        $x = $cx + $side * $r - $cupW / 2
        $cup = New-RoundRect $x ($bandY - $size * 0.04) $cupW $cupH ($cupW * 0.42)
        $g.FillPath($brush, $cup)
    }
    $pen.Dispose(); $brush.Dispose()
}

# Two arrows passing each other (right on top, left below), centred on (cx, cy) in a `size` box.
function Draw-SwapArrows($g, [System.Drawing.Color]$color, [single]$cx, [single]$cy, [single]$size) {
    $pen = [System.Drawing.Pen]::new($color, $size * 0.13)
    $pen.StartCap = 'Round'; $pen.EndCap = 'Flat'
    $brush = [System.Drawing.SolidBrush]::new($color)
    $half = $size * 0.42
    $head = $size * 0.26
    foreach ($dir in 1, -1) {
        $y = $cy - $dir * $size * 0.19
        $tip = $cx + $dir * $half
        $g.DrawLine($pen, $cx - $dir * $half, $y, $tip - $dir * $head * 0.6, $y)
        $points = [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new($tip, $y),
            [System.Drawing.PointF]::new($tip - $dir * $head, $y - $head * 0.62),
            [System.Drawing.PointF]::new($tip - $dir * $head, $y + $head * 0.62))
        $g.FillPolygon($brush, $points)
    }
    $pen.Dispose(); $brush.Dispose()
}

function New-Icon([int]$size) {
    $k = 4
    $S = [single]($size * $k)
    $big = [System.Drawing.Bitmap]::new([int]$S, [int]$S, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($big)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)

    $small = $size -le 24
    $inset = if ($small) { $S * 0.02 } else { $S * 0.055 }
    $w = $S - 2 * $inset
    $card = New-RoundRect $inset $inset $w $w ($w * 0.24)

    # Soft shadow under the card (large sizes only).
    if (-not $small) {
        for ($i = 4; $i -ge 1; $i--) {
            $sh = New-RoundRect $inset ($inset + $S * 0.012 * $i) $w $w ($w * 0.24)
            $b = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(14, 20, 10, 60))
            $g.FillPath($b, $sh)
        }
    }

    $rect = [System.Drawing.RectangleF]::new($inset, $inset, $w, $w)
    $grad = [System.Drawing.Drawing2D.LinearGradientBrush]::new($rect, $top, $bottom, [single]55)
    $g.FillPath($grad, $card)

    # Sheen: a white wash over the top half, fading out.
    $g.SetClip($card)
    $sheenRect = [System.Drawing.RectangleF]::new($inset, $inset, $w, $w * 0.55)
    $sheen = [System.Drawing.Drawing2D.LinearGradientBrush]::new($sheenRect,
        [System.Drawing.Color]::FromArgb(56, 255, 255, 255), [System.Drawing.Color]::FromArgb(0, 255, 255, 255), [single]90)
    $g.FillRectangle($sheen, $sheenRect)
    $g.ResetClip()
    # Hairline edge.
    $edge = [System.Drawing.Pen]::new([System.Drawing.Color]::FromArgb(70, 255, 255, 255), [single]($S * 0.012))
    $g.DrawPath($edge, $card)

    $white = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::White)
    $shade = [System.Drawing.Color]::FromArgb(60, 30, 10, 90)
    if ($small) {
        Draw-Headphones $g ([System.Drawing.Color]::White) ($S / 2) ($S * 0.47) ($w * 0.70) 1.45
    } else {
        $hx = $S * 0.45; $hy = $S * 0.43; $hs = $w * 0.56
        Draw-Headphones $g $shade $hx ($hy + $S * 0.015) $hs 1.0
        Draw-Headphones $g ([System.Drawing.Color]::White) $hx $hy $hs 1.0

        # Badge: a white disc with violet swap arrows, ringed in the card colour.
        $r = $w * 0.185
        $bx = $inset + $w - $r * 1.0
        $by = $inset + $w - $r * 1.0
        $ring = [System.Drawing.SolidBrush]::new($bottom)
        $g.FillEllipse($ring, $bx - $r * 1.18, $by - $r * 1.18, $r * 2.36, $r * 2.36)
        $g.FillEllipse($white, $bx - $r, $by - $r, $r * 2, $r * 2)
        Draw-SwapArrows $g $deep $bx $by ($r * 1.2)
    }
    $g.Dispose()

    $out = [System.Drawing.Bitmap]::new($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g2 = [System.Drawing.Graphics]::FromImage($out)
    $g2.InterpolationMode = 'HighQualityBicubic'
    $g2.PixelOffsetMode = 'HighQuality'
    $g2.CompositingQuality = 'HighQuality'
    $g2.DrawImage($big, 0, 0, $size, $size)
    $g2.Dispose(); $big.Dispose()
    $out
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 96, 128, 256
$images = @{}
foreach ($s in $sizes) { $images[$s] = New-Icon $s }

# The .ico: a directory of PNG images.
$pngs = foreach ($s in $sizes) {
    $ms = [System.IO.MemoryStream]::new()
    $images[$s].Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    , $ms.ToArray()
}
$ico = [System.IO.MemoryStream]::new()
$bw = [System.IO.BinaryWriter]::new($ico)
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]
    $bw.Write([byte]($s % 256)); $bw.Write([byte]($s % 256)); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32)
    $bw.Write([uint32]$pngs[$i].Length); $bw.Write([uint32]$offset)
    $offset += $pngs[$i].Length
}
foreach ($p in $pngs) { $bw.Write($p) }
$bw.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $assets 'SwitchForm.ico'), $ico.ToArray())
Write-Host "wrote assets\SwitchForm.ico ($($sizes -join ', ') px)"

if ($Preview) {
    $W = 900; $H = 420
    $sheet = [System.Drawing.Bitmap]::new($W, $H)
    $g = [System.Drawing.Graphics]::FromImage($sheet)
    $g.Clear([System.Drawing.Color]::FromArgb(255, 32, 32, 32))
    $g.FillRectangle([System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(255, 243, 243, 243)), 0, 210, $W, 210)
    foreach ($band in 0, 1) {
        $x = 16
        foreach ($s in $sizes) {
            if ($s -gt 128) { continue }
            $g.DrawImage($images[$s], $x, 16 + 210 * $band + (128 - $s) / 2, $s, $s)
            $x += $s + 16
        }
        $g.DrawImage($images[256], $W - 16 - 178, 16 + 210 * $band, 178, 178)
    }
    $g.Dispose()
    $sheet.Save((Join-Path $assets 'icon-preview.png'), [System.Drawing.Imaging.ImageFormat]::Png)
    Write-Host 'wrote assets\icon-preview.png'
}
