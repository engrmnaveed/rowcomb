# Installs Rowcomb on Windows, or updates it. In PowerShell:
#
#   irm https://16xlabs.com/rowcomb.ps1 | iex
#
# In Command Prompt:
#
#   powershell -c "irm https://16xlabs.com/rowcomb.ps1 | iex"
#
# It downloads the program for this computer from GitHub, checks it, and puts it in your own programs folder.
# It never needs administrator rights. Source: https://github.com/engrmnaveed/rowcomb/blob/main/install.ps1
#
# With options:  & ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -Uninstall
param(
    [string]$Version,   # Install this version, such as 0.3.1, instead of the latest
    [string]$To,        # Put it here instead of the usual folder
    [switch]$Uninstall  # Remove Rowcomb again
)

# Everything runs from here, so a download that stops halfway does nothing.
function Install-Rowcomb {
    param([string]$Version, [string]$To, [switch]$Uninstall)
    $ErrorActionPreference = 'Stop'

    # ---- What people see ----
    # Someone who watches a window gets a display with progress. Scripts and logs get a few plain lines.
    # ROWCOMB_SHOW=always is for testing the display where there is no window.
    $forced = $env:ROWCOMB_SHOW -eq 'always'
    $rich = $forced -or ($Host.Name -eq 'ConsoleHost' -and -not [Console]::IsOutputRedirected)
    $state = @{ Named = $Version -replace '^v', ''; Changed = $false; Ready = ''; Notes = @(); Doing = 'installed' }
    # This file has only plain letters, because older PowerShell garbles anything else. So these signs are made from numbers.
    # The font of the classic window lacks some that Windows Terminal has.
    $modern = $forced -or $env:WT_SESSION
    $sign = if ($modern) { @{ Logo = [char]0x2B22; Done = [char]0x2713; Bad = [char]0x2717; Full = [char]0x2501; Rest = [char]0x2500 } }
    else { @{ Logo = [char]0x2666; Done = [char]0x221A; Bad = 'x'; Full = [char]0x2588; Rest = [char]0x2591 } }
    $turns = if ($modern) { 0x280B, 0x2819, 0x2839, 0x2838, 0x283C, 0x2834, 0x2826, 0x2827, 0x2807, 0x280F | ForEach-Object { [char]$_ } }
    else { '|', '/', '-', '\' }
    $width = try { [Console]::WindowWidth } catch { 80 }
    if ($width -lt 20) { $width = 80 }
    # Something is done: in the display with something quieter behind it, or as a plain line if there is one.
    function Write-Done([string]$Text, [string]$More, [string]$Plain) {
        if ($rich) {
            Clear-Line
            Write-Host "  $($sign.Done) " -ForegroundColor Green -NoNewline
            Write-Host $Text -NoNewline
            Write-Host $(if ($More) { "  $More" }) -ForegroundColor DarkGray
        }
        elseif ($Plain) { Write-Host $Plain }
    }
    function Clear-Line { Write-Host "`r$(' ' * ($width - 1))`r" -NoNewline }
    # Something to know. The display keeps it for the end.
    function Write-Note([string]$Text) {
        if ($rich) { $state.Notes += $Text } else { Write-Host "Note: $Text" }
    }
    function Write-Progress-Line([int]$Turn, [long]$Now, [long]$Whole) {
        $label = "Downloading Rowcomb$(if ($state.Named) { ' ' + $state.Named })"
        $size = if ($Whole -gt 0) { '{0:0.0} of {1:0.0} MB' -f ($Now / 1e6), ($Whole / 1e6) } else { '{0:0.0} MB' -f ($Now / 1e6) }
        $room = [Math]::Min(28, $width - $label.Length - $size.Length - 10)
        Write-Host "`r  $($turns[$Turn % $turns.Count]) " -ForegroundColor Yellow -NoNewline
        Write-Host "$label  " -NoNewline
        if ($Whole -gt 0 -and $room -ge 8) {
            $full = [int][Math]::Floor($room * [Math]::Min($Now, $Whole) / $Whole)
            Write-Host ([string]$sign.Full * $full) -ForegroundColor Yellow -NoNewline
            Write-Host "$([string]$sign.Rest * ($room - $full))  " -ForegroundColor DarkGray -NoNewline
        }
        Write-Host "$size " -ForegroundColor DarkGray -NoNewline
    }

    # ---- What it does ----
    # Gets a file, and shows how far it is if someone is watching.
    function Get-File([string]$Url, [string]$Out, [bool]$Show) {
        $safe = $Url -like 'https:*'
        try {
            for ($hop = 0; ; $hop++) {
                $ask = [Net.WebRequest]::Create($Url)
                $ask.UserAgent = 'rowcomb-installer'
                $ask.Timeout = 30000
                $ask.ReadWriteTimeout = 60000 # For a connection that falls silent halfway.
                $ask.AllowAutoRedirect = $false # GitHub's address for the latest version names it, so it is worth a look.
                $answer = $ask.GetResponse()
                $next = $answer.Headers['Location']
                if (-not $next) { break }
                $answer.Close()
                if ($next -match '/releases/download/v([0-9A-Za-z.-]+)/') { $state.Named = $Matches[1] }
                $Url = (New-Object Uri ([Uri]$Url), $next).AbsoluteUri
                if ($hop -ge 8 -or ($safe -and $Url -notlike 'https:*')) { throw 'the address leads nowhere' }
            }
            try {
                $in = $answer.GetResponseStream()
                $file = [IO.File]::Create($Out)
                $some = New-Object byte[] 65536
                $clock = [Diagnostics.Stopwatch]::StartNew()
                $drawn = -1000
                for ($turn = 0; ($n = $in.Read($some, 0, $some.Length)) -gt 0; ) {
                    $file.Write($some, 0, $n)
                    # Drawing takes longer than downloading, so this happens only now and then.
                    if ($Show -and $clock.ElapsedMilliseconds - $drawn -ge 100) {
                        $drawn = $clock.ElapsedMilliseconds
                        Write-Progress-Line ($turn++) $file.Length $answer.ContentLength
                    }
                }
                if ($answer.ContentLength -gt 0 -and $file.Length -ne $answer.ContentLength) { throw 'the connection broke off' }
            }
            finally {
                if ($file) { $file.Dispose() }
                $answer.Close()
            }
        }
        catch {
            # Did the server say no, or was there no answer at all?
            for ($e = $_.Exception; $e; $e = $e.InnerException) { if ($e -is [Net.WebException] -and $e.Response) { $no = $true } }
            if (-not $no) { throw "it can't reach github.com. Are you connected to the internet?" }
            if ($Version) { throw "version $Version could not be downloaded. All versions are at https://github.com/engrmnaveed/rowcomb/releases" }
            throw 'the program could not be downloaded. Please try again in a few minutes.'
        }
    }
    function Invoke-Install {
        if (-not $To) { $To = Join-Path $env:LOCALAPPDATA 'Programs\Rowcomb' }
        $To = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($To).TrimEnd('\')
        $exe = Join-Path $To 'rowcomb.exe'
        $short = Join-Path $To 'rwc.exe'
        # Windows' own functions do this, because the commands for it are missing when Command Prompt was started from a
        # newer PowerShell.
        function Get-Sum([string]$File) {
            $stream = [IO.File]::Open($File, 'Open', 'Read', 'Read, Delete')
            try { [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($stream)) -replace '-', '' }
            finally { $stream.Dispose() }
        }
        # The short name is a second name for the very same file. Anything else called rwc belongs to someone else.
        $ours = (Test-Path $short) -and (Test-Path $exe) -and (Get-Sum $short) -eq (Get-Sum $exe)

        # Windows can't delete a program that is running, but it can move it aside. A page of ours ends within seconds.
        function Remove-Used([string]$File) {
            for ($i = 0; $i -lt 20; $i++) {
                try { Remove-Item $File -ErrorAction Stop; return } catch { Start-Sleep -Milliseconds 100 }
            }
            Move-Item $File (Join-Path ([IO.Path]::GetTempPath()) "rowcomb.old-$([guid]::NewGuid())")
        }

        # The user's own PATH, with names such as %USERPROFILE% left as they are.
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
        $folders = $path -split ';'
        function Save-Path([string]$New) {
            $key.SetValue('Path', $New, $kind)
            # This also tells Windows, so that new windows know about it.
            [Environment]::SetEnvironmentVariable('RowcombInstaller', '1', 'User')
            [Environment]::SetEnvironmentVariable('RowcombInstaller', $null, 'User')
        }

        # What this script did to a folder that isn't only ours, so that removing takes back exactly that.
        $memo = Join-Path $To 'rowcomb-installer.txt'
        $did = @(if (Test-Path $memo) { Get-Content $memo })

        if ($Uninstall) {
            $state.Doing = 'removed'
            if (-not (Test-Path $exe)) {
                Write-Done "Rowcomb is not in $To" '' "Rowcomb is not in $To"
                $other = Get-Command rowcomb -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
                if ($other -and (Split-Path $other.Source) -ne $To) {
                    $at = Split-Path $other.Source
                    $how = if ($at -like '*\.cargo\bin') { 'cargo uninstall rowcomb' }
                    else { "& ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -Uninstall -To '$at'" }
                    Write-Host "$(if ($rich) { "`n  " })Nothing was removed. Rowcomb is in $at. To remove that one: $how"
                    return
                }
            }
            else {
                # A page that is still open would go on without its program, and the plugin for coding agents is of no use then.
                # If one of them doesn't answer, that is no reason to stop.
                $guide = 'https://github.com/engrmnaveed/rowcomb/blob/main/docs/beside-your-agent.md'
                try {
                    if (((& $exe --help) -join ' ') -match 'plugin remove') {
                        & $exe stop | Out-Null
                        if ($rich -and -not $forced) { & $exe plugin remove }
                        elseif (((& $exe plugin remove) -join ' ') -match '"removed":\["') { Write-Host 'Took its plugin out of your coding agents' }
                    }
                    else { Write-Note "This version can't take its plugin out of your coding agents. If you added it: $guide" }
                }
                catch { Write-Note "Its plugin may still be in your coding agents: $guide" }
                $state.Changed = $true
                if ($ours) { Remove-Used $short }
                Remove-Used $exe
                Write-Done "Removed Rowcomb from $To" '' "Removed $exe"
            }
            Get-ChildItem $To -Filter 'rowcomb.old-*' -ErrorAction SilentlyContinue | ForEach-Object { try { Remove-Used $_.FullName } catch { } }
            if (Test-Path $memo) { Remove-Item $memo }
            $rest = @(Get-ChildItem $To -Force -ErrorAction SilentlyContinue)
            # Other programs in this folder are found by the same entry, and an entry that was there before isn't ours.
            if ($did -contains 'path' -and $folders -contains $To) {
                if ($rest) { Write-Done "Left $To on your PATH" 'other files are in it' "Left $To on your PATH, because other files are in it" }
                else {
                    # Everything else stays exactly as it is, even an empty entry.
                    $us = [regex]::Escape($To)
                    Save-Path ($path -replace "(?<=^|;)$us;", '' -replace ";?(?<=^|;)$us$", '')
                    Write-Done 'Took it out of your PATH' '' 'Took it out of your PATH'
                }
            }
            if ($did -contains 'folder' -and -not $rest) { Remove-Item $To }
            # Programs that Rowcomb has fetched for itself. Nobody else uses them, and nothing of the user's own is in there.
            $addons = Join-Path $env:LOCALAPPDATA 'rowcomb\addons'
            if (Test-Path $addons) { Remove-Item $addons -Recurse -Force; Write-Done 'Removed its add-ons' '' 'Removed its add-ons' }
            $kept = @()
            foreach ($k in @((Join-Path $env:LOCALAPPDATA 'rowcomb'), 'Your checkpoints, which are copies of your data, are still in'),
                @((Join-Path $env:APPDATA 'rowcomb'), 'Your labels and connections are still in')) {
                if (Test-Path $k[0]) { $kept += "$($k[1]) $($k[0])" }
            }
            # Only a connection that somebody has added can have a password of its own.
            if (Test-Path (Join-Path $env:APPDATA 'rowcomb\connections.json')) {
                Write-Note 'Passwords that you gave to Rowcomb are still in the Credential Manager, with rowcomb in their name.'
            }
            if ($rich) {
                Write-Host "`n  Rowcomb is gone. Thank you for trying it."
                foreach ($k in $kept) { Write-Host "  $k" }
                if ($kept) { Write-Host "  If you don't need them any more, delete these folders." -ForegroundColor DarkGray }
                foreach ($n in $state.Notes) { Write-Host "`n  ! " -ForegroundColor Yellow -NoNewline; Write-Host $n -NoNewline }
                Write-Host
            }
            else { foreach ($k in $kept) { Write-Host $k } }
            return
        }

        # This program may run in emulation, so ask about the computer and not about the program.
        $cpu = [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine')
        $target = switch ($cpu) {
            'AMD64' { 'x86_64-pc-windows-msvc' }
            'ARM64' { 'aarch64-pc-windows-msvc' }
            default { throw "there is no ready-made version for a $cpu processor." }
        }
        $Version = $Version -replace '^v', ''
        if ($Version -and $Version -notmatch '^[0-9A-Za-z.-]+$') { throw "$Version is not a version." }
        # ROWCOMB_FROM is for testing the installer before a release.
        $from = if ($env:ROWCOMB_FROM) { $env:ROWCOMB_FROM } else { 'https://github.com/engrmnaveed/rowcomb/releases' }
        $from = if ($Version) { "$from/download/v$Version" } else { "$from/latest/download" }
        $file = "rowcomb-$target.zip"

        $temp = Join-Path ([IO.Path]::GetTempPath()) "rowcomb-$([guid]::NewGuid())"
        New-Item -ItemType Directory $temp | Out-Null
        try {
            Write-Done "Your computer: Windows on an $(if ($cpu -eq 'ARM64') { 'ARM' } else { 'Intel or AMD' }) processor"
            if (-not $rich) { Write-Host "Downloading Rowcomb $(if ($Version) { $Version } else { '(latest version)' }) for $target" }
            $was = try { if (Test-Path $exe) { ((& $exe --version) -split ' ')[1] } } catch { }
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 # TLS 1.2
            $clock = [Diagnostics.Stopwatch]::StartNew()
            Get-File "$from/$file" (Join-Path $temp $file) $rich
            $size = (Get-Item (Join-Path $temp $file)).Length / 1e6
            $took = [Math]::Max(1, [int]$clock.Elapsed.TotalSeconds)
            Write-Done "Downloaded Rowcomb$(if ($state.Named) { ' ' + $state.Named })" ('{0:0.0} MB in {1} s' -f $size, $took)
            Get-File "$from/SHA256SUMS" (Join-Path $temp 'sums') $false
            $want = (@(Get-Content (Join-Path $temp 'sums') | Where-Object { $_ -match "[ *]$([regex]::Escape($file))$" })[0] -split '\s+')[0]
            $got = Get-Sum (Join-Path $temp $file)
            if (-not $want -or $want -ne $got) { throw 'the download is damaged. Please try again.' }
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $temp $file), (Join-Path $temp 'new'))
            $new = Join-Path $temp 'new\rowcomb\rowcomb.exe'
            $is = & $new --version
            if ($LASTEXITCODE -ne 0) { throw "the program doesn't run on this computer." }
            Write-Done 'Checked that nothing is missing or damaged'

            if (Test-Path $exe -PathType Container) { throw "$To has a folder called rowcomb.exe, where the program would go. Choose another place with -To." }
            if (-not (Test-Path $To)) {
                New-Item -ItemType Directory $To -Force | Out-Null
                $did += 'folder'
            }
            # The new program is complete beside the old one before that is touched.
            $next = Join-Path $To "rowcomb.new-$([guid]::NewGuid())"
            try { Copy-Item $new $next; if ((Get-Sum $next) -ne (Get-Sum $new)) { throw "$To can't be written to in full." } }
            catch { Remove-Item $next -ErrorAction SilentlyContinue; throw }
            Get-ChildItem $To -Filter 'rowcomb.old-*' | Remove-Item -ErrorAction SilentlyContinue
            # Windows can't replace a program that is running, but it can move it aside. If the last step fails, everything goes back.
            $aside = @()
            try {
                foreach ($f in @($short | Where-Object { $ours }) + @($exe)) {
                    if (Test-Path $f) {
                        $old = Join-Path $To "rowcomb.old-$([guid]::NewGuid())"
                        Move-Item $f $old
                        $aside += , @($old, $f)
                    }
                }
                Move-Item $next $exe
            }
            catch {
                foreach ($a in $aside) { if (-not (Test-Path $a[1])) { Move-Item $a[0] $a[1] -ErrorAction SilentlyContinue } }
                Remove-Item $next -ErrorAction SilentlyContinue
                throw
            }
            $state.Changed = $true
            Get-ChildItem $To -Filter 'rowcomb.old-*' | Remove-Item -ErrorAction SilentlyContinue
            $number = ($is -split ' ')[1]
            if (-not $was) { Write-Done "Installed in $To" '' "Installed $is in $To" }
            elseif ($was -eq $number) { Write-Done "Put version $number in place again" 'you had it already' "Installed $is in $To" }
            else { Write-Done "Updated from $was to $number" "in $To" "Installed $is in $To" }
            $start = 'rowcomb'
            if ((Test-Path $short) -or (Get-Command rwc -ErrorAction SilentlyContinue)) {
                Write-Note 'rwc, the short name for Rowcomb, already means something else here, so it was left alone.'
            }
            else {
                try { New-Item -ItemType HardLink -Path $short -Target $exe | Out-Null; $start = 'rwc' } catch { }
            }
        }
        finally { Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue }

        $added = $folders -notcontains $To
        if ($added) {
            Save-Path $(if ($path -eq '') { $To } elseif ($path.EndsWith(';')) { "$path$To;" } else { "$path;$To" })
            $did += 'path'
            Write-Done 'New windows will find it' 'added to your PATH' 'Added it to your PATH'
        }
        # In the usual folder nothing else can be, so an earlier version needs no note about it.
        if (-not (Test-Path $memo) -and $To -eq (Join-Path $env:LOCALAPPDATA 'Programs\Rowcomb')) { $did += 'folder', 'path' }
        if ($did) { Set-Content $memo ($did | Select-Object -Unique) }
        if (($env:Path -split ';') -notcontains $To) { $env:Path = "$env:Path;$To" }

        $first = Get-Command rowcomb -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($first -and $first.Source -ne $exe) { Write-Note "another copy at $($first.Source) may start instead of this one." }
        # The command for Command Prompt runs in a PowerShell of its own, so that window doesn't know the new PATH yet.
        $elsewhere = $added -and [Environment]::CommandLine -match 'rowcomb\.ps1'
        if (-not $rich) {
            $start = if ($start -eq 'rwc') { 'rowcomb, or rwc for short' } else { $start }
            Write-Host "`nTo start, $(if ($elsewhere) { 'open a new window, ' })go to a project and run: $start"
            return
        }
        Write-Host "`n  $($sign.Logo) " -ForegroundColor Yellow -NoNewline
        Write-Host "Rowcomb $number is ready"
        $here = $first -and ('.git', '.env', 'compose.yaml', 'docker-compose.yml' | Where-Object { Test-Path $_ })
        Write-Host "  $(if ($elsewhere) { 'Open a new window, go to one of your projects and type:' }
            elseif ($here) { 'To open the project you are in, type:' } else { 'Go to one of your projects and type:' })"
        Write-Host "`n      $start`n" -ForegroundColor Yellow
        $page = 'https://github.com/engrmnaveed/rowcomb'
        if (-not $was) { Write-Host '  First steps: ' -ForegroundColor DarkGray -NoNewline; Write-Host "$page#first-steps" }
        elseif ($was -ne $number) { Write-Host '  What is new: ' -ForegroundColor DarkGray -NoNewline; Write-Host "$page/releases/tag/v$number" }
        foreach ($n in $state.Notes) { Write-Host "`n  ! " -ForegroundColor Yellow -NoNewline; Write-Host $n -NoNewline }
        Write-Host $(if ($state.Notes) { "`n" })
        $state.Ready = $exe
    }

    if ($rich) {
        Write-Host "`n  $($sign.Logo) " -ForegroundColor Yellow -NoNewline
        Write-Host 'Rowcomb'
        Write-Host "  See what changed in your database, and roll it back`n" -ForegroundColor DarkGray
        if (-not $forced) { [Console]::CursorVisible = $false }
    }
    try { Invoke-Install }
    catch {
        $why = "$_"
        if (-not $rich -or $forced) { throw "Rowcomb was not $($state.Doing): $why" }
        Clear-Line
        Write-Host "  $($sign.Bad) Rowcomb was not $($state.Doing)" -ForegroundColor Red
        Write-Host "    $($why.Substring(0, 1).ToUpper())$($why.Substring(1))"
        if (-not $state.Changed) { Write-Host '    Nothing on your computer was changed.' -ForegroundColor DarkGray }
        Write-Host
    }
    finally { if ($rich -and -not $forced) { [Console]::CursorVisible = $true } }
    # Rowcomb itself knows how to find coding agents, and asks whether to add its plugin to them.
    if ($state.Ready -and -not $forced -and ((& $state.Ready --help) -join ' ') -match 'plugin offer') { & $state.Ready plugin offer }
}
Install-Rowcomb -Version $Version -To $To -Uninstall:$Uninstall
