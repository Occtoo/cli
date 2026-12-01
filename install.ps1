# Installs the Occtoo CLI on Windows from its GitHub releases:
#
#   irm https://get.occtoo.com/install.ps1 | iex
#
# OCCTOO_VERSION picks a release, for example v0.1.0; the latest one by default.
# OCCTOO_INSTALL_DIR picks where occtoo.exe goes; %USERPROFILE%\.occtoo\bin by default.
# The folder is added to your PATH, for this window and for new ones.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    $releases = 'https://github.com/Occtoo/cli/releases'
    $version = if ($env:OCCTOO_VERSION) { $env:OCCTOO_VERSION } else { 'latest' }
    $directory = if ($env:OCCTOO_INSTALL_DIR) { $env:OCCTOO_INSTALL_DIR } else { Join-Path $env:USERPROFILE '.occtoo\bin' }
    $from = if ($version -eq 'latest') { "$releases/latest/download" } else { "$releases/download/$version" }
    $archive = 'occtoo-x86_64-pc-windows-msvc.zip'

    # Windows PowerShell 5.1 often cannot show emoji in its console, so it gets plain marks.
    $fancy = $PSVersionTable.PSVersion.Major -ge 7
    $sparkles = if ($fancy) { [char]::ConvertFromUtf32(0x2728) + ' ' } else { '' }
    $party = if ($fancy) { [char]::ConvertFromUtf32(0x1F389) + ' ' } else { '' }
    $book = if ($fancy) { [char]::ConvertFromUtf32(0x1F4D6) + ' ' } else { '' }
    $tick = if ($fancy) { [char]0x2713 } else { '+' }
    function Step($text) {
        Write-Host "   $tick " -ForegroundColor Green -NoNewline
        Write-Host $text
    }

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "occtoo: there is no build for 32-bit Windows: see $releases"
    }

    Write-Host ''
    Write-Host "${sparkles}Installing the Occtoo CLI " -NoNewline
    Write-Host "($version)" -ForegroundColor DarkGray
    Write-Host ''

    $temporary = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
    New-Item -ItemType Directory -Path $temporary | Out-Null
    try {
        Invoke-WebRequest -UseBasicParsing -Uri "$from/$archive" -OutFile (Join-Path $temporary $archive)
        Invoke-WebRequest -UseBasicParsing -Uri "$from/$archive.sha256" -OutFile (Join-Path $temporary 'checksum')
        Step "Downloaded $archive"
        $expected = ((Get-Content (Join-Path $temporary 'checksum') -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash (Join-Path $temporary $archive) -Algorithm SHA256).Hash
        if ($actual -ne $expected) {
            throw 'occtoo: the download does not match its checksum: try again'
        }
        Step 'Checked it against its SHA-256'
        Expand-Archive -Path (Join-Path $temporary $archive) -DestinationPath $temporary -Force
        New-Item -ItemType Directory -Force -Path $directory | Out-Null
        Move-Item -Force -Path (Join-Path $temporary 'occtoo.exe') -Destination (Join-Path $directory 'occtoo.exe')
    }
    finally {
        Remove-Item -Recurse -Force -Path $temporary
    }

    $installed = & (Join-Path $directory 'occtoo.exe') --version
    Step "Installed $installed to $directory\occtoo.exe"

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $directory) {
        [Environment]::SetEnvironmentVariable('Path', (@($directory, $userPath) -ne '' -join ';'), 'User')
        Step "Added $directory to your PATH"
    }
    if (($env:Path -split ';') -notcontains $directory) {
        $env:Path = "$directory;$env:Path"
    }

    Write-Host ''
    Write-Host "${party}Done!" -ForegroundColor Green
    Write-Host ''
    Write-Host '   Get started:'
    Write-Host '     occtoo auth login' -ForegroundColor Cyan -NoNewline
    Write-Host '    # sign in to your organization' -ForegroundColor DarkGray
    Write-Host '     occtoo --help' -ForegroundColor Cyan -NoNewline
    Write-Host '        # see what it can do' -ForegroundColor DarkGray
    Write-Host ''
    Write-Host "   ${book}https://docs.occtoo.com/cli/overview" -ForegroundColor DarkGray
    Write-Host ''
}
