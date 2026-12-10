<#
.SYNOPSIS
Bump the version, tag it and push, which publishes a GitHub release.

.DESCRIPTION
`patate-fip` releases are built by .github/workflows/release.yml from a `vX.Y.Z`
tag. This script does the local half of that: it checks the tree is clean and on
main, writes the new version into Cargo.toml, refreshes Cargo.lock, runs the
checks AGENTS.md requires before committing, then commits, tags and pushes.

The pushed tag starts the release workflow, which builds one archive per
platform (Windows x86_64, Linux x86_64, macOS arm64 and x86_64), adds sha256
sums and creates the release with generated notes. A version with a pre-release
suffix (`0.2.0-rc.1`) is published as a pre-release.

Nothing is committed if a check fails: Cargo.toml and Cargo.lock are restored.

.PARAMETER Version
The version to release, without the leading `v`, for example `0.2.0`.

.PARAMETER DryRun
Print the steps without touching the repository.

.PARAMETER Yes
Do not ask for confirmation before committing, tagging and pushing.

.PARAMETER SkipChecks
Skip fmt, clippy and the tests (use only when they were just run by hand).

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts/release.ps1 -Version 0.2.0

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts/release.ps1 -Version 0.2.0 -DryRun
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Version,

    [switch] $DryRun,
    [switch] $Yes,
    [switch] $SkipChecks
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Tag = "v$Version"

function Write-Step {
    param([string] $Message)
    Write-Host "==> $Message" -ForegroundColor Cyan
}

function Invoke-External {
    param([string] $What, [string] $Program, [string[]] $Arguments)

    Write-Host "    $Program $($Arguments -join ' ')" -ForegroundColor DarkGray
    if ($DryRun) { return }

    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$What failed (exit $LASTEXITCODE)"
    }
}

function Get-CommandOutput {
    param([string] $Program, [string[]] $Arguments)

    # Native stderr must not become a terminating error just because the caller
    # runs with $ErrorActionPreference = 'Stop'.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $Program @Arguments 2>&1
        if ($LASTEXITCODE -ne 0) { return $null }
        return ($output | Out-String).Trim()
    }
    finally {
        $ErrorActionPreference = $previous
    }
}

# --- Sanity checks -----------------------------------------------------------

if ($Version -notmatch '^\d+\.\d+\.\d+([-+][0-9A-Za-z.\-]+)?$') {
    throw "Version must look like 0.2.0 or 0.2.0-rc.1, not '$Version'."
}

if (-not (Test-Path -LiteralPath 'Cargo.toml')) {
    throw 'Run this from the repository root (Cargo.toml not found).'
}

$branch = Get-CommandOutput git @('rev-parse', '--abbrev-ref', 'HEAD')
if ($branch -ne 'main') {
    throw "Releases are cut from main, but the current branch is '$branch'."
}

$dirty = Get-CommandOutput git @('status', '--porcelain')
if ($dirty) {
    throw "The working tree is not clean:`n$dirty"
}

if (Get-CommandOutput git @('rev-parse', '-q', '--verify', "refs/tags/$Tag")) {
    throw "The tag $Tag already exists."
}

Invoke-External 'git fetch' git @('fetch', '--tags', 'origin')
if (-not $DryRun) {
    $remoteTag = Get-CommandOutput git @('ls-remote', '--tags', 'origin', "refs/tags/$Tag")
    if ($remoteTag) {
        throw "The tag $Tag already exists on origin."
    }
}

# --- Version bump -----------------------------------------------------------

$cargoPath = Join-Path (Get-Location) 'Cargo.toml'
$lines = [System.IO.File]::ReadAllText($cargoPath) -split "`n"
$seenPackage = $false
$bumped = $false
$oldVersion = ''

for ($i = 0; $i -lt $lines.Count; $i++) {
    $line = $lines[$i]
    if ($line -match '^\[package\]\s*$') { $seenPackage = $true; continue }
    if ($line -match '^\[') { $seenPackage = $false; continue }
    if ($seenPackage -and $line -match '^version = "(?<version>[^"]*)"\s*$') {
        $oldVersion = $Matches['version']
        $lines[$i] = $line -replace '(?<=^version = ")[^"]*(?=")', $Version
        $bumped = $true
        break
    }
}

if (-not $bumped) {
    throw 'Could not find the [package] version in Cargo.toml.'
}
if ($oldVersion -eq $Version) {
    throw "Cargo.toml is already at $Version; nothing to release."
}

Write-Step "patate-fip $oldVersion -> $Version ($Tag)"
if (-not $DryRun) {
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($cargoPath, ($lines -join "`n"), $utf8)
}

# Cargo keeps the crate's own version in Cargo.lock; `update --workspace` rewrites
# only the workspace members, so no dependency is bumped by a release.
Invoke-External 'cargo update' cargo @('update', '--workspace')

$committed = $false
try {
    # --- Checks --------------------------------------------------------------

    if (-not $SkipChecks) {
        Write-Step 'cargo fmt (check only, the release commit stays a version bump)'
        Invoke-External 'cargo fmt' cargo @('fmt', '--all', '--', '--check')

        Write-Step 'cargo clippy'
        Invoke-External 'cargo clippy' cargo @('clippy', '--all-targets', '--locked', '--', '-D', 'warnings')

        Write-Step 'cargo test'
        Invoke-External 'cargo test' cargo @('test', '--locked')
    }

    # --- Commit, tag, push ---------------------------------------------------

    Write-Step 'Commit Cargo.toml and Cargo.lock'
    Invoke-External 'git add' git @('add', 'Cargo.toml', 'Cargo.lock')

    if (-not $DryRun) {
        $staged = Get-CommandOutput git @('diff', '--cached', '--name-only')
        if (-not $staged) {
            throw 'Nothing staged: Cargo.lock did not change, was the version already current?'
        }
    }

    if (-not $Yes -and -not $DryRun) {
        Write-Host ''
        Write-Host "About to commit and push ${Tag} to origin, which publishes the release." -ForegroundColor Yellow
        $answer = Read-Host 'Continue? [y/N]'
        if ($answer -notmatch '^(y|yes)$') {
            throw 'Aborted on request; nothing was committed.'
        }
    }

    Invoke-External 'git commit' git @('commit', '-m', "Release $Tag")
    $committed = $true
    Invoke-External 'git tag' git @('tag', '-a', $Tag, '-m', "patate-fip $Tag")
    Invoke-External 'git push' git @('push', 'origin', 'HEAD')
    Invoke-External 'git push' git @('push', 'origin', $Tag)
}
catch {
    if (-not $committed -and -not $DryRun) {
        Write-Host ''
        Write-Host 'Failed before committing: restoring Cargo.toml and Cargo.lock.' -ForegroundColor Yellow
        # `git add` already staged the bump, so restore from HEAD, which resets
        # both the index and the working tree.
        & git checkout HEAD -- Cargo.toml Cargo.lock
    }
    throw
}

Write-Step 'Done'
Write-Host "The release workflow is building the binaries for ${Tag}:"
Write-Host '  https://github.com/Arlangue/patate-fip/actions/workflows/release.yml'
