# Installs the Occtoo CLI on Windows from its GitHub releases:
#
#   irm https://raw.githubusercontent.com/Occtoo/cli/main/install.ps1 | iex
#
# OCCTOO_VERSION picks a release, for example v0.1.0; the latest one by default.
# OCCTOO_INSTALL_DIR picks where occtoo.exe goes; %USERPROFILE%\.occtoo\bin by default.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    $releases = 'https://github.com/Occtoo/cli/releases'
    $version = if ($env:OCCTOO_VERSION) { $env:OCCTOO_VERSION } else { 'latest' }
    $directory = if ($env:OCCTOO_INSTALL_DIR) { $env:OCCTOO_INSTALL_DIR } else { Join-Path $env:USERPROFILE '.occtoo\bin' }
    $from = if ($version -eq 'latest') { "$releases/latest/download" } else { "$releases/download/$version" }
    $archive = 'occtoo-x86_64-pc-windows-msvc.zip'

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "occtoo: there is no build for 32-bit Windows: see $releases"
    }

    $temporary = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
    New-Item -ItemType Directory -Path $temporary | Out-Null
    try {
        Write-Host "Downloading $archive ($version)"
        Invoke-WebRequest -UseBasicParsing -Uri "$from/$archive" -OutFile (Join-Path $temporary $archive)
        Invoke-WebRequest -UseBasicParsing -Uri "$from/$archive.sha256" -OutFile (Join-Path $temporary 'checksum')
        $expected = ((Get-Content (Join-Path $temporary 'checksum') -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash (Join-Path $temporary $archive) -Algorithm SHA256).Hash
        if ($actual -ne $expected) {
            throw 'occtoo: the download does not match its checksum: try again'
        }
        Expand-Archive -Path (Join-Path $temporary $archive) -DestinationPath $temporary -Force
        New-Item -ItemType Directory -Force -Path $directory | Out-Null
        Move-Item -Force -Path (Join-Path $temporary 'occtoo.exe') -Destination (Join-Path $directory 'occtoo.exe')
    }
    finally {
        Remove-Item -Recurse -Force -Path $temporary
    }

    $installed = & (Join-Path $directory 'occtoo.exe') --version
    Write-Host "Installed $installed to $directory\occtoo.exe"

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $directory) {
        [Environment]::SetEnvironmentVariable('Path', (@($directory, $userPath) -ne '' -join ';'), 'User')
        Write-Host "Added $directory to your PATH: open a new terminal to use occtoo."
    }
}
