# Installs Rowcomb for the user who runs this. It needs no administrator rights, and changes no settings.
#
#   irm https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.ps1 | iex
#
# $env:ROWCOMB_BIN      another folder to install into
# $env:ROWCOMB_VERSION  another version than the newest, such as 0.1.0
# $env:ROWCOMB_FROM     a folder with the packages, in place of downloading them
& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  $file = 'rowcomb-x86_64-pc-windows-msvc.zip'
  $address = if ($env:ROWCOMB_VERSION) { "https://github.com/engrmnaveed/rowcomb/releases/download/v$env:ROWCOMB_VERSION" } else { 'https://github.com/engrmnaveed/rowcomb/releases/latest/download' }
  $to = if ($env:ROWCOMB_BIN) { $env:ROWCOMB_BIN } else { Join-Path $env:LOCALAPPDATA 'Programs\rowcomb' }
  $work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
  New-Item -ItemType Directory $work | Out-Null
  try {
    foreach ($f in $file, 'SHA256SUMS') {
      if ($env:ROWCOMB_FROM) { Copy-Item (Join-Path $env:ROWCOMB_FROM $f) $work } else { Invoke-WebRequest -UseBasicParsing "$address/$f" -OutFile (Join-Path $work $f) }
    }
    $wanted = (Get-Content (Join-Path $work 'SHA256SUMS') | Where-Object { $_.EndsWith(" $file") }) -split ' ' | Select-Object -First 1
    if (-not $wanted -or (Get-FileHash (Join-Path $work $file) -Algorithm SHA256).Hash -ne $wanted) {
      throw "What was downloaded isn't what was published, so nothing was installed"
    }
    Expand-Archive (Join-Path $work $file) $work
    New-Item -ItemType Directory -Force $to | Out-Null
    $new = Join-Path $to 'rowcomb.exe'
    # Windows lets a running program be renamed, but not replaced.
    if (Test-Path $new) { Move-Item -Force $new "$new.old" }
    Move-Item (Join-Path $work 'rowcomb\rowcomb.exe') $new
    Remove-Item -ErrorAction SilentlyContinue "$new.old"
    Write-Output "$(& $new --version) is in $to"
    if (($env:PATH -split ';') -contains $to) { Write-Output 'Go to a project and run: rowcomb' }
    else { Write-Output "This folder isn't on your PATH yet. To add it: [Environment]::SetEnvironmentVariable('PATH', [Environment]::GetEnvironmentVariable('PATH', 'User') + ';$to', 'User')" }
  } finally {
    Remove-Item -Recurse -Force $work
  }
}
