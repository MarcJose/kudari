# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
<#
.SYNOPSIS
Makes the Windows packages of Kudari: a ZIP archive and an MSIX package with the program,
Qt, the runtime of Visual C++, the console host of Windows Terminal and the licenses, the
program and the package signed.

.DESCRIPTION
    tools/windows-package.ps1 -Out dist [-Certificate signing.pfx] [-Timestamp] [-Sbom crates.cdx.json]

Needs Qt for MSVC (qmake and windeployqt on the path, QMAKE set for cxx-qt), the Windows
SDK, Visual Studio with the C++ tools, and Python. The certificate signs both; its subject
becomes the publisher of the package. Its password comes from the environment variable
KUDARI_CERTIFICATE_PASSWORD. Without a certificate, the script makes a throwaway
self-signed one, enough for checks. -Timestamp has the signatures timestamped, so that
they stay valid after the certificate expired. -Sbom completes the SBOM of the crates,
from cargo-cyclonedx, with Qt, the runtime and the console host of Windows Terminal.

Writes to OUT: kudari-VERSION-x86_64-windows.zip, .msix, .cer (the public certificate
for users to trust), and with -Sbom .cdx.json.
#>
param(
    [Parameter(Mandatory)] [string] $Out,
    [string] $Certificate,
    [switch] $Timestamp,
    [string] $Sbom
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest

# The texts of the licenses of Qt, which Kudari uses under the LGPL 3.
$QtLicenses = @{
    'LGPL-3.0-only.txt' = 'da7eabb7bafdf7d3ae5e9f223aa5bdc1eece45ac569dc21b3b037520b4464768'
    'GPL-3.0-only.txt'  = '8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903'
}
$QtLicenseUrl = 'https://raw.githubusercontent.com/qt/qtbase/v6.12.1/LICENSES'
# The console host of Windows Terminal and the conpty.dll that starts it, from the package
# Microsoft.Windows.Console.ConPTY; tools/update-pins.py renews both lines.
$ConPtyVersion = '1.25.261109001'
$ConPtySha256 = '3d77f535df848e44225c2a8912ac844fecb23f3057732b639f3034b587496f09'
$TimestampUrl = 'http://timestamp.digicert.com'

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = "kudari-$version"
# MSIX wants four numbers and nothing after them.
$packageVersion = ($version -split '-')[0] + '.0'
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$work = (New-Item -ItemType Directory -Force (Join-Path ([IO.Path]::GetTempPath()) "kudari-package-$PID")).FullName
# The directory in the archive: the same for every version, as the entry that starts Kudari at
# logon names the program in it, and winget puts it on the path.
$stage = Join-Path $work 'kudari'

function Find-Tool([string] $tool) {
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $found = Get-ChildItem $kits -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+\.\d+$' |
        Sort-Object { [version] $_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName "x64\$tool" } | Where-Object { Test-Path $_ } |
        Select-Object -First 1
    if (-not $found) { throw "No $tool in the Windows SDK" }
    $found
}
$makeappx = Find-Tool 'makeappx.exe'
$signtool = Find-Tool 'signtool.exe'

# The certificate goes into the store of the user for signtool, which then needs no
# password on its command line, and out again at the end.
$X509 = 'System.Security.Cryptography.X509Certificates'
$keep = [Security.Cryptography.X509Certificates.X509KeyStorageFlags] 'PersistKeySet, UserKeySet'
if ($Certificate) {
    $password = $env:KUDARI_CERTIFICATE_PASSWORD
    if (-not $password) { throw 'KUDARI_CERTIFICATE_PASSWORD is not set' }
    $signer = New-Object "$X509.X509Certificate2" ((Resolve-Path $Certificate).Path, $password, $keep)
} else {
    Write-Host 'No certificate: signing with a throwaway one.'
    $key = [Security.Cryptography.RSA]::Create(3072)
    $request = New-Object "$X509.CertificateRequest" ('CN=Kudari Test', $key,
        [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $request.CertificateExtensions.Add((New-Object "$X509.X509KeyUsageExtension" (
        [Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature, $true)))
    $codeSigning = New-Object Security.Cryptography.OidCollection
    [void] $codeSigning.Add((New-Object Security.Cryptography.Oid '1.3.6.1.5.5.7.3.3'))
    $request.CertificateExtensions.Add((New-Object "$X509.X509EnhancedKeyUsageExtension" ($codeSigning, $false)))
    $request.CertificateExtensions.Add((New-Object "$X509.X509BasicConstraintsExtension" ($false, $false, 0, $true)))
    $made = $request.CreateSelfSigned([DateTimeOffset]::Now.AddMinutes(-5), [DateTimeOffset]::Now.AddDays(2))
    # Through PKCS #12, so that Windows keeps the key for signtool.
    $signer = New-Object "$X509.X509Certificate2" ($made.Export('Pfx', 'throwaway'), 'throwaway', $keep)
}
$store = New-Object "$X509.X509Store" ('My', 'CurrentUser')
$store.Open('ReadWrite')
$store.Add($signer)
function Invoke-Sign([string] $file) {
    $arguments = @('sign', '/fd', 'SHA256', '/sha1', $signer.Thumbprint, '/s', 'My')
    if ($Timestamp) { $arguments += @('/tr', $TimestampUrl, '/td', 'SHA256') }
    & $signtool @arguments $file
}

try {
    $target = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    # Control Flow Guard: indirect calls of the own code, Rust and C++, go only to functions
    # that the program names as targets.
    $env:RUSTFLAGS = '-C control-flow-guard'
    $env:CFLAGS = '/guard:cf'
    $env:CXXFLAGS = '/guard:cf'
    cargo +stable build --locked --release --package kudari-windows --package kudari-console
    New-Item -ItemType Directory $stage | Out-Null
    # Users know the program as kudari; its crate needs another name next to the one of KDE.
    Copy-Item (Join-Path $target 'release\kudari-windows.exe') (Join-Path $stage 'kudari.exe')
    # Shells find kudari.com before kudari.exe, and wait for it, as it is a program of the
    # console: it runs the commands of kudari.exe for them.
    Copy-Item (Join-Path $target 'release\kudari-console.exe') (Join-Path $stage 'kudari.com')

    # Qt, with the QML modules that the pages import; Windows brings Direct3D along. Neither
    # the QML debugger (`qmltooling`) nor touch input over the network (`generic`) is used, and
    # the translations of Qt are needed only for the languages of Kudari that Qt has as well.
    # Nor TLS or the state of the network, which the local socket between two starts of Kudari
    # does without.
    $texts = qtpaths --query QT_INSTALL_TRANSLATIONS
    $languages = @((Get-ChildItem po -Directory).Name | Where-Object { Test-Path (Join-Path $texts "qtbase_$_.qm") })
    if ($languages -notcontains 'de') { throw "No translations of Qt in $texts" }
    windeployqt --release --no-compiler-runtime --no-opengl-sw --no-system-d3d-compiler `
        --skip-plugin-types qmltooling,generic,tls,networkinformation --translations ($languages -join ',') `
        --qmldir crates\windows\qml --qmldir crates\qt\qml --dir $stage (Join-Path $stage 'kudari.exe')
    # windeployqt takes every style that QtQuick.Controls might load. Kudari sets FluentWinUI3,
    # which builds on Fusion and Basic, so the other styles and the native one stay out.
    foreach ($style in 'Material', 'Imagine', 'Universal', 'Windows') {
        Remove-Item -Recurse (Join-Path $stage "qml\QtQuick\Controls\$style")
        Remove-Item (Join-Path $stage "Qt6QuickControls2$style*.dll")
    }
    Remove-Item -Recurse (Join-Path $stage 'qml\QtQuick\NativeStyle')
    Remove-Item (Join-Path $stage 'Qt6QuickNativeStyle.dll')
    # Qt tries every image format it has, while Kudari shows only PNG, which QtGui reads
    # itself, and SVG.
    Remove-Item (Join-Path $stage 'imageformats\qjpeg.dll'), (Join-Path $stage 'imageformats\qgif.dll')

    # The runtime of Visual C++ next to the program, as the package cannot run its installer.
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $studio = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $redist = Get-ChildItem (Join-Path $studio 'VC\Redist\MSVC') -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+$' |
        Sort-Object { [version] $_.Name } -Descending | Select-Object -First 1
    $runtime = Get-ChildItem (Join-Path $redist.FullName 'x64') -Directory -Filter 'Microsoft.VC*.CRT' | Select-Object -First 1
    $dumpbin = Get-ChildItem (Join-Path $studio 'VC\Tools\MSVC') -Recurse -Filter dumpbin.exe |
        Where-Object FullName -Match 'Hostx64\\x64' | Select-Object -First 1

    # conpty.dll starts OpenConsole.exe beside it as the console host of the terminals, in place
    # of the one of Windows, which takes the output of programs many times slower. Where
    # OpenConsole.exe is missing or blocked, conpty.dll takes the one of Windows.
    $conptyPackage = Join-Path $work 'conpty.zip'
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$ConPtyVersion/microsoft.windows.console.conpty.$ConPtyVersion.nupkg" -OutFile $conptyPackage
    if ((Get-FileHash $conptyPackage -Algorithm SHA256).Hash -ne $ConPtySha256) { throw 'Unexpected package of ConPTY' }
    $conpty = Join-Path $work 'conpty'
    Expand-Archive $conptyPackage $conpty
    foreach ($file in 'runtimes\win-x64\native\conpty.dll', 'build\native\runtimes\x64\OpenConsole.exe') {
        $path = Join-Path $conpty $file
        $signature = Get-AuthenticodeSignature $path
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation,*') {
            throw "$file is not signed by Microsoft"
        }
        Copy-Item $path $stage
    }

    # Of the runtime only the libraries that something in the package imports, and those that
    # they import in turn.
    do {
        $imported = foreach ($file in Get-ChildItem $stage -Recurse -Include *.exe, *.com, *.dll) {
            & $dumpbin.FullName /nologo /dependents $file.FullName | ForEach-Object { $_.Trim() } |
                Where-Object { $_ -match '^[\w.-]+\.dll$' -and (Test-Path (Join-Path $runtime.FullName $_)) }
        }
        $missing = @($imported | Sort-Object -Unique | Where-Object { -not (Test-Path (Join-Path $stage $_)) })
        foreach ($library in $missing) { Copy-Item (Join-Path $runtime.FullName $library) (Join-Path $stage $library.ToLowerInvariant()) }
    } while ($missing.Count -gt 0)
    $runtimeFiles = (Get-ChildItem $stage -Filter *.dll | Where-Object { Test-Path (Join-Path $runtime.FullName $_.Name) }).Name -join ', '

    $licenses = (New-Item -ItemType Directory (Join-Path $stage 'licenses')).FullName
    Copy-Item LICENSES\MIT.txt (Join-Path $licenses 'Kudari-MIT.txt')
    # The crates of the Windows build, which links some that Linux does not.
    Copy-Item THIRD_PARTY_LICENSES-windows (Join-Path $licenses 'THIRD_PARTY_LICENSES.txt')
    foreach ($file in $QtLicenses.Keys) {
        $path = Join-Path $licenses "Qt-$file"
        Invoke-WebRequest "$QtLicenseUrl/$file" -OutFile $path
        if ((Get-FileHash $path -Algorithm SHA256).Hash -ne $QtLicenses[$file]) { throw "Unexpected text of $file" }
    }
    @'
Copyright (c) Microsoft Corporation. All rights reserved.

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED *AS IS*, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@ | Set-Content (Join-Path $licenses 'ConPTY-MIT.txt') -Encoding utf8NoBOM
    $qtVersion = (qmake -query QT_VERSION).Trim()
    @"
Kudari $version is under the MIT license, in Kudari-MIT.txt. The Rust crates it is built
from are listed with their licenses in THIRD_PARTY_LICENSES.txt.

It uses Qt $qtVersion, unchanged, under the GNU Lesser General Public License version 3, in
Qt-LGPL-3.0-only.txt with the GNU General Public License it refers to in
Qt-GPL-3.0-only.txt. The Qt libraries are the Qt6*.dll files and the plugins and QML
modules beside them, which can be replaced by others of the same version. The source of
Qt is at https://download.qt.io/official_releases/qt/.

The runtime of Microsoft Visual C++ $($redist.Name) ($runtimeFiles) is redistributed
under the license terms of Microsoft Visual Studio.

conpty.dll and OpenConsole.exe, of Windows Terminal, come unchanged from the package
Microsoft.Windows.Console.ConPTY $ConPtyVersion, under the MIT license in ConPTY-MIT.txt.
Their source is at https://github.com/microsoft/terminal.
"@ | Set-Content (Join-Path $licenses 'README.txt') -Encoding utf8NoBOM

    Invoke-Sign (Join-Path $stage 'kudari.exe')
    Invoke-Sign (Join-Path $stage 'kudari.com')

    $zip = Join-Path $Out "$name-x86_64-windows.zip"
    Compress-Archive -Path $stage -DestinationPath $zip -Force

    # The package: the same files, with the manifest and the logos.
    $layout = Join-Path $work 'msix'
    Copy-Item $stage $layout -Recurse
    # The alias of the package must start a program named .exe: kudari.com under that name.
    Copy-Item (Join-Path $stage 'kudari.com') (Join-Path $layout 'kudari-console.exe')
    # Rendered from the icon by tools/icons.py, like the icon of the program.
    Copy-Item crates\windows\package\Assets (Join-Path $layout 'Assets') -Recurse
    $manifest = (Get-Content crates\windows\package\AppxManifest.xml -Raw).
        Replace('@VERSION@', $packageVersion).
        Replace('@PUBLISHER@', [Security.SecurityElement]::Escape($signer.Subject))
    Set-Content (Join-Path $layout 'AppxManifest.xml') $manifest -Encoding utf8NoBOM -NoNewline
    $msix = Join-Path $Out "$name-x86_64-windows.msix"
    & $makeappx pack /o /h SHA256 /d $layout /p $msix
    Invoke-Sign $msix

    [IO.File]::WriteAllBytes((Join-Path $Out "$name-x86_64-windows.cer"), $signer.Export('Cert'))

    if ($Sbom) {
        $cdx = Join-Path $Out "$name-x86_64-windows.cdx.json"
        python tools/windows_sbom.py $Sbom $stage $qtVersion $redist.Name $ConPtyVersion | Set-Content $cdx -Encoding utf8NoBOM
    }
    Get-ChildItem $Out | ForEach-Object { Write-Host $_.FullName }
} finally {
    $store.Remove($signer)
    $store.Close()
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
