# Tries the Windows installer the way people use it, with the packages in dist/ served from this computer.
#
#   scripts/check-install.ps1 -From http://127.0.0.1:8000
#
# It works in a folder of its own and puts the user's PATH back as it was. scripts/serve.sh serves the packages.
param([Parameter(Mandatory)][string]$From)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$work = Join-Path ([IO.Path]::GetTempPath()) "rowcomb-check-$([guid]::NewGuid())"
$to = Join-Path $work 'my tools'
function Read-UserPath { [string][Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Write-UserPath([string]$Path) { [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true).SetValue('Path', $Path, 'ExpandString') }
$original = Read-UserPath
$script = Invoke-RestMethod "$From/install.ps1"
function Invoke-Installer([hashtable]$With = @{}, [string]$Source = $From, [string]$Where = $to) {
    $env:ROWCOMB_FROM = $Source
    & ([scriptblock]::Create($script)) -To $Where @With 6>&1 | Out-String -Width 4096
}
function Assert($What, $Good, $Said) {
    if ($Good) { Write-Host "  ok    $What" } else { Write-Host "  FAIL  $What`n$Said"; throw $What }
}
function Get-Failure([scriptblock]$Do) { try { & $Do | Out-Null; '' } catch { "$_" } }

Write-Host "With PowerShell $($PSVersionTable.PSVersion) on $env:PROCESSOR_ARCHITECTURE"
try {
    $said = Invoke-Installer
    $exe = Join-Path $to 'rowcomb.exe'
    $is = & $exe --version
    Assert 'installs, and the program runs' ($is -match '^rowcomb \d') $said
    $short = Join-Path $to 'rwc.exe'
    Assert 'runs by its short name too' ((& $short --version) -eq $is) $said
    Assert 'is on the PATH once' (@((Read-UserPath) -split ';' | Where-Object { $_ -eq $to }).Count -eq 1) $said
    Assert 'can be started right away' ((Get-Command rowcomb).Source -eq $exe) $said

    $lock = [IO.File]::Open($exe, 'Open', 'Read', 'Read, Delete') # As if it were running.
    $said = Invoke-Installer
    $lock.Close()
    Assert 'updates, even while it is in use' ((& $exe --version) -eq $is -and (& $short --version) -eq $is) $said
    Assert 'is still on the PATH only once' (@((Read-UserPath) -split ';' | Where-Object { $_ -eq $to }).Count -eq 1) $said

    $said = Invoke-Installer @{ Version = 'v' + ($is -split ' ')[1] }
    Assert 'installs a chosen version' ((& $exe --version) -eq $is) $said
    $said = Get-Failure { Invoke-Installer -Source "$From/damaged" }
    Assert 'refuses a damaged download' ($said -match 'damaged') $said
    $said = Get-Failure { Invoke-Installer -Source "$From/nowhere" }
    Assert 'says so when a version does not exist' ($said -match 'could not be downloaded') $said
    Assert 'keeps the working program after a failure' ((& $exe --version) -eq $is) $said

    # Nobody can move this file, as when a virus scanner looks at it.
    $lock = [IO.File]::Open($exe, 'Open', 'Read', 'None')
    $said = Get-Failure { Invoke-Installer }
    $lock.Close()
    $left = @(Get-ChildItem $to -Filter 'rowcomb.new-*').Count + @(Get-ChildItem $to -Filter 'rowcomb.old-*').Count
    Assert 'keeps the old program if the new one cannot take its place' ($said -and (& $exe --version) -eq $is -and (& $short --version) -eq $is -and $left -eq 0) "$said, $left left"

    $said = Invoke-Installer @{ Uninstall = $true } -Where (Join-Path $work 'elsewhere')
    Assert 'removes nothing when it is somewhere else' ($said -match 'Nothing was removed.*my tools' -and (Test-Path $exe) -and (Read-UserPath) -match 'my tools') $said

    $env:ROWCOMB_SHOW = 'always'
    $said = Invoke-Installer
    Assert 'shows what happens' ($said -match '(?s)Your computer: .*Downloaded Rowcomb.*Checked that.* is ready.*rwc') $said
    Assert 'says that nothing new came' ($said -match 'you had it already') $said
    $said = Get-Failure { Invoke-Installer -Source "$From/damaged" }
    Assert 'refuses a damaged download with the display too' ($said -match 'damaged') $said
    $env:ROWCOMB_SHOW = $null

    # Only where nobody uses Rowcomb, as on a test machine.
    $states, $settings = (Join-Path $env:LOCALAPPDATA 'rowcomb'), (Join-Path $env:APPDATA 'rowcomb')
    $try = -not (Test-Path $states) -and -not (Test-Path $settings)
    if ($try) {
        $project = Join-Path $work 'orchard'
        New-Item -ItemType Directory (Join-Path $project '.git') -Force | Out-Null
        Push-Location $project
        $said = & $short page --link | Out-String
        Pop-Location
        Assert 'opens a page' ($said -match 'http://127.0.0.1' -and (Get-ChildItem (Join-Path $states 'serve'))) $said
        New-Item -ItemType Directory $settings -Force | Out-Null
        Set-Content (Join-Path $settings 'labels.json') 'x'
    }
    $said = Invoke-Installer @{ Uninstall = $true }
    if ($try) {
        Assert 'ends the page, and keeps labels' (-not (Test-Path $states) -and (Test-Path (Join-Path $settings 'labels.json'))) $said
        Assert 'says what is still there' ($said -match 'labels and connections are still in') $said
        Remove-Item $settings -Recurse
    }
    Assert 'removes itself' (-not (Test-Path $exe) -and -not (Test-Path $short) -and -not (Test-Path $to)) $said
    New-Item -ItemType Directory $to -Force | Out-Null
    Set-Content $short 'mine'
    Invoke-Installer | Out-Null
    $said = Invoke-Installer @{ Uninstall = $true }
    Assert 'leaves a rwc that belongs to something else alone' ((Get-Content $short) -eq 'mine' -and -not (Test-Path $exe)) $said
    Assert 'leaves other programs on the PATH' ((Read-UserPath) -match 'my tools' -and $said -match 'other files are in it') $said
    Remove-Item $short
    Write-UserPath $original
    Invoke-Installer | Out-Null
    $said = Invoke-Installer @{ Uninstall = $true }
    Assert 'leaves the PATH exactly as it was' ((Read-UserPath) -ceq $original -and (Test-Path $to)) $said
    # A folder that somebody had on the PATH before stays there, also when it is empty.
    Write-UserPath "C:\a;$to"
    Invoke-Installer | Out-Null
    $said = Invoke-Installer @{ Uninstall = $true }
    Assert 'leaves a folder on the PATH that was there before' ((Read-UserPath) -ceq "C:\a;$to" -and (Test-Path $to)) $said
    Write-UserPath $original
    foreach ($odd in '', 'C:\a', 'C:\a;', '%USERPROFILE%\bin;;C:\b;', ';C:\a') {
        Write-UserPath $odd
        Invoke-Installer | Out-Null
        $there = @((Read-UserPath) -split ';' | Where-Object { $_ -eq $to }).Count
        $said = Invoke-Installer @{ Uninstall = $true }
        Assert "puts back a PATH such as '$odd'" ($there -eq 1 -and (Read-UserPath) -ceq $odd) "it is now '$(Read-UserPath)'"
    }
    Write-UserPath $original

    # The command people paste. Without options it uses the usual folder, so only an unused one is tried.
    if (-not (Test-Path (Join-Path $env:LOCALAPPDATA 'Programs\Rowcomb'))) {
        $env:ROWCOMB_FROM = $From
        $said = cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -c `"irm $From/install.ps1 | iex`"" | Out-String
        $usual = Join-Path $env:LOCALAPPDATA 'Programs\Rowcomb\rowcomb.exe'
        Assert 'works from Command Prompt' ((& $usual --version) -eq $is) $said
        $to = Split-Path $usual
        $said = Invoke-Installer @{ Uninstall = $true }
        Assert 'leaves nothing behind' (-not (Test-Path $to) -and (Read-UserPath) -ceq $original) $said
    }
    Write-Host 'The installer works'
}
finally {
    if ((Read-UserPath) -cne $original) { Write-UserPath $original }
    $env:ROWCOMB_FROM = $null
    $env:ROWCOMB_SHOW = $null
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
