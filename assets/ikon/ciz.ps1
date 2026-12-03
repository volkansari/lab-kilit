# Lab Kilit simgesi: altın asma kilit tutan penguen (özgün çizim).
#
# Windows PowerShell + System.Drawing (GDI+) ile çizilir; ek program gerekmez.
#   powershell -ExecutionPolicy Bypass -File assets\ikon\ciz.ps1
# Çıktılar bu klasöre yazılır:
#   lab-kilit-<boyut>.png  (16 ... 1024)
#   lab-kilit.ico          (16, 24, 32, 48, 64, 128, 256; Windows .exe ve kurulum simgesi)
#
# Tüm çizim 1024x1024'lük bir tasarım alanında yapılır ve her boyut için ölçeklenir.

Add-Type -AssemblyName System.Drawing
$ErrorActionPreference = 'Stop'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path

function C([string]$hex, [int]$a = 255) {
    $h = $hex.TrimStart('#')
    [System.Drawing.Color]::FromArgb($a, [Convert]::ToInt32($h.Substring(0, 2), 16), [Convert]::ToInt32($h.Substring(2, 2), 16), [Convert]::ToInt32($h.Substring(4, 2), 16))
}

function RoundRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    $p
}

function Fill($g, $brush, $path) { $g.FillPath($brush, $path) }

function Ellipse([float]$cx, [float]$cy, [float]$rx, [float]$ry, [float]$angle = 0) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $p.AddEllipse($cx - $rx, $cy - $ry, 2 * $rx, 2 * $ry)
    if ($angle -ne 0) {
        $m = New-Object System.Drawing.Drawing2D.Matrix
        $m.RotateAt($angle, (New-Object System.Drawing.PointF($cx, $cy)))
        $p.Transform($m)
    }
    $p
}

function Solid([string]$hex, [int]$a = 255) { New-Object System.Drawing.SolidBrush (C $hex $a) }

function Grad([float]$y1, [float]$y2, [string]$c1, [string]$c2) {
    New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.PointF(0, $y1)), (New-Object System.Drawing.PointF(0, $y2)), (C $c1), (C $c2)
}

function Draw-Icon([int]$size, [string]$mode = "yuvarlak") {
    # yuvarlak: köşeleri yuvarlatılmış simge (masaüstü)
    # kare: tam kare arka plan (iOS ve Android köşeleri kendisi keser)
    # on: yalnızca penguen, şeffaf arka plan, Android uyarlanabilir simgenin güvenli alanına sığacak kadar küçük
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.CompositingQuality = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.ScaleTransform($size / 1024.0, $size / 1024.0)

    # Arka plan: lacivert (uygulamanın ana rengi)
    $bg = if ($mode -eq "kare") { RoundRect 0 0 1024 1024 1 } else { RoundRect 64 64 896 896 196 }
    if ($mode -ne "on") {
    Fill $g (Grad 64 960 "#2563B0" "#0F2D57") $bg
    # Üstte hafif parlaklık
    $gloss = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.PointF(0, 64)), (New-Object System.Drawing.PointF(0, 560)), (C '#FFFFFF' 46), (C '#FFFFFF' 0)
    # Fırça bitiş noktasından sonra tekrarlamasın diye yalnızca üst bölgeye, köşelere kırpılarak çizilir.
    $g.SetClip($bg)
    $g.FillRectangle($gloss, 0, 0, 1024, 558)
    $g.ResetClip()
    }
    if ($mode -eq "on") {
        # Uyarlanabilir simgede görünür daire çapı ~%61: penguen ortada küçültülür.
        $g.TranslateTransform(512, 530)
        $g.ScaleTransform(0.66, 0.66)
        $g.TranslateTransform(-512, -530)
    }

    # Gölge
    Fill $g (Solid '#000000' 70) (Ellipse 512 872 250 36)

    # Kanatlar (gövdenin arkasında)
    $dark = Solid '#1C2230'
    Fill $g $dark (Ellipse 300 590 62 170 28)
    Fill $g $dark (Ellipse 724 590 62 170 -28)

    # Gövde ve baş: tek parça yumurta biçimi
    Fill $g (Grad 170 860 '#2B3345' '#151A25') (Ellipse 512 520 252 340)

    # Beyaz göğüs ve yüz
    $white = Grad 260 860 '#FFFFFF' '#DCE3EE'
    Fill $g $white (Ellipse 512 610 182 236)
    Fill $g $white (Ellipse 512 360 150 112)

    # Gözler
    Fill $g (Solid '#151A25') (Ellipse 452 345 34 40)
    Fill $g (Solid '#151A25') (Ellipse 572 345 34 40)
    Fill $g (Solid '#FFFFFF') (Ellipse 462 332 11 12)
    Fill $g (Solid '#FFFFFF') (Ellipse 582 332 11 12)

    # Yanaklar
    Fill $g (Solid '#FF8FA3' 110) (Ellipse 412 410 30 18)
    Fill $g (Solid '#FF8FA3' 110) (Ellipse 612 410 30 18)

    # Gaga
    $beak = New-Object System.Drawing.Drawing2D.GraphicsPath
    $beak.AddBezier(452, 398, 480, 384, 544, 384, 572, 398)
    $beak.AddBezier(572, 398, 560, 430, 532, 452, 512, 456)
    $beak.AddBezier(512, 456, 492, 452, 464, 430, 452, 398)
    $beak.CloseFigure()
    Fill $g (Grad 384 456 '#FFC23D' '#F08A12') $beak

    # Ayaklar
    $foot = Grad 830 880 '#FFB02E' '#E87F0C'
    Fill $g $foot (Ellipse 432 858 78 30)
    Fill $g $foot (Ellipse 592 858 78 30)

    # Asma kilit: halka
    $shackle = New-Object System.Drawing.Pen (C '#C9D2DE'), 38
    $shackle.StartCap = 'Round'; $shackle.EndCap = 'Round'
    $g.DrawArc($shackle, 437, 488, 150, 160, 180, 180)
    $g.DrawLine($shackle, 437, 568, 437, 612)
    $g.DrawLine($shackle, 587, 568, 587, 612)

    # Asma kilit: gövde
    Fill $g (Grad 590 780 '#FFD45C' '#E39A0B') (RoundRect 392 590 240 190 40)
    Fill $g (Solid '#FFFFFF' 60) (RoundRect 410 604 204 40 20)
    # Anahtar deliği
    Fill $g (Solid '#5A3B00') (Ellipse 512 668 24 24)
    $kh = New-Object System.Drawing.Drawing2D.GraphicsPath
    $kh.AddPolygon([System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF(498, 676)),
        (New-Object System.Drawing.PointF(526, 676)),
        (New-Object System.Drawing.PointF(534, 736)),
        (New-Object System.Drawing.PointF(490, 736))))
    Fill $g (Solid '#5A3B00') $kh

    # Kanat uçları kilidi tutar (kilidin önünde)
    Fill $g $dark (Ellipse 392 690 40 74 -40)
    Fill $g $dark (Ellipse 632 690 40 74 40)

    $g.Dispose()
    $bmp
}

$pngs = @{}
foreach ($s in 16, 24, 32, 48, 64, 128, 256, 512, 1024) {
    $bmp = Draw-Icon $s
    $file = Join-Path $dir "lab-kilit-$s.png"
    $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $pngs[$s] = [System.IO.File]::ReadAllBytes($file)
}

# ICO: PNG sıkıştırmalı girişler (Windows Vista ve sonrası)
$sizes = 16, 24, 32, 48, 64, 128, 256
$ms = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $ms
$w.Write([UInt16]0); $w.Write([UInt16]1); $w.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
foreach ($s in $sizes) {
    $b = if ($s -ge 256) { 0 } else { $s }
    $w.Write([byte]$b); $w.Write([byte]$b); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([UInt16]1); $w.Write([UInt16]32)
    $w.Write([UInt32]$pngs[$s].Length); $w.Write([UInt32]$offset)
    $offset += $pngs[$s].Length
}
foreach ($s in $sizes) { $w.Write($pngs[$s]) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $dir 'lab-kilit.ico'), $ms.ToArray())
# Lab Kilit Mobil (Flutter): flutter_launcher_icons bu dosyalardan Android ve iOS simgelerini üretir.
$mobil = Join-Path $dir '..\..\mobil\assets\ikon'
New-Item -ItemType Directory -Force $mobil | Out-Null
foreach ($m in @(@('kare', 'kare-1024.png'), @('on', 'on-1024.png'))) {
    $bmp = Draw-Icon 1024 $m[0]
    $bmp.Save((Join-Path $mobil $m[1]), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}
# Uygulama içindeki Hakkında sayfası için
Copy-Item (Join-Path $dir 'lab-kilit-256.png') (Join-Path $mobil 'lab-kilit-256.png') -Force

Write-Output "Simgeler oluşturuldu: $dir"
