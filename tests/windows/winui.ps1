# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
<#
.SYNOPSIS
GUI test of the draft with WinUI 3: starts it with a configuration of its own and drives its window
through UI Automation, as a screen reader would, without mouse or keys. It needs a desktop session,
and no other Kudari of the same user may run.

    tests/windows/winui.ps1 [path\to\kudari-winui.exe]

Without a path, it takes the build of cargo, crates\winui\target\debug\kudari-winui.exe. With
KUDARI_GUI_KEEP set to a directory, a picture of the screen stays there after a failure.
#>
param([string] $Program)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Program) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'crates\winui\target' }
    $Program = Join-Path $target 'debug\kudari-winui.exe'
}
if (-not (Test-Path $Program)) {
    Write-Host "No kudari-winui at $Program; build it in crates\winui with: cargo build"
    exit 2
}
if (Get-Process kudari, kudari-windows, kudari-winui -ErrorAction SilentlyContinue) {
    Write-Host 'Kudari runs already; the test needs to be the only one.'
    exit 2
}

$failures = 0
function Test-Check([string] $name, [bool] $passed, [string] $more = '') {
    if ($passed) {
        Write-Host "ok    $name"
    } else {
        Write-Host "FAIL  $name"
        if ($more) { Write-Host "      $more" }
        $script:failures++
    }
}

# A configuration of its own, so that the test touches nothing of the user's.
$work = (New-Item -ItemType Directory -Force (Join-Path ([IO.Path]::GetTempPath()) "kudari-winui-$PID")).FullName
$ini = Join-Path $work 'Kudari-WinUI\kudari.ini'
New-Item -ItemType Directory -Force (Split-Path $ini) | Out-Null
Set-Content $ini "[Behavior]`nOpenAfterStart=true`n[Dialogs]`nFirstRun=false`n[Shortcuts]`ntoggle-window-state=Ctrl+Alt+Home"
$log = Join-Path $work 'log.txt'
$saved = $env:APPDATA, $env:LANGUAGE
$env:APPDATA = $work
# The texts that the test looks for are the English ones of the code.
$env:LANGUAGE = 'en'
# An entry of the user's own comes back at the end.
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Get-Entry {
    $item = Get-Item -LiteralPath $runKey -ErrorAction SilentlyContinue
    if ($item) { $item.GetValue('Kudari-WinUI') }
}
$savedEntry = Get-Entry
$process = Start-Process $Program -PassThru -RedirectStandardError $log -WorkingDirectory $work

$Automation = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]
$Type = [System.Windows.Automation.ControlType]
$ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)

# Waits up to `seconds` for `condition` to give something.
function Wait-For([scriptblock] $condition, [double] $seconds = 5) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        # What goes while someone looks at it is not there.
        $result = try { & $condition } catch [System.Windows.Automation.ElementNotAvailableException] { $null }
        if ($result) { return $result }
        Start-Sleep -Milliseconds 50
    } while ($clock.Elapsed.TotalSeconds -lt $seconds)
    return $null
}

function Get-Windows {
    $Automation::RootElement.FindAll($Scope::Children, $ByProcess)
}

# All that has the name, in every window of Kudari, and is of the type if there is one.
function Find-All([string] $name, $type = $null) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, $name)
    foreach ($window in Get-Windows) {
        foreach ($element in $window.FindAll($Scope::Subtree, $condition)) {
            if (-not $type -or $element.Current.ControlType -eq $type) { $element }
        }
    }
}

function Find-Element([string] $name, $type = $null, [double] $seconds = 5) {
    Wait-For { Find-All $name $type | Select-Object -First 1 } $seconds
}

# Clicks, switches or chooses what has the name, whichever it takes.
function Invoke-Element([string] $name, $type = $null) {
    [bool] (Wait-For {
        foreach ($element in Find-All $name $type) {
            $pattern = $null
            if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
                $pattern.Invoke()
                return $true
            }
            if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) {
                $pattern.Toggle()
                return $true
            }
            if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref] $pattern)) {
                $pattern.Select()
                return $true
            }
        }
    })
}

function Get-TabCount {
    @(Find-All 'Close Session' $Type::Button).Count
}

function Get-Setting([string] $key) {
    $line = Get-Content $ini | Where-Object { $_ -match "^$key=" } | Select-Object -Last 1
    if ($line) { $line.Substring($key.Length + 1) } else { '' }
}

# The text of the terminal, as a screen reader gets it.
function Get-Output {
    foreach ($element in Find-All 'Terminal' $Type::Document) {
        $pattern = $null
        if ($element.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref] $pattern)) {
            return $pattern.DocumentRange.GetText(-1)
        }
    }
}

# The dialog about Kudari, by a part of its text.
function Find-About {
    $texts = New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty, $Type::Text)
    foreach ($window in Get-Windows) {
        $window.FindAll($Scope::Descendants, $texts) | Where-Object { $_.Current.Name -like '*a rewrite of Yakuake*' }
    }
}

# The window of the terminals while it shows.
function Get-Shown {
    Get-Windows | Where-Object { $_.Current.Name -eq 'Kudari' -and -not $_.Current.IsOffscreen } | Select-Object -First 1
}

try {
    Test-Check 'the window opens' ([bool] (Wait-For { Get-Shown } 20))
    $buttons = 'New Session', 'New Session With', 'Keep open when the focus moves elsewhere', 'Open Menu', 'Quit'
    $missing = @($buttons | Where-Object { -not (Find-Element $_ $Type::Button) })
    Test-Check 'the bar has its buttons' ($missing.Count -eq 0) "missing: $($missing -join ', ')"
    $read = Wait-For { Get-Output | Where-Object { $_ -match '>' } } 20
    Test-Check 'a screen reader reads the prompt in the terminal' ([bool] $read)

    $tabs = Wait-For { Get-TabCount }
    [void] (Invoke-Element 'New Session' $Type::Button)
    Test-Check 'a new session gets a tab' ([bool] (Wait-For { (Get-TabCount) -eq $tabs + 1 }))
    [void] (Invoke-Element 'Close Session' $Type::Button)
    Test-Check 'the close button of a tab closes its session' ([bool] (Wait-For { (Get-TabCount) -eq $tabs }))

    [void] (Invoke-Element 'Open Menu')
    [void] (Invoke-Element 'About Kudari')
    Test-Check 'the about dialog opens from the menu' ([bool] (Wait-For { Find-About }))
    [void] (Invoke-Element 'Close' $Type::Button)
    Test-Check 'and closes' ([bool] (Wait-For { -not (Find-About) }))

    [void] (Invoke-Element 'Open Menu')
    [void] (Invoke-Element 'Settings')
    # Each page by a setting that only it has; the shortcuts page by an action.
    $pages = [ordered] @{
        'Window' = 'Show the tab bar'
        'Appearance' = 'Draw terminals'
        'Terminal' = 'Font family'
        'Terminal Behavior' = 'Shell'
        'Security' = 'Allow AI agents to read terminals'
        'Shortcuts' = 'Full Screen Mode'
        'Behavior' = 'Show an icon in the system tray'
    }
    $unseen = @($pages.Keys | Where-Object {
        -not (Invoke-Element $_ $Type::ListItem) -or -not (Find-Element $pages[$_])
    })
    Test-Check 'every page of the settings shows' ($unseen.Count -eq 0) "not shown: $($unseen -join ', ')"

    $start = 'Start Kudari when you log in'
    $before = Get-Entry
    [void] (Invoke-Element $start $Type::Button)
    $changed = [bool] (Wait-For { [bool] (Get-Entry) -ne [bool] $before })
    [void] (Invoke-Element $start $Type::Button)
    $back = [bool] (Wait-For { [bool] (Get-Entry) -eq [bool] $before })
    Test-Check 'a switch lets Windows start Kudari at logon, and no longer' ($changed -and $back) "entry: $(Get-Entry)"

    # The surface is made anew, with the terminals still in it.
    [void] (Invoke-Element 'Appearance' $Type::ListItem)
    $choice = Find-Element 'Draw terminals' $Type::ComboBox
    foreach ($way in ('With the processor', 'cpu'), ('On the graphics card', 'gpu')) {
        if ($choice) {
            $choice.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
            [void] (Invoke-Element $way[0] $Type::ListItem)
        }
        $kept = Wait-For { (Get-Setting 'Renderer') -eq $way[1] }
        Test-Check "terminals can be drawn $($way[0].ToLower())" ($kept -and -not $process.HasExited -and [bool] (Get-Output))
    }

    foreach ($step in 'hides', 'shows') {
        $second = Start-Process $Program -PassThru -WorkingDirectory $work
        $ended = $second.WaitForExit(10000)
        $done = Wait-For { [bool] (Get-Shown) -eq ($step -eq 'shows') }
        Test-Check "another start $step the window" ($ended -and [bool] $done)
    }

    [void] (Invoke-Element 'Quit' $Type::Button)
    Test-Check 'the quit button ends Kudari' ($process.WaitForExit(10000))
    $errors = @(Get-Content $log | Where-Object { $_ -match '^kudari: |panicked' })
    Test-Check 'nothing went wrong meanwhile' ($errors.Count -eq 0) ($errors -join "`n      ")
} catch {
    Test-Check "the test runs through: $($_.Exception.Message)" $false $_.ScriptStackTrace
} finally {
    if ($failures -and $env:KUDARI_GUI_KEEP) {
        $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
        $graphics = [System.Drawing.Graphics]::FromImage($image)
        $graphics.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
        $image.Save((Join-Path $env:KUDARI_GUI_KEEP 'winui.png'))
        Copy-Item $log $env:KUDARI_GUI_KEEP
    }
    if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force; [void] $process.WaitForExit(5000) }
    if ($null -ne $savedEntry) {
        Set-ItemProperty $runKey -Name 'Kudari-WinUI' -Value $savedEntry
    } elseif ($null -ne (Get-Entry)) {
        Remove-ItemProperty $runKey -Name 'Kudari-WinUI'
    }
    $env:APPDATA, $env:LANGUAGE = $saved
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
Write-Host $(if ($failures) { "$failures checks failed" } else { 'All checks passed' })
exit [int] [bool] $failures
