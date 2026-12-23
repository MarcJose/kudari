# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
<#
.SYNOPSIS
GUI test of the Windows front end: starts Kudari with a configuration of its own and
drives its window through UI Automation, as a screen reader would, without mouse or keys.
It needs a desktop session, and no other Kudari of the same user may run, as the window
and the pipe for agents belong to one per user.

    tests/windows/gui.ps1 [path\to\kudari.exe]

Without a path, it takes the build of cargo, target\debug\kudari-windows.exe.
#>
param([string] $Program)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Program) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $Program = Join-Path $target 'debug\kudari-windows.exe'
}
if (-not (Test-Path $Program)) {
    Write-Host "No kudari-windows at $Program; build it with: cargo build -p kudari-windows"
    exit 2
}
# kudari.exe in the packages, kudari-windows.exe as cargo builds it.
if (Get-Process kudari, kudari-windows -ErrorAction SilentlyContinue) {
    Write-Host 'Kudari runs already; the test needs to be the only one.'
    exit 2
}

$failures = 0
function Test-Check([string] $name, [bool] $passed) {
    if ($passed) {
        Write-Host "ok    $name"
    } else {
        Write-Host "FAIL  $name"
        $script:failures++
    }
}

# A configuration of its own, so that the test touches nothing of the user's.
$work = (New-Item -ItemType Directory -Force (Join-Path ([IO.Path]::GetTempPath()) "kudari-gui-$PID")).FullName
$ini = Join-Path $work 'Kudari\kudari.ini'
New-Item -ItemType Directory -Force (Split-Path $ini) | Out-Null
# The shortcut is a key that has no letter: Windows used to refuse those.
Set-Content $ini "[Behavior]`nOpenAfterStart=true`n[Dialogs]`nFirstRun=false`n[Shortcuts]`ntoggle-window-state=Ctrl+Alt+Home"
$log = Join-Path $work 'log.txt'
$env:APPDATA = $work
$env:QT_FORCE_STDERR_LOGGING = '1'
# The texts the test looks for are the English ones of the code.
$env:LANGUAGE = 'en'
# Kudari decides how many frames wait for the screen, unless the user does.
Remove-Item Env:QT_D3D_MAX_FRAME_LATENCY -ErrorAction SilentlyContinue
# A library named conpty.dll in the working directory, as in a folder Kudari is started from:
# Kudari must not load it. A copy of version.dll does nothing when loaded.
$planted = Join-Path $work 'conpty.dll'
Copy-Item (Join-Path $env:SystemRoot 'System32\version.dll') $planted
# Without its package, Kudari starts at logon by a value under Run, which the list of startup
# apps of Windows can switch off: here it is named and switched off there, which counts as off.
# A value of the registry, or $null where there is none.
function Get-Value([string] $key) {
    $item = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
    if ($item) { $item.GetValue('Kudari') }
}
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approvedKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
# A new user may have neither of them.
foreach ($key in $runKey, $approvedKey) { if (-not (Test-Path $key)) { New-Item -Force $key | Out-Null } }
# Values of a Kudari of the user's own come back at the end.
$savedRun = Get-Value $runKey
$savedApproved = Get-Value $approvedKey
Set-ItemProperty $runKey -Name Kudari -Value '"C:\elsewhere\kudari.exe"'
Set-ItemProperty $approvedKey -Name Kudari -Type Binary -Value ([byte[]] (3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
$process = Start-Process $Program -PassThru -RedirectStandardError $log -WorkingDirectory $work

$Automation = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]
$ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)

# Waits up to `seconds` for `condition` to give something.
function Wait-For([scriptblock] $condition, [double] $seconds = 5) {
    $until = (Get-Date).AddSeconds($seconds)
    do {
        $result = & $condition
        if ($result) { return $result }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $until)
    return $null
}

# The windows of Kudari: the one of the terminals, its menus, dialogs and the settings.
function Get-Windows {
    $Automation::RootElement.FindAll($Scope::Children, $ByProcess)
}

# What the windows hold that fits the condition. A window can close between the list of the
# windows and the search in it: it has nothing more to find then.
function Find-InWindows($condition, $windows = (Get-Windows)) {
    foreach ($window in $windows) {
        try {
            $window.FindAll($Scope::Descendants, $condition)
        } catch {
            # PowerShell wraps what the method throws, once or more.
            $thrown = $_.Exception
            while ($thrown -and $thrown -isnot [System.Windows.Automation.ElementNotAvailableException]) { $thrown = $thrown.InnerException }
            if (-not $thrown) { throw }
        }
    }
}

function Find-All([string] $name) {
    Find-InWindows (New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, $name))
}

function Find-Element([string] $name, [double] $seconds = 5) {
    Wait-For { Find-All $name | Select-Object -First 1 } $seconds
}

function Find-ByType([System.Windows.Automation.ControlType] $type) {
    Find-InWindows (New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty, $type))
}

# Whether the element is still there: one of a window that closed is not.
function Test-Present($element) {
    try {
        [void] $element.Current.Name
        return $true
    } catch [System.Windows.Automation.ElementNotAvailableException] {
        return $false
    }
}

# Clicks what has the name and can be clicked. Qt lets labels be invoked as well, to no
# effect, so they do not count, and what can be switched is switched.
function Invoke-Element([string] $name) {
    $refused = @{ Error = $null }
    $done = Wait-For {
        foreach ($element in Find-All $name) {
            if ($element.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text) {
                continue
            }
            $pattern = $null
            if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) {
                $pattern.Toggle()
                return $true
            }
            if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
                try {
                    $pattern.Invoke()
                } catch {
                    # A click that closes the window, as Quit does, can come back with an error
                    # once the element is gone: it was done. One that is still there was
                    # refused, as by a window that is just opening or closing, with
                    # E_UNEXPECTED: it is found and clicked again until the wait ends.
                    if (-not (Wait-For { if (-not (Test-Present $element)) { $true } } 2)) {
                        $refused.Error = $_
                        continue
                    }
                }
                return $true
            }
        }
    }
    if (-not $done -and $refused.Error) { throw $refused.Error }
    return [bool] $done
}

function Get-TabCount {
    @(Find-ByType ([System.Windows.Automation.ControlType]::TabItem)).Count
}

function Get-Setting([string] $key) {
    $line = Get-Content $ini | Where-Object { $_ -match "^$key=" } | Select-Object -Last 1
    if ($line) { $line.Substring($key.Length + 1) } else { '' }
}

try {
    $window = Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15
    Test-Check 'the window opens' ($null -ne $window)
    Test-Check 'Windows takes Ctrl+Alt+Home as the shortcut' (-not (Select-String -Quiet 'refused the shortcut' $log))

    $buttons = 'New Session', 'New Session With', 'Keep open when the focus moves elsewhere', 'Open Menu', 'Quit'
    $missing = @($buttons | Where-Object { -not (Find-Element $_ 3) })
    Test-Check 'the bar has its buttons' ($missing.Count -eq 0)
    if ($missing) { Write-Host "      missing: $($missing -join ', ')" }

    $tabs = Wait-For { Get-TabCount }
    [void] (Invoke-Element 'New Session')
    Test-Check 'a new session gets a tab' ($null -ne (Wait-For { if ((Get-TabCount) -eq $tabs + 1) { $true } }))
    # Each new terminal has looked for conpty.dll by now; Windows keeps a library loaded
    # that does not have what it was looked for.
    $loaded = @((Get-Process -Id $process.Id).Modules | Where-Object { $_.FileName -eq $planted })
    Test-Check 'a conpty.dll in the working directory is not loaded' ($loaded.Count -eq 0)
    [void] (Invoke-Element 'Close Session')
    Test-Check 'the close button of a tab closes its session' ($null -ne (Wait-For { if ((Get-TabCount) -eq $tabs) { $true } }))

    [void] (Invoke-Element 'Open Menu')
    $entries = 'About Kudari', 'Full Screen Mode', 'Width', 'Height', 'Shortcuts', 'Settings'
    $missing = @($entries | Where-Object { -not (Find-Element $_ 3) })
    Test-Check 'the menu shows all its entries' ($missing.Count -eq 0)
    if ($missing) { Write-Host "      missing: $($missing -join ', ')" }

    [void] (Invoke-Element 'About Kudari')
    Test-Check 'the about dialog opens' ($null -ne (Find-Element 'A drop-down terminal for Windows'))
    [void] (Invoke-Element 'Close')

    # The windows that Windows made for Kudari, hidden ones too, and what DWM keeps for them.
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace KudariNative {
public static class TopWindows {
    delegate bool EnumProc(IntPtr window, IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr param);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int count);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);
    public static IntPtr[] Named(int process, string title) {
        var found = new List<IntPtr>();
        EnumWindows((window, param) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            var text = new StringBuilder(256);
            GetWindowText(window, text, text.Capacity);
            if (owner == process && text.ToString() == title) { found.Add(window); }
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
    public static int Attribute(IntPtr window, int attribute) {
        int value;
        return DwmGetWindowAttribute(window, attribute, out value, 4) == 0 ? value : -1;
    }
}
}
'@
    # Shown and hidden, the window gives the backdrop to the windows that exist, and makes
    # none for the settings, which have not opened yet.
    $early = [KudariNative.TopWindows]::Named($process.Id, 'Settings')
    Test-Check 'the settings take no window before they open' ($early.Count -eq 0)

    [void] (Invoke-Element 'Open Menu')
    [void] (Invoke-Element 'Settings')
    # It belongs to the window of the terminals, below which UI Automation shows it.
    $settingsWindow = New-Object System.Windows.Automation.AndCondition (
        (New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, 'Settings')),
        (New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty, [System.Windows.Automation.ControlType]::Window)))
    $settings = Wait-For { foreach ($window in Get-Windows) { $window.FindFirst($Scope::Subtree, $settingsWindow) } }
    Test-Check 'the settings open from the menu' ($null -ne $settings)
    if (-not $settings) { Write-Host "      windows: $((Get-Windows | ForEach-Object { "'$($_.Current.Name)'" }) -join ', ')" }
    # Their title bar follows the scheme of Windows from the first time, without the Acrylic
    # of the terminals behind them.
    $dark = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize' -ErrorAction SilentlyContinue).AppsUseLightTheme -eq 0
    $made = [KudariNative.TopWindows]::Named($process.Id, 'Settings') | Select-Object -First 1
    $titleBar = if ($made) { [KudariNative.TopWindows]::Attribute($made, 20) } else { -1 }
    $backdrop = if ($made) { [KudariNative.TopWindows]::Attribute($made, 38) } else { -1 }
    Test-Check 'the settings have the title bar of the scheme and no Acrylic' ($titleBar -eq [int] $dark -and $backdrop -eq 1)
    if (-not ($titleBar -eq [int] $dark -and $backdrop -eq 1)) { Write-Host "      window: $made, dark scheme: $dark, dark title bar: $titleBar, backdrop: $backdrop" }

    # Each page by a setting that only it has; the shortcuts page by an action.
    $pages = [ordered] @{
        'Window' = 'Show the tab bar'
        'Behavior' = 'Show an icon in the system tray'
        'Appearance' = 'Color scheme:'
        'Terminal' = 'Font family:'
        'Terminal Behavior' = 'Shell:'
        'Security' = 'Allow AI agents to read terminals'
        'Shortcuts' = 'Full Screen Mode'
    }
    $unseen = @()
    foreach ($page in $pages.Keys) {
        [void] (Invoke-Element $page)
        if (-not (Find-Element $pages[$page] 3)) { $unseen += $page }
    }
    Test-Check 'every page of the settings shows' ($unseen.Count -eq 0)
    if ($unseen) { Write-Host "      not shown: $($unseen -join ', ')" }

    # The icon of each page, in the font of Windows: they came out as other characters where the
    # compiler took the C++ of the QML for another encoding.
    $icons = 0xE737, 0xE713, 0xE790, 0xE756, 0xE962, 0xE72E, 0xE765
    $missing = @($icons | Where-Object { -not (Find-All ([string] [char] $_)) } | ForEach-Object { '{0:X}' -f $_ })
    Test-Check 'the pages of the settings have their icons' ($missing.Count -eq 0)
    if ($missing) { Write-Host "      missing: $($missing -join ', ')" }

    # The search finds a setting in spite of a typing error, opens its page at it, and finds an
    # action of the shortcuts too. An empty field shows the pages again.
    function Set-Search([string] $text) {
        $field = Find-All 'Find a setting' | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit } |
            Select-Object -First 1
        if ($field) { $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($text) }
    }
    [void] (Invoke-Element 'Window')
    Set-Search 'scrolbar'
    $result = Find-Element "Scrollbar, Terminal $([char] 0x203A) Scrolling and Cursor" 3
    [void] (Invoke-Element "Scrollbar, Terminal $([char] 0x203A) Scrolling and Cursor")
    $row = Wait-For { Find-All 'Scrollbar:' | Where-Object { -not $_.Current.IsOffscreen } | Select-Object -First 1 } 3
    $inView = $false
    if ($row) {
        $place = $row.Current.BoundingRectangle
        $outer = $settings.Current.BoundingRectangle
        $inView = $place.Top -ge $outer.Top -and $place.Bottom -le $outer.Bottom
    }
    if ($env:KUDARI_GUI_KEEP) {
        Add-Type -AssemblyName System.Drawing
        $outer = $settings.Current.BoundingRectangle
        $image = New-Object System.Drawing.Bitmap ([int] $outer.Width), ([int] $outer.Height)
        $graphics = [System.Drawing.Graphics]::FromImage($image)
        $graphics.CopyFromScreen([int] $outer.X, [int] $outer.Y, 0, 0, $image.Size)
        $image.Save((Join-Path $env:KUDARI_GUI_KEEP 'search.png'))
        $graphics.Dispose()
        $image.Dispose()
    }
    Test-Check 'the search finds a setting in spite of a typing error' ([bool] $result)
    Test-Check 'a result of the search opens its page at the setting' $inView
    if (-not $inView) { Write-Host "      row: $place, window: $outer" }
    # From one page to another right away: what marks a hit must not reach for a page that is
    # gone. The check of the errors of the QML below would tell.
    foreach ($turn in 1..10) {
        [void] (Invoke-Element 'Clear Scrollback and Reset, Shortcuts')
        [void] (Invoke-Element "Scrollbar, Terminal $([char] 0x203A) Scrolling and Cursor")
    }
    Set-Search 'full scren mode'
    $result = Invoke-Element 'Full Screen Mode, Shortcuts'
    $row = Find-Element 'Remove the shortcut for Full Screen Mode' 3
    Test-Check 'the search finds an action of the shortcuts' ([bool] $result -and [bool] $row)
    Set-Search 'qxzvwk'
    $none = Find-Element 'No matching settings' 3
    Set-Search ''
    $back = Find-Element 'Security' 3
    Test-Check 'the search tells when it finds nothing, and ends with an empty field' ([bool] $none -and [bool] $back)

    # A page that goes on below shows its scrollbar while nothing scrolls, too: the handle
    # stands out in the pixels of the bar. Its ends are left out, as the round corner of the
    # window shows what lies behind it there.
    [void] (Invoke-Element 'Terminal')
    [void] (Find-Element $pages['Terminal'] 3)
    Start-Sleep -Seconds 1
    $bar = Find-InWindows (New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::ScrollBar)) $settings | Where-Object {
        $_.Current.BoundingRectangle.Height -gt 4 * $_.Current.BoundingRectangle.Width } | Select-Object -First 1
    $steps = -1
    if ($bar) {
        Add-Type -AssemblyName System.Drawing
        $place = $bar.Current.BoundingRectangle
        $pixels = New-Object System.Drawing.Bitmap ([int] $place.Width), ([int] $place.Height)
        $graphics = [System.Drawing.Graphics]::FromImage($pixels)
        $graphics.CopyFromScreen([int] $place.X, [int] $place.Y, 0, 0, $pixels.Size)
        $middle = [int] ($pixels.Width / 2)
        $light = @(for ($y = 12; $y -lt $pixels.Height - 12; $y++) { $color = $pixels.GetPixel($middle, $y); $color.R + $color.G + $color.B })
        $range = $light | Measure-Object -Minimum -Maximum
        $steps = ($range.Maximum - $range.Minimum) / 3
        if ($env:KUDARI_GUI_KEEP) { $pixels.Save((Join-Path $env:KUDARI_GUI_KEEP 'scrollbar.png')) }
        $graphics.Dispose()
        $pixels.Dispose()
    }
    Test-Check 'a long page of the settings shows its scrollbar while nothing scrolls' ($steps -gt 20)
    if ($steps -le 20) { Write-Host "      bar: $place, its handle stands out by $steps steps" }

    # Every row of the shortcuts has the same buttons: a screen reader names each after the
    # action of its row, the button of the keys with the keys.
    [void] (Invoke-Element 'Shortcuts')
    $button = [System.Windows.Automation.ControlType]::Button
    [void] (Find-Element 'Remove the shortcut for Full Screen Mode' 3)
    $names = @(Find-ByType $button | ForEach-Object { $_.Current.Name })
    $unnamed = @(@('Full Screen Mode, *+*', 'Remove the shortcut for Full Screen Mode', 'Back to the default for Full Screen Mode') |
        Where-Object { $pattern = $_; -not ($names | Where-Object { $_ -like $pattern }) })
    Test-Check 'the buttons of a shortcut name its action for a screen reader' ($unnamed.Count -eq 0)
    if ($unnamed) { Write-Host "      no button: $($unnamed -join ', ')" }

    # A color button shows its color only as a surface: its name tells it. The switch of the
    # cursor color shows the button; its color is the one it starts with.
    [void] (Invoke-Element 'Terminal')
    [void] (Invoke-Element 'Cursor color')
    $swatch = Wait-For { Find-All 'Cursor color, #3DAEE9' | Where-Object { $_.Current.ControlType -eq $button } | Select-Object -First 1 } 3
    Test-Check 'a color button tells its color to a screen reader' ([bool] $swatch)
    if (-not $swatch) {
        Write-Host "      CursorColor='$(Get-Setting 'CursorColor')'"
        Find-ByType $button | ForEach-Object { Write-Host "      button '$($_.Current.Name)'" }
    }
    foreach ($element in Find-All 'Cursor color') {
        $toggle = $null
        if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $toggle)) {
            $toggle.Toggle()
            break
        }
    }
    [void] (Wait-For { if ((Get-Setting 'CursorColor') -eq '') { $true } } 3)

    [void] (Invoke-Element 'Window')
    $first = Invoke-Element 'Show the tab bar'
    $hidden = Wait-For { if ((Get-Setting 'ShowTabBar') -eq 'false') { $true } }
    $second = Invoke-Element 'Show the tab bar'
    $shown = Wait-For { if ((Get-Setting 'ShowTabBar') -eq 'true') { $true } }
    Test-Check 'a switch of the settings changes the setting' ($hidden -and $shown)
    if (-not ($hidden -and $shown)) {
        Write-Host "      clicked: $first $second, now: '$(Get-Setting 'ShowTabBar')'"
        foreach ($element in Find-All 'Show the tab bar') {
            Write-Host "      $($element.Current.ControlType.ProgrammaticName) patterns: $(($element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) -join ', ')"
        }
        Get-Content $ini | ForEach-Object { Write-Host "      ini: $_" }
    }

    # A switch that was switched still follows its setting when that changes elsewhere, here
    # by the pin button of the bar, which UI Automation switches as a screen reader does.
    [void] (Invoke-Element 'Behavior')
    $keep = 'Keep the window open when another window gets the focus'
    function Get-SwitchState([string] $name) {
        foreach ($element in Find-All $name) {
            $pattern = $null
            if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) {
                return [string] $pattern.Current.ToggleState
            }
        }
    }
    function Get-KeepOpen { if ((Get-Setting 'KeepOpen') -eq 'false') { 'false' } else { 'true' } }
    $before = Get-KeepOpen
    [void] (Invoke-Element $keep)
    $switched = Wait-For { if ((Get-KeepOpen) -ne $before) { $true } }
    [void] (Invoke-Element 'Keep open when the focus moves elsewhere')
    $pinned = Wait-For { if ((Get-KeepOpen) -eq $before) { $true } }
    Test-Check 'the pin button switches as a screen reader does it' ($switched -and $pinned)
    $expected = if ($before -eq 'true') { 'On' } else { 'Off' }
    $follows = Wait-For { if ((Get-SwitchState $keep) -eq $expected) { $true } } 3
    Test-Check 'a switch follows its setting after it was switched' ($pinned -and $follows)
    if (-not ($switched -and $pinned -and $follows)) {
        Write-Host "      before: $before, now: $(Get-KeepOpen), switch: $(Get-SwitchState $keep)"
    }

    # Without "above other windows", other windows can cover the open window: it loses the
    # topmost style of Windows, and gets it back with the setting.
    Add-Type -Namespace Kudari -Name Styles -MemberDefinition @'
[DllImport("user32.dll")] public static extern int GetWindowLong(System.IntPtr window, int index);
'@
    function Test-Topmost {
        $byName = New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, 'New Session')
        foreach ($window in Get-Windows) {
            if ($window.FindFirst($Scope::Descendants, $byName)) {
                $styles = [Kudari.Styles]::GetWindowLong([System.IntPtr] $window.Current.NativeWindowHandle, -20)
                return ($styles -band 0x8) -ne 0
            }
        }
    }
    $above = 'Keep the window above other windows'
    $atFirst = Test-Topmost
    [void] (Invoke-Element $above)
    $covered = Wait-For { if ((Get-Setting 'KeepAbove') -eq 'false' -and (Test-Topmost) -eq $false) { $true } }
    [void] (Invoke-Element $above)
    $again = Wait-For { if ((Get-Setting 'KeepAbove') -eq 'true' -and (Test-Topmost)) { $true } }
    Test-Check 'the window stays above other windows only while its setting says so' ($atFirst -and $covered -and $again)
    if (-not ($atFirst -and $covered -and $again)) {
        Write-Host "      at first: $atFirst, covered: $([bool] $covered), again: $([bool] $again), setting: $(Get-Setting 'KeepAbove')"
    }

    # The switch shows the value switched off as off. On, it names this program in quotes,
    # over the choice of the list of startup apps; off, the value goes.
    function Get-Run { Get-Value $runKey }
    function Get-Approved { Get-Value $approvedKey }
    $autostart = 'Start Kudari when you log in'
    $offAtFirst = (Get-SwitchState $autostart) -eq 'Off'
    [void] (Invoke-Element $autostart)
    $named = Wait-For { if ((Get-Run) -eq "`"$($process.Path)`"" -and $null -eq (Get-Approved)) { $true } }
    [void] (Invoke-Element $autostart)
    $unnamed = Wait-For { if ($null -eq (Get-Run)) { $true } }
    Test-Check 'the switch lets Windows start Kudari at logon, and no longer' ($offAtFirst -and $named -and $unnamed)
    if (-not ($offAtFirst -and $named -and $unnamed)) {
        Write-Host "      off at first: $offAtFirst ($(Get-SwitchState $autostart)), named: $([bool] $named), unnamed: $([bool] $unnamed), run: $(Get-Run)"
    }

    if ($settings) {
        $settings.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }

    # Starting Kudari again hides the window of the first one, and the next start shows it in
    # front. Whether it may take the front from a program the user just typed in, Windows
    # decides by the input of the user, which a test without one cannot show.
    Add-Type -Namespace Kudari -Name Foreground -MemberDefinition @'
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr window, out uint process);
'@
    function Get-ForegroundProcess {
        $owner = [uint32] 0
        [void] [Kudari.Foreground]::GetWindowThreadProcessId([Kudari.Foreground]::GetForegroundWindow(), [ref] $owner)
        $owner
    }
    Start-Process $Program -Wait -WorkingDirectory $work
    $gone = Wait-For { if (-not (Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty })) { $true } }
    Start-Process $Program -Wait -WorkingDirectory $work
    $front = Wait-For { if ((Get-ForegroundProcess) -eq $process.Id) { $true } }
    Test-Check 'starting Kudari again hides and shows its window' ($gone -and $front)
    if (-not ($gone -and $front)) { Write-Host "      hidden: $([bool] $gone), in front: process $(Get-ForegroundProcess), Kudari $($process.Id)" }

    # A second start hands over before Qt starts: even one for which Qt finds no platform, as
    # one with a broken installation, toggles the window and ends well.
    $start = [System.Diagnostics.ProcessStartInfo]::new($Program)
    $start.WorkingDirectory = $work
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['QT_QPA_PLATFORM'] = 'no-such-platform'
    $second = [System.Diagnostics.Process]::Start($start)
    $ended = $second.WaitForExit(10000)
    $hidden = Wait-For { if (-not (Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty })) { $true } }
    Test-Check 'a second start toggles the window before Qt starts' ($ended -and $second.ExitCode -eq 0 -and $hidden)
    if (-not ($ended -and $second.ExitCode -eq 0 -and $hidden)) { Write-Host "      ended: $ended, exit code: $(if ($ended) { $second.ExitCode }), hidden: $([bool] $hidden)" }
    # Shown again for the checks that follow, if it went.
    if ($hidden) {
        Start-Process $Program -Wait -WorkingDirectory $work
        [void] (Wait-For { if ((Get-ForegroundProcess) -eq $process.Id) { $true } })
    }

    # The window slides in, unless "Animation effects" is off in the settings of Windows: then
    # it shows at its place at once. The test switches that for this session only, and back.
    Add-Type -Namespace Kudari -Name Animation -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint action, uint param, ref int value, uint flags);
[DllImport("user32.dll", EntryPoint = "SystemParametersInfo")] public static extern bool SetParameter(uint action, uint param, System.IntPtr value, uint flags);
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, System.UIntPtr extra);
'@
    function Switch-Window {
        foreach ($down in 0x11, 0x12, 0x24) { [Kudari.Animation]::keybd_event($down, 0, 0, [UIntPtr]::Zero) }
        foreach ($up in 0x24, 0x12, 0x11) { [Kudari.Animation]::keybd_event($up, 0, 2, [UIntPtr]::Zero) }
    }
    function Get-Top { $shown = Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1; if ($shown) { $shown.Current.BoundingRectangle.Y } }
    # Where the window stands while it shows, read as often as UI Automation answers.
    function Get-Tops([bool] $animate) {
        Switch-Window
        [void] (Wait-For { if ($null -eq (Get-Top)) { $true } })
        [void] [Kudari.Animation]::SetParameter(0x1043, 0, [IntPtr] [int] $animate, 0)
        Switch-Window
        $tops = @()
        $watch = [Diagnostics.Stopwatch]::StartNew()
        while ($watch.ElapsedMilliseconds -lt 700) {
            $top = Get-Top
            if ($null -ne $top) { $tops += $top }
        }
        @($tops | Select-Object -Unique)
    }
    $animated = 1
    [void] [Kudari.Animation]::SystemParametersInfo(0x1042, 0, [ref] $animated, 0)
    $still = @(Get-Tops $false)
    $sliding = @(Get-Tops $true)
    [void] [Kudari.Animation]::SetParameter(0x1043, 0, [IntPtr] $animated, 0)
    Test-Check 'the window slides in only while Windows animates' (($still.Count -eq 1) -and ($sliding.Count -gt 1))
    if (-not (($still.Count -eq 1) -and ($sliding.Count -gt 1))) { Write-Host "      without animations: $($still -join ', '); with: $($sliding -join ', ')" }

    # The buttons of the search bar show glyphs of the icon font; a screen reader reads their
    # names instead.
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.SendKeys]::SendWait('^+f')
    $labels = 'Match Case', 'Regular Expression', 'Highlight All Matches', 'Find Previous', 'Find Next', 'Close Search'
    $missing = @($labels | Where-Object { -not (Find-Element $_ 3) })
    Test-Check 'the buttons of the search bar have names' ($missing.Count -eq 0)
    if ($missing) { Write-Host "      missing: $($missing -join ', ')" }

    # A tooltip waits as long as those of Windows before it shows, not popping up at once
    # when the pointer passes over a button: in the search bar and in the tab bar.
    $byTip = New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty, [System.Windows.Automation.ControlType]::ToolTip)
    # A window that closes during the search in it, as one did here once: UI Automation
    # throws for it, as the stand-in does, and the other windows are still searched.
    $closing = [pscustomobject] @{}
    $closing | Add-Member -MemberType ScriptMethod -Name FindAll -Value { throw [System.Windows.Automation.ElementNotAvailableException]::new() }
    $found = @(Find-InWindows ([System.Windows.Automation.Condition]::TrueCondition) (@($closing) + @(Get-Windows))).Count
    Test-Check 'a window that closes during the search leaves the others to search' ($found -gt 0)
    function Get-ToolTips { @(Find-InWindows $byTip) }
    function Measure-ToolTip([string] $name) {
        $button = Find-All $name | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button } | Select-Object -First 1
        $rect = $button.Current.BoundingRectangle
        # From the terminal below, where no pointer left behind rests on the button already.
        $away = New-Object System.Drawing.Point ([int] $rect.X), ([int] ($rect.Y + 300))
        [System.Windows.Forms.Cursor]::Position = $away
        [void] (Wait-For { if (@(Get-ToolTips).Count -eq 0) { $true } } 3)
        Start-Sleep -Milliseconds 300
        [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point ([int] ($rect.X + $rect.Width / 2)), ([int] ($rect.Y + $rect.Height / 2))
        Start-Sleep -Milliseconds 100
        $early = @(Get-ToolTips).Count
        $late = [bool] (Wait-For { if (@(Get-ToolTips).Count -gt 0) { $true } } 3)
        [System.Windows.Forms.Cursor]::Position = $away
        [void] (Wait-For { if (@(Get-ToolTips).Count -eq 0) { $true } } 3)
        "$name $early $late"
    }
    $tips = @((Measure-ToolTip 'Find Next'), (Measure-ToolTip 'New Session'))
    $waited = 'Find Next 0 True', 'New Session 0 True'
    Test-Check 'tooltips wait before they show' (($tips -join '|') -eq ($waited -join '|'))
    if (($tips -join '|') -ne ($waited -join '|')) { Write-Host "      name, tooltips at once, one later: $($tips -join '; ')" }

    # The menus open from the keyboard as well, as the button and the tabs take no focus.
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 500
    [System.Windows.Forms.SendKeys]::SendWait('^+m')
    $mainMenu = [bool] (Find-Element 'About Kudari' 3)
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 500
    [System.Windows.Forms.SendKeys]::SendWait('^+b')
    $tabMenu = [bool] (Find-Element 'Rename Session...' 3)
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 500
    Test-Check 'Ctrl+Shift+M and Ctrl+Shift+B open the main menu and the menu of the tab' ($mainMenu -and $tabMenu)
    if (-not ($mainMenu -and $tabMenu)) { Write-Host "      main menu: $mainMenu, tab menu: $tabMenu" }

    # A screen reader reads the lines on the screen of the terminal through the text pattern
    # of UI Automation: the output of a command is a line of its own there.
    [System.Windows.Forms.SendKeys]::SendWait('echo kudari-reads-this{ENTER}')
    $byText = New-Object System.Windows.Automation.PropertyCondition ($Automation::IsTextPatternAvailableProperty, $true)
    function Get-TerminalLines {
        foreach ($window in Get-Windows) {
            foreach ($element in $window.FindAll($Scope::Descendants, $byText)) {
                $range = $element.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange
                $range.GetText(-1) -split "`r?`n" | ForEach-Object { $_.Trim() }
            }
        }
    }
    $read = Wait-For { @(Get-TerminalLines) -contains 'kudari-reads-this' } 5
    Test-Check 'a screen reader reads the output in the terminal' ([bool] $read)
    if (-not $read) { Write-Host "      lines: $((@(Get-TerminalLines) | Where-Object { $_ }) -join ' / ')" }

    # Kudari has Qt keep fewer frames for the screen, the shells not: they get the environment
    # of the user, and a program of Qt that they start has the default of Qt.
    [System.Windows.Forms.SendKeys]::SendWait('echo latency-$env:QT_D3D_MAX_FRAME_LATENCY-end{ENTER}')
    $unset = Wait-For { @(Get-TerminalLines) -contains 'latency--end' } 5
    Test-Check 'the shells do not get the frames that Kudari has wait for the screen' ([bool] $unset)
    if (-not $unset) { Write-Host "      lines: $((@(Get-TerminalLines) | Where-Object { $_ -like 'latency*' }) -join ' / ')" }

    # Two questions at once: each gets its own answer, the second after the first. The button
    # that answers yes says what it does, as under KDE. The quit button of the bar is held on
    # to, since the button of the question has its name.
    [void] (Invoke-Element 'New Session')
    $button = [System.Windows.Automation.ControlType]::Button
    function Get-QuitButtons { @(Find-All 'Quit' | Where-Object { $_.Current.ControlType -eq $button }) }
    $quitButton = Get-QuitButtons | Select-Object -First 1
    function Press($element) { $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
    Press $quitButton
    $asked = Wait-For { if (@(Get-QuitButtons).Count -eq 2) { $true } }
    Press $quitButton
    Start-Sleep -Milliseconds 500
    [void] (Invoke-Element 'Cancel')
    Start-Sleep -Seconds 1
    $waited = @(Get-QuitButtons).Count -eq 2
    [void] (Invoke-Element 'Cancel')
    $answered = Wait-For { if (@(Get-QuitButtons).Count -eq 1) { $true } }
    Test-Check 'the question about quitting has a Quit button' ([bool] $asked)
    Test-Check 'a second question waits for the answer to the first' ($waited -and $answered)
    [void] (Invoke-Element 'Close Session')
    [void] (Wait-For { if ((Get-TabCount) -eq $tabs) { $true } })

    # Settings go to the file a moment after they change, and the rest when Kudari ends.
    $before = Get-KeepOpen
    [void] (Invoke-Element 'Keep open when the focus moves elsewhere')
    [void] (Invoke-Element 'Quit')
    Test-Check 'the quit button ends Kudari' ($process.WaitForExit(10000))
    Test-Check 'a setting changed just before quitting is saved' ((Get-KeepOpen) -ne $before)

    $errors = @(Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -match 'qrc:/|TypeError|ReferenceError|QML' })
    Test-Check 'the QML reports no errors' ($errors.Count -eq 0)
    if ($errors) { $errors | Select-Object -First 10 | ForEach-Object { Write-Host "      $_" } }

    # A character takes the key that types it with the layout of the keyboard.
    (Get-Content $ini) -replace '^toggle-window-state=.*', 'toggle-window-state=Ctrl+Alt+^' | Set-Content $ini
    # A file of Konsole's for the keys, chosen in the settings.
    $tables = New-Item -ItemType Directory -Force (Join-Path $work 'Kudari\keytabs')
    Set-Content (Join-Path $tables.FullName 'mine.keytab') 'key F5 : "KEYTAB"'
    Add-Content $ini "`n[Terminal]`nKeyBindings=mine"
    $characterLog = Join-Path $work 'character.txt'
    # A number of frames that the user gave stays, for Kudari and for its shells.
    $env:QT_D3D_MAX_FRAME_LATENCY = '2'
    $process = Start-Process $Program -PassThru -RedirectStandardError $characterLog -WorkingDirectory $work
    Remove-Item Env:QT_D3D_MAX_FRAME_LATENCY
    $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
    [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
    Test-Check 'Windows takes Ctrl+Alt+^ as the shortcut' (-not (Select-String -Quiet 'refused the shortcut' $characterLog))
    [System.Windows.Forms.SendKeys]::SendWait('echo latency-$env:QT_D3D_MAX_FRAME_LATENCY-end{ENTER}')
    $kept = Wait-For { @(Get-TerminalLines) -contains 'latency-2-end' } 10
    Test-Check 'the frames that the user has wait for the screen stay as they are' ([bool] $kept)
    if (-not $kept) { Write-Host "      lines: $((@(Get-TerminalLines) | Where-Object { $_ -like 'latency*' }) -join ' / ')" }
    [System.Windows.Forms.SendKeys]::SendWait('echo {F5}{ENTER}')
    $typed = Wait-For { @(Get-TerminalLines) -contains 'KEYTAB' } 10
    Test-Check 'a .keytab file changes the keys' ([bool] $typed)
    [void] (Invoke-Element 'Quit')
    [void] $process.WaitForExit(10000)

    # A digit of the number pad is a key of its own: the 5 above the letters leaves the
    # window alone, the 5 of the number pad hides it.
    (Get-Content $ini) -replace '^toggle-window-state=.*', 'toggle-window-state=Ctrl+Alt+Num+5' | Set-Content $ini
    $keypadLog = Join-Path $work 'keypad.txt'
    $env:QT_LOGGING_RULES = 'kudari.notify.info=true'
    $process = Start-Process $Program -PassThru -RedirectStandardError $keypadLog -WorkingDirectory $work
    Remove-Item Env:QT_LOGGING_RULES
    $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
    [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
    Add-Type -Namespace Kudari -Name Keys -MemberDefinition @'
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, System.UIntPtr extra);
'@
    function Send-Chord([byte] $key) {
        foreach ($down in 0x11, 0x12, $key) { [Kudari.Keys]::keybd_event($down, 0, 0, [UIntPtr]::Zero) }
        foreach ($up in $key, 0x12, 0x11) { [Kudari.Keys]::keybd_event($up, 0, 2, [UIntPtr]::Zero) }
    }
    function Test-Shown { [bool] (Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty }) }
    # AltGr on a German keyboard types the braces, though Ctrl+Alt+0 is a shortcut, which still
    # works without AltGr: it types no brace of its own. The text is another each time, as
    # PowerShell shows commands from its history while one is typed.
    Add-Type -Namespace Kudari -Name Layout -MemberDefinition @'
[DllImport("user32.dll")] public static extern System.IntPtr LoadKeyboardLayout(string name, uint flags);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr window, System.IntPtr process);
[DllImport("user32.dll")] public static extern System.IntPtr GetKeyboardLayout(uint thread);
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr window, uint message, System.IntPtr w, System.IntPtr l);
'@
    function Set-Layout([IntPtr] $layout) {
        # WM_INPUTLANGCHANGEREQUEST
        [void] [Kudari.Layout]::PostMessage([Kudari.Layout]::GetForegroundWindow(), 0x50, [IntPtr]::Zero, $layout)
        Start-Sleep -Milliseconds 500
    }
    function Send-AltGr([byte] $key, [byte] $scan) {
        [Kudari.Keys]::keybd_event(0xA5, 0x38, 1, [UIntPtr]::Zero)
        [Kudari.Keys]::keybd_event($key, $scan, 0, [UIntPtr]::Zero)
        [Kudari.Keys]::keybd_event($key, $scan, 2, [UIntPtr]::Zero)
        [Kudari.Keys]::keybd_event(0xA5, 0x38, 3, [UIntPtr]::Zero)
    }
    $thread = [Kudari.Layout]::GetWindowThreadProcessId([Kudari.Layout]::GetForegroundWindow(), [IntPtr]::Zero)
    $layout = [Kudari.Layout]::GetKeyboardLayout($thread)
    [System.Windows.Forms.SendKeys]::SendWait('echo ')
    Set-Layout ([Kudari.Layout]::LoadKeyboardLayout('00000407', 0))
    Send-AltGr 0x37 0x08
    $inside = [string] (Get-Random -Minimum 100000 -Maximum 999999)
    [System.Windows.Forms.SendKeys]::SendWait($inside)
    Send-AltGr 0x30 0x0B
    Send-Chord 0x30
    $braces = Wait-For { @(Get-TerminalLines) -match "echo \{$inside\}$" } 10
    Test-Check 'AltGr types the braces of a German keyboard, and Ctrl+Alt+0 stays a shortcut' ([bool] $braces)
    if (-not $braces) { Write-Host "      lines: $((@(Get-TerminalLines) | Where-Object { $_ -match $inside }) -join ' / ')" }
    Set-Layout $layout
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')

    Send-Chord 0x35
    Start-Sleep -Seconds 1
    $stays = Test-Shown
    Send-Chord 0x65
    $hides = Wait-For { if (-not (Test-Shown)) { $true } }
    Test-Check 'a digit of the number pad is a shortcut of its own' ($stays -and $hides)
    if (-not ($stays -and $hides)) { Write-Host "      after the 5 above the letters: $stays, after the 5 of the number pad: hidden $([bool] $hides)" }

    # The icon in the tray names the shortcut, and its menu is the main menu, also while the window
    # is hidden. The click goes to the window of the icon, as Windows may hide the icon itself.
    Test-Check 'the icon in the tray names the shortcut' ([bool] (Select-String -Quiet 'hint .*Ctrl\+Alt\+Num\+5 shows the window' $keypadLog))
    function Open-TrayMenu {
        foreach ($icon in [KudariNative.TopWindows]::Named($process.Id, 'QTrayIconMessageWindow')) {
            # WM_APP + 101 with WM_CONTEXTMENU, as Windows tells Qt of a click with the right button.
            [void] [Kudari.Layout]::PostMessage($icon, 0x8065, [IntPtr] 0x00640064, [IntPtr] 0x7B)
        }
    }
    Open-TrayMenu
    $entries = 'Show/Hide Kudari', 'About Kudari', 'Full Screen Mode', 'Width', 'Height', 'Settings', 'Quit'
    $missing = @($entries | Where-Object { -not (Find-Element $_ 3) })
    Test-Check 'the icon in the tray has the main menu' ($missing.Count -eq 0)
    if ($missing) {
        Write-Host "      missing: $($missing -join ', ')"
        Find-ByType ([System.Windows.Automation.ControlType]::MenuItem) | ForEach-Object { Write-Host "      entry '$($_.Current.Name)'" }
    }
    [void] (Invoke-Element 'About Kudari')
    Test-Check 'an entry of that menu opens the window for its dialog' ([bool] (Find-Element 'A drop-down terminal for Windows'))
    $process | Stop-Process -Force
    [void] $process.WaitForExit(10000)

    # A shortcut that another program holds: Windows refuses it at the start, and the tray
    # says so. The log shows what goes to the tray, as the notifications of Windows can be off.
    Add-Type -Namespace Kudari -Name Hotkeys -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool RegisterHotKey(System.IntPtr window, int id, uint modifiers, uint key);
[DllImport("user32.dll")] public static extern bool UnregisterHotKey(System.IntPtr window, int id);
'@
    # Ctrl+Alt+Num+5, as Kudari has it now.
    $held = [Kudari.Hotkeys]::RegisterHotKey([IntPtr]::Zero, 1, 0x4003, 0x65)
    $heldLog = Join-Path $work 'held.txt'
    $env:QT_LOGGING_RULES = 'kudari.notify.info=true'
    $process = Start-Process $Program -PassThru -RedirectStandardError $heldLog -WorkingDirectory $work
    Remove-Item Env:QT_LOGGING_RULES
    $told = Wait-For { Select-String -Quiet 'does not give Kudari the shortcut' $heldLog } 15
    Test-Check 'a shortcut that another program holds is told in the tray' ($held -and [bool] $told)
    $process | Stop-Process -Force
    [void] $process.WaitForExit(10000)
    [void] [Kudari.Hotkeys]::UnregisterHotKey([IntPtr]::Zero, 1)

    # The question about an AI agent names where its program lies, and warns where that is a
    # folder for temporary files: here a copy of Kudari in the folder of the test, run as
    # `mcp`, whose first tool asks.
    Add-Content $ini "`n[Security]`nAllowAgentReading=true"
    $process = Start-Process $Program -PassThru -RedirectStandardError (Join-Path $work 'agent.txt') -WorkingDirectory $work
    $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
    [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
    $agentProgram = Join-Path (New-Item -ItemType Directory -Force (Join-Path $work 'agent')).FullName 'agent.exe'
    Copy-Item $Program $agentProgram
    $start = New-Object System.Diagnostics.ProcessStartInfo $agentProgram, 'mcp'
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $agent = [System.Diagnostics.Process]::Start($start)
    # Its input stays open, as an agent waits for the answer.
    $agent.StandardInput.WriteLine('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}')
    $agent.StandardInput.WriteLine('{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_terminals","arguments":{}}}')
    $agent.StandardInput.Flush()
    $question = Wait-For {
        foreach ($element in Find-ByType ([System.Windows.Automation.ControlType]::Text)) {
            if ($element.Current.Name -like '*Its program is*') { return $element.Current.Name }
        }
    } 15
    Test-Check 'the question about an agent names where its program lies' ([bool] $question -and $question -like "*$agentProgram*")
    Test-Check 'the question warns of a program in a folder for temporary files' ([bool] $question -and $question -like '*for temporary files*')
    # This PowerShell does not run in a terminal of Kudari, and the question says so.
    Test-Check 'the question says that an agent was not started in Kudari' ([bool] $question -and $question -like '*not started in a terminal of Kudari*')
    if (-not ($question -like "*$agentProgram*" -and $question -like '*for temporary files*' -and $question -like '*not started in a terminal*')) { Write-Host "      the question: '$question'" }
    [void] (Invoke-Element 'Deny')
    $agent.Kill()
    $process | Stop-Process -Force
    [void] $process.WaitForExit(10000)

    # An agent can start `kudari mcp` through the console program beside Kudari, as the alias
    # of the package does: the question names the agent, here this PowerShell, not the console
    # program in between.
    $console = @('kudari.com', 'kudari-console.exe') | ForEach-Object { Join-Path (Split-Path $Program) $_ } |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $console) {
        Test-Check 'the console program lies beside Kudari' $false
    } else {
        $process = Start-Process $Program -PassThru -RedirectStandardError (Join-Path $work 'console.txt') -WorkingDirectory $work
        $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
        [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
        $start = New-Object System.Diagnostics.ProcessStartInfo $console, 'mcp'
        $start.UseShellExecute = $false
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $agent = [System.Diagnostics.Process]::Start($start)
        $agent.StandardInput.WriteLine('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}')
        $agent.StandardInput.WriteLine('{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_terminals","arguments":{}}}')
        $agent.StandardInput.Flush()
        $question = Wait-For {
            foreach ($element in Find-ByType ([System.Windows.Automation.ControlType]::Text)) {
                if ($element.Current.Name -like '*Its program is*') { return $element.Current.Name }
            }
        } 15
        $shell = (Get-Process -Id $PID).Path
        Test-Check 'the question names the agent behind the console program' ([bool] $question -and $question -like "*$shell*")
        if (-not ($question -like "*$shell*")) { Write-Host "      the question: '$question'" }
        [void] (Invoke-Element 'Deny')
        Get-CimInstance Win32_Process -Filter "ParentProcessId=$($agent.Id)" | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
        $agent.Kill()

        # Scripts call the methods that they have on D-Bus elsewhere, and need no access of an agent.
        # What the program writes to the error stream must not end this test.
        function Invoke-Script {
            $ErrorActionPreference = 'Continue'
            $said = & $console call @args 2>&1 | ForEach-Object { "$_" }
            [PSCustomObject] @{ Said = ($said -join "`n").Trim(); Code = $LASTEXITCODE }
        }
        $session = (Invoke-Script addSession).Said
        [void] (Invoke-Script setTabTitle $session 'two words')
        $title = (Invoke-Script tabTitle $session).Said
        $sessions = (Invoke-Script sessionIdList).Said -split ','
        Test-Check 'a script opens a session and names it' ($session -match '^\d+$' -and $title -eq 'two words' -and $sessions -contains $session)
        if ($title -ne 'two words') { Write-Host "      session '$session', title '$title', sessions '$($sessions -join ',')'" }
        $refused = Invoke-Script runCommand 'echo never'
        Test-Check 'a script runs no command without the setting' ($refused.Code -eq 1 -and $refused.Said -like '*disabled in the settings*')
        $wrong = Invoke-Script dance
        Test-Check 'a script hears of a method that is not there' ($wrong.Code -eq 2 -and $wrong.Said -like '*no method dance*')
        $process | Stop-Process -Force
        [void] $process.WaitForExit(10000)
        $alone = Invoke-Script addSession
        Test-Check 'a script hears that Kudari does not run' ($alone.Code -eq 1 -and $alone.Said -like '*not running*')

        (Get-Content $ini) -replace '^AllowAgentReading=.*', "AllowAgentReading=true`nAllowRemoteCommands=true" | Set-Content $ini
        $process = Start-Process $Program -PassThru -RedirectStandardError (Join-Path $work 'script.txt') -WorkingDirectory $work
        $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
        [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
        $ran = Join-Path $work 'ran.txt'
        $allowed = Invoke-Script runCommand "echo script > '$ran'"
        $wrote = Wait-For { if ((Test-Path $ran) -and (Get-Content $ran) -match 'script') { $true } } 20
        Test-Check 'a script runs a command where the user allows it' ($allowed.Code -eq 0 -and [bool] $wrote)
        if (-not $wrote) { Write-Host "      code $($allowed.Code), said '$($allowed.Said)', terminal: $(@(Get-TerminalLines) -join ' / ')" }
        $process | Stop-Process -Force
        [void] $process.WaitForExit(10000)
    }

    # In German, the credits and the buttons of the dialogs are German as well. The script
    # stays ASCII for Windows PowerShell, so the umlauts come as their codes.
    $env:LANGUAGE = 'de'
    $germanLog = Join-Path $work 'german.txt'
    $process = Start-Process $Program -PassThru -RedirectStandardError $germanLog -WorkingDirectory $work
    Remove-Item Env:LANGUAGE
    $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
    [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
    [void] (Invoke-Element "Men$([char]0xFC) $([char]0xF6)ffnen")
    [void] (Invoke-Element "$([char]0xDC)ber Kudari")
    $credits = Wait-For {
        foreach ($element in Find-ByType ([System.Windows.Automation.ControlType]::Text)) {
            if ($element.Current.Name -like '*Das Konsole-Team: *') { return $true }
        }
    }
    $close = "Schlie$([char]0xDF)en"
    Test-Check 'the credits are German in German' ([bool] $credits)
    Test-Check 'the buttons of the dialogs are German in German' ($null -ne (Find-Element $close 3))
    [void] (Invoke-Element $close)
    # The dialog is gone before Kudari quits.
    [void] (Wait-For { if (-not (Find-All $close)) { $true } })
    Add-Type -Namespace Kudari -Name Mouse -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, System.UIntPtr extra);
'@
    # The menu of a terminal opens for the mouse only; with Shift, whatever the button pastes.
    function Open-TerminalMenu {
        $bounds = (Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1).Current.BoundingRectangle
        [void] [Kudari.Mouse]::SetCursorPos([int] ($bounds.X + $bounds.Width / 2), [int] ($bounds.Y + $bounds.Height / 3))
        [Kudari.Keys]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero)
        [Kudari.Mouse]::mouse_event(0x8, 0, 0, 0, [UIntPtr]::Zero)
        [Kudari.Mouse]::mouse_event(0x10, 0, 0, 0, [UIntPtr]::Zero)
        [Kudari.Keys]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero)
    }
    # So are the texts of Qt: the names of the keys, and the buttons of its own dialogs.
    [void] (Invoke-Element "Men$([char]0xFC) $([char]0xF6)ffnen")
    [void] (Invoke-Element 'Einstellungen')
    [void] (Invoke-Element "Tastenk$([char]0xFC)rzel")
    $keys = Find-Element 'Vollbildmodus, Strg+Umschalt+F11' 5
    Test-Check 'the keys have their German names in German' ($null -ne $keys)
    if (-not $keys) {
        $shown = Find-ByType ([System.Windows.Automation.ControlType]::Button) | ForEach-Object { $_.Current.Name } | Where-Object { $_ -like 'Vollbildmodus*' }
        Write-Host "      shown: $($shown -join ' / ')"
    }
    foreach ($window in Get-Windows) {
        $open = $window.FindFirst($Scope::Subtree, (New-Object System.Windows.Automation.AndCondition (
            (New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, 'Einstellungen')),
            (New-Object System.Windows.Automation.PropertyCondition ($Automation::ControlTypeProperty, [System.Windows.Automation.ControlType]::Window)))))
        if ($open) { $open.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close(); break }
    }
    [void] (Wait-For { if (-not (Find-All 'Vollbildmodus, Strg+Umschalt+F11')) { $true } })
    Open-TerminalMenu
    [void] (Invoke-Element 'Verlauf anpassen ...')
    $cancel = Find-Element 'Abbrechen' 5
    Test-Check 'the dialog for the scrollback has German buttons in German' ($null -ne $cancel)
    [void] (Invoke-Element 'Abbrechen')
    [void] (Wait-For { if (-not (Find-All 'Abbrechen')) { $true } })
    [void] (Invoke-Element 'Beenden')
    [void] $process.WaitForExit(10000)

    # Files from another program, dropped on a terminal with the mouse: Kudari asks what becomes
    # of them if the settings say so. The other program is a window of this one, on a thread of
    # its own, that gives a file to whoever takes it. It is below the one of Kudari, which stays
    # open meanwhile.
    (Get-Content $ini) -replace '^KeepOpen=.*', 'KeepOpen=true' | Set-Content $ini
    Add-Content $ini "`n[Terminal]`nDropUrlsAsText=false"
    $from = (New-Item -ItemType Directory -Force (Join-Path $work 'from')).FullName
    $to = (New-Item -ItemType Directory -Force (Join-Path $work 'to')).FullName
    $file = Join-Path $from 'a b.txt'
    Set-Content $file 'dropped'
    $giver = [powershell]::Create()
    $giver.Runspace = [runspacefactory]::CreateRunspace()
    $giver.Runspace.ApartmentState = 'STA'
    $giver.Runspace.Open()
    [void] $giver.AddScript(@'
param([string] $File)
$form = New-Object System.Windows.Forms.Form
$form.Text = 'kudari-giver'
$form.TopMost = $true
$form.StartPosition = 'Manual'
$area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$form.SetBounds($area.X + 100, $area.Bottom - 160, 300, 150)
$form.Add_MouseDown({
    $data = New-Object System.Windows.Forms.DataObject
    $files = New-Object System.Collections.Specialized.StringCollection
    [void] $files.Add($File)
    $data.SetFileDropList($files)
    [void] $form.DoDragDrop($data, 'Copy, Move, Link')
})
$form.Add_Shown({ $form.Activate() })
[void] $form.ShowDialog()
'@).AddArgument($file)
    $dropLog = Join-Path $work 'drop.txt'
    $process = Start-Process $Program -PassThru -RedirectStandardError $dropLog -WorkingDirectory $work
    $ByProcess = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $process.Id)
    [void] (Wait-For { Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1 } 15)
    [System.Windows.Forms.SendKeys]::SendWait("cd '$to'; echo in-side{ENTER}")
    [void] (Wait-For { @(Get-TerminalLines) -contains 'in-side' } 10)
    [void] $giver.BeginInvoke()
    $byGiver = New-Object System.Windows.Automation.PropertyCondition ($Automation::NameProperty, 'kudari-giver')
    $source = Wait-For { $Automation::RootElement.FindFirst($Scope::Children, $byGiver) } 20
    # Drops the file on the terminal, and picks an entry of the menu that opens for it.
    function Use-DroppedFile([string] $entry) {
        $start = $source.Current.BoundingRectangle
        $end = (Get-Windows | Where-Object { -not $_.Current.BoundingRectangle.IsEmpty } | Select-Object -First 1).Current.BoundingRectangle
        $x, $y = ($start.X + $start.Width / 2), ($start.Y + $start.Height * 0.6)
        $toX, $toY = ($end.X + $end.Width / 2), ($end.Y + $end.Height / 3)
        [void] [Kudari.Mouse]::SetCursorPos([int] $x, [int] $y)
        Start-Sleep -Milliseconds 200
        [Kudari.Mouse]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)
        foreach ($step in 1..10) {
            Start-Sleep -Milliseconds 50
            [void] [Kudari.Mouse]::SetCursorPos([int] ($x + ($toX - $x) * $step / 10), [int] ($y + ($toY - $y) * $step / 10))
            # A program hears of a drag only through moves of the mouse itself.
            [Kudari.Mouse]::mouse_event(0x1, 1, 0, 0, [UIntPtr]::Zero)
        }
        Start-Sleep -Milliseconds 300
        [Kudari.Mouse]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
        Invoke-Element $entry
    }
    $asked = Use-DroppedFile 'Copy Here'
    Test-Check 'a dropped file opens a menu' ([bool] $asked)
    $copied = Wait-For { Test-Path (Join-Path $to 'a b.txt') }
    Test-Check 'which copies it to the directory of the terminal' ([bool] $copied -and (Test-Path $file))
    [void] (Use-DroppedFile 'Paste Location')
    # A long path breaks into lines, also at its space, which the lines lose.
    $pasted = Wait-For { (@(Get-TerminalLines) -join '') -match 'from\\a ?b\.txt' }
    Test-Check 'or pastes its path' ([bool] $pasted)
    if (-not $pasted) { Write-Host "      lines: $((@(Get-TerminalLines) | Where-Object { $_ }) -join ' / ')" }
    [void] (Use-DroppedFile 'Move Here')
    $moved = Wait-For { (Test-Path (Join-Path $to 'a b (1).txt')) -and -not (Test-Path $file) }
    Test-Check 'or moves it, and never replaces another one' ([bool] $moved)
    if (-not ($asked -and $copied -and $moved)) { Write-Host "      there: $(@(Get-ChildItem $to | ForEach-Object { $_.Name }) -join ' / ')" }
    $errors = @(Get-Content $dropLog -ErrorAction SilentlyContinue | Where-Object { $_ -match 'qrc:/|TypeError|ReferenceError|QML' })
    Test-Check 'the QML reports no errors for dropped files' ($errors.Count -eq 0)
    if ($errors) { $errors | Select-Object -First 10 | ForEach-Object { Write-Host "      $_" } }
    [void] (Invoke-Element 'Quit')
    [void] $process.WaitForExit(10000)
} catch {
    Test-Check "the test runs through: $($_.Exception.Message)" $false
} finally {
    # Windows starts no test build at the next logon, and the user's own values are back.
    Remove-ItemProperty $runKey -Name Kudari -ErrorAction SilentlyContinue
    Remove-ItemProperty $approvedKey -Name Kudari -ErrorAction SilentlyContinue
    if ($null -ne $savedRun) { Set-ItemProperty $runKey -Name Kudari -Value $savedRun }
    if ($null -ne $savedApproved) { Set-ItemProperty $approvedKey -Name Kudari -Type Binary -Value $savedApproved }
    if (-not $process.HasExited) { $process | Stop-Process -Force }
    # Its thread would keep this program running.
    if ($source) { $source.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close() }
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "$failures failed"
exit [int] ($failures -ne 0)
