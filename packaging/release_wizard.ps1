# Interactive multi-channel release checklist wizard for RightType.
# Usage:
#   pwsh -File packaging\release_wizard.ps1
#   pwsh -File packaging\release_wizard.ps1 -DryRun
#   pwsh -File packaging\release_wizard.ps1 -Targets preflight,github,pages -DryRun -NoBrowser
#   pwsh -File packaging\release_wizard.ps1 -Version 2.7.2 -Targets winget,scoop,choco

param(
    [string]$Version,
    [string[]]$Targets,
    [switch]$DryRun,
    [switch]$NoBrowser
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$repo = "https://github.com/k-affan-th/RightType"

$ESC = [char]27
$C_RESET  = "$ESC[0m"
$C_BOLD   = "$ESC[1m"
$C_GREEN  = "$ESC[32m"
$C_RED    = "$ESC[31m"
$C_YELLOW = "$ESC[33m"
$C_CYAN   = "$ESC[36m"
$C_GRAY   = "$ESC[90m"

# Ensure UTF-8 output for Thai labels in Windows PowerShell/pwsh terminals.
try {
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
} catch {
}

# Resolve version from Cargo.toml when not explicitly provided.
if (-not $Version) {
    $verLine = Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $verLine) { throw "version not found in Cargo.toml" }
    $Version = $verLine.Matches[0].Groups[1].Value
}

$TagName = "v$Version"

$MenuItems = @(
    [ordered]@{
        Key         = "preflight"
        Default     = $true
        Title       = "Pre-flight Checks"
        Description = "git diff --check, release_metadata, winos lib tests"
    },
    [ordered]@{
        Key         = "github"
        Default     = $true
        Title       = "GitHub Push & Release Tag"
        Description = "Push main + tag $TagName (triggers x64/ARM64 release.yml)"
    },
    [ordered]@{
        Key         = "pages"
        Default     = $true
        Title       = "GitHub Pages Website"
        Description = "Deploy check via pages.yml + open Settings & live site"
    },
    [ordered]@{
        Key         = "winget"
        Default     = $false
        Title       = "WinGet (k-affan-th.RightType)"
        Description = "CI auto-PR or generate manifests via packaging\winget.ps1"
    },
    [ordered]@{
        Key         = "scoop"
        Default     = $false
        Title       = "Scoop (k-affan-th/scoop-bucket)"
        Description = "Generate righttype.json via packaging\scoop.ps1 + bucket sync"
    },
    [ordered]@{
        Key         = "choco"
        Default     = $false
        Title       = "Chocolatey (righttype, x64)"
        Description = "Pack .nupkg via packaging\choco.ps1 + optional choco push"
    },
    [ordered]@{
        Key         = "msix"
        Default     = $false
        Title       = "Microsoft Store (.msix)"
        Description = "Build .msix via packaging\msix.ps1 + open Partner Center"
    },
    [ordered]@{
        Key         = "verify"
        Default     = $false
        Title       = "Verify Package Manifests"
        Description = "Run packaging\verify_packages.ps1 -Version $Version"
    }
)

$ValidKeys = @($MenuItems | ForEach-Object { $_.Key })
$RecommendedKeys = @("preflight", "github", "pages", "winget", "scoop", "choco", "msix")

function Get-RepoStatus {
    $branch = "(unknown)"
    $ahead = "n/a"
    $dirtyFiles = @()
    $untrackedPrivate = $false
    $otherUntracked = @()
    $localTagExists = $false
    $remoteTagExists = $null

    Push-Location $root
    try {
        $b = (& git rev-parse --abbrev-ref HEAD 2>$null)
        if ($LASTEXITCODE -eq 0 -and $b) { $branch = ($b | Select-Object -First 1).Trim() }

        $cnt = (& git rev-list --count origin/main..HEAD 2>$null)
        if ($LASTEXITCODE -eq 0 -and $cnt) { $ahead = ($cnt | Select-Object -First 1).Trim() }

        $statusLines = @(& git status --porcelain 2>$null)
        foreach ($line in $statusLines) {
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            $code = $line.Substring(0, [Math]::Min(2, $line.Length))
            $path = if ($line.Length -gt 3) { $line.Substring(3).Trim() } else { "" }
            if ($path -like "RightType-private*" -or $path -like "`"RightType-private*") {
                $untrackedPrivate = $true
                continue
            }
            if ($code -eq "??") {
                $otherUntracked += $path
            } else {
                $dirtyFiles += $line
            }
        }

        $lt = (& git tag -l $TagName 2>$null)
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace(($lt -join ""))) {
            $localTagExists = $true
        }

        $rt = (& git ls-remote --tags origin "refs/tags/$TagName" 2>$null)
        if ($LASTEXITCODE -eq 0) {
            $remoteTagExists = -not [string]::IsNullOrWhiteSpace(($rt -join ""))
        }
    } catch {
        # Keep inspection read-only and non-fatal.
    } finally {
        Pop-Location
    }

    return [ordered]@{
        Branch           = $branch
        Ahead            = $ahead
        DirtyFiles       = $dirtyFiles
        OtherUntracked   = $otherUntracked
        UntrackedPrivate = $untrackedPrivate
        LocalTagExists   = $localTagExists
        RemoteTagExists  = $remoteTagExists
    }
}

function Show-Banner([hashtable]$Status, [bool]$IsDryRun) {
    Write-Host ""
    Write-Host "$C_BOLD$C_CYAN============================================================$C_RESET"
    Write-Host "$C_BOLD$C_CYAN  RightType Release Checklist Wizard  (v$Version)$C_RESET"
    Write-Host "$C_BOLD$C_CYAN============================================================$C_RESET"

    $modeLabel = if ($IsDryRun) { "$C_YELLOW[DRY-RUN]$C_RESET" } else { "$C_GREEN[LIVE]$C_RESET" }
    $localTagLabel = if ($Status.LocalTagExists) { "${C_YELLOW}$TagName exists locally${C_RESET}" } else { "${C_GRAY}$TagName not created yet${C_RESET}" }
    $remoteTagLabel = if ($null -eq $Status.RemoteTagExists) {
        "${C_GRAY}(remote check unavailable)${C_RESET}"
    } elseif ($Status.RemoteTagExists) {
        "${C_YELLOW}$TagName exists on origin${C_RESET}"
    } else {
        "${C_GREEN}$TagName not on origin${C_RESET}"
    }

    Write-Host "  Mode    : $modeLabel"
    Write-Host "  Branch  : $C_BOLD$($Status.Branch)$C_RESET  (ahead of origin/main: $C_BOLD$($Status.Ahead)$C_RESET)"
    Write-Host "  Tag     : $localTagLabel | $remoteTagLabel"

    if ($Status.DirtyFiles.Count -gt 0) {
        Write-Host "  Tree    : $C_YELLOW$($Status.DirtyFiles.Count) modified/staged file(s)$C_RESET"
    } else {
        Write-Host "  Tree    : $C_GREEN Clean (excluding RightType-private/)$C_RESET"
    }
    if ($Status.OtherUntracked.Count -gt 0) {
        Write-Host "  Untrack : $C_YELLOW$($Status.OtherUntracked.Count) untracked file(s): $($Status.OtherUntracked -join ', ')$C_RESET"
    }
    if ($Status.UntrackedPrivate) {
        Write-Host "  Note    : $C_GRAY RightType-private/ detected (ignored by wizard)$C_RESET"
    }
    Write-Host ""
}

function Confirm-Action([string]$Message) {
    if ($script:DryRun) {
        Write-Host "  $C_YELLOW[DRY-RUN]$C_RESET Would confirm: $Message"
        return $true
    }
    $reply = Read-Host "  $Message [y/N]"
    return ($reply -match '^(y|yes)$')
}

function Invoke-StepCmd([string]$Label, [scriptblock]$Action, [string]$DisplayCmd) {
    Write-Host "  $C_CYAN>$C_RESET $Label"
    if ($script:DryRun) {
        Write-Host "    $C_YELLOW[DRY-RUN]$C_RESET $DisplayCmd"
        return $true
    }
    $global:LASTEXITCODE = 0
    try {
        & $Action | Out-Host
        if ($LASTEXITCODE -ne 0) {
            Write-Host "    $C_RED[FAILED]$C_RESET exit code $LASTEXITCODE ($DisplayCmd)"
            return $false
        }
        Write-Host "    $C_GREEN[OK]$C_RESET $Label"
        return $true
    } catch {
        Write-Host "    $C_RED[FAILED]$C_RESET $($_.Exception.Message)"
        return $false
    }
}

function Open-ReleaseUrl([string]$Url) {
    if ($script:DryRun -or $script:NoBrowser) {
        Write-Host "  $C_GRAY[URL]$C_RESET $Url"
        return
    }
    Write-Host "  $C_CYAN[OPEN]$C_RESET $Url"
    try {
        Start-Process $Url | Out-Null
    } catch {
        Write-Warning "Could not open browser for $Url : $_"
    }
}

function Wait-ForGitHubRelease([string]$Ver) {
    if ($script:DryRun -or -not $script:GitHubTriggered -or $script:WaitedForRelease) {
        return
    }
    $script:WaitedForRelease = $true
    Write-Host ""
    Write-Host "$C_YELLOW[WAIT]$C_RESET GitHub Actions builds x64 + ARM64 and uploads SHA256.txt (typically a few minutes)."
    $gh = Get-Command gh -ErrorAction SilentlyContinue
    if ($gh) {
        $ans = Read-Host "  Check release v$Ver status via 'gh release view v$Ver' now? [y/N]"
        if ($ans -match '^(y|yes)$') {
            $ready = $false
            while (-not $ready) {
                & gh release view "v$Ver" *> $null
                if ($LASTEXITCODE -eq 0) {
                    Write-Host "  $C_GREEN[OK]$C_RESET Release v$Ver is live."
                    $ready = $true
                } else {
                    $retry = Read-Host "  Release v$Ver not published yet. Press Enter to re-check or type 's' to skip waiting"
                    if ($retry -match '^(s|skip)$') { break }
                }
            }
        }
    } else {
        Write-Host "  Tip: install GitHub CLI (gh) or confirm the Release page finished before resolving hashes."
        [void](Read-Host "  Press Enter to continue (or Ctrl+C to stop)")
    }
}

function Record-Result([string]$Key, [string]$Outcome, [string]$Note = "") {
    $script:Results.Add([ordered]@{
        Target  = $Key
        Outcome = $Outcome
        Note    = $Note
    })
}

# Normalize -Targets if provided on the command line.
$SelectedKeys = @()
if ($Targets -and $Targets.Count -gt 0) {
    $expanded = @()
    foreach ($entry in $Targets) {
        foreach ($part in ($entry -split ',')) {
            $k = $part.Trim().ToLowerInvariant()
            if ($k) { $expanded += $k }
        }
    }
    $invalid = @($expanded | Where-Object { $_ -notin $ValidKeys })
    if ($invalid.Count -gt 0) {
        throw "Unknown target(s): $($invalid -join ', '). Valid targets: $($ValidKeys -join ', ')"
    }
    $SelectedKeys = @($ValidKeys | Where-Object { $_ -in $expanded })
}

$RepoStatus = Get-RepoStatus
$script:DryRun = [bool]$DryRun
$script:NoBrowser = [bool]$NoBrowser
$script:GitHubTriggered = $false
$script:WaitedForRelease = $false
$script:Results = New-Object 'System.Collections.Generic.List[object]'

if ($SelectedKeys.Count -eq 0) {
    # Interactive checkbox loop.
    $selection = @{}
    foreach ($item in $MenuItems) {
        $selection[$item.Key] = [bool]$item.Default
    }

    while ($true) {
        Show-Banner -Status $RepoStatus -IsDryRun $script:DryRun
        Write-Host "${C_BOLD}เลือกช่องทาง/ขั้นตอนที่ต้องการดำเนินการ:${C_RESET}"
        Write-Host ""
        for ($i = 0; $i -lt $MenuItems.Count; $i++) {
            $item = $MenuItems[$i]
            $num = $i + 1
            $checked = if ($selection[$item.Key]) { "$C_GREEN[x]$C_RESET" } else { "$C_GRAY[ ]$C_RESET" }
            Write-Host ("  {0}. {1} {2}{3}{4}" -f $num, $checked, $C_BOLD, $item.Title, $C_RESET)
            Write-Host ("        {0}{1}{2}" -f $C_GRAY, $item.Description, $C_RESET)
        }
        Write-Host ""
        Write-Host "  ${C_GRAY}คำสั่ง: พิมพ์เลขเพื่อสลับ (เช่น 4 5 6 หรือ 1,2,3) | a=ทั้งหมด | n=ล้าง | r=ชุดแนะนำ | d=สลับ Dry-Run | Enter/go=เริ่ม | q=ออก${C_RESET}"
        $userInput = Read-Host "  >"
        if ($null -eq $userInput) {
            Write-Host "Cancelled."
            exit 0
        }
        $trimmed = $userInput.Trim().ToLowerInvariant()

        if ($trimmed -eq "" -or $trimmed -eq "go") {
            $SelectedKeys = @($ValidKeys | Where-Object { $selection[$_] })
            if ($SelectedKeys.Count -eq 0) {
                Write-Host "  ${C_YELLOW}กรุณาเลือกอย่างน้อย 1 รายการ หรือพิมพ์ q เพื่อออก${C_RESET}"
                continue
            }
            break
        }
        if ($trimmed -eq "q" -or $trimmed -eq "quit" -or $trimmed -eq "exit") {
            Write-Host "Exited without running any steps."
            exit 0
        }
        if ($trimmed -eq "a" -or $trimmed -eq "all") {
            foreach ($k in $ValidKeys) { $selection[$k] = $true }
            continue
        }
        if ($trimmed -eq "n" -or $trimmed -eq "none") {
            foreach ($k in $ValidKeys) { $selection[$k] = $false }
            continue
        }
        if ($trimmed -eq "r" -or $trimmed -eq "rec") {
            foreach ($k in $ValidKeys) { $selection[$k] = ($k -in $RecommendedKeys) }
            continue
        }
        if ($trimmed -eq "d" -or $trimmed -eq "dry") {
            $script:DryRun = -not $script:DryRun
            continue
        }

        $tokens = @($trimmed -split '[\s,]+' | Where-Object { $_ -ne "" })
        $anyMatched = $false
        foreach ($tok in $tokens) {
            $idx = 0
            if ([int]::TryParse($tok, [ref]$idx) -and $idx -ge 1 -and $idx -le $MenuItems.Count) {
                $k = $MenuItems[$idx - 1].Key
                $selection[$k] = -not $selection[$k]
                $anyMatched = $true
            } elseif ($tok -in $ValidKeys) {
                $selection[$tok] = -not $selection[$tok]
                $anyMatched = $true
            }
        }
        if (-not $anyMatched) {
            Write-Host "  ${C_YELLOW}ไม่เข้าใจคำสั่ง '$trimmed'${C_RESET}"
        }
    }
} else {
    Show-Banner -Status $RepoStatus -IsDryRun $script:DryRun
}

Write-Host "${C_BOLD}Selected targets:${C_RESET} $($SelectedKeys -join ', ')"
Write-Host ""

Push-Location $root
try {
    foreach ($key in $SelectedKeys) {
        Write-Host "$C_BOLD$C_CYAN--- [$key] ---$C_RESET"
        switch ($key) {
            "preflight" {
                $ok = $true
                if ($ok) { $ok = Invoke-StepCmd "Check whitespace/patch hygiene" { git diff --check } "git diff --check" }
                if ($ok) { $ok = Invoke-StepCmd "Run release_metadata test" { cargo test --test release_metadata } "cargo test --test release_metadata" }
                if ($ok) { $ok = Invoke-StepCmd "Run winos library tests" { cargo test --features winos --lib } "cargo test --features winos --lib" }
                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome "All pre-flight checks passed"
                } else {
                    Record-Result $key "FAILED" "Pre-flight check failed"
                }
            }

            "github" {
                if (-not $script:DryRun -and $RepoStatus.DirtyFiles.Count -gt 0) {
                    Write-Host "  $C_YELLOW[WARN]$C_RESET Working tree has uncommitted changes ($($RepoStatus.DirtyFiles.Count) file(s))."
                }
                if (-not (Confirm-Action "Push main and tag $TagName to origin (triggers release.yml)?")) {
                    Record-Result $key "SKIPPED" "User declined push/tag"
                    break
                }
                $ok = Invoke-StepCmd "Push main to origin" { git push origin main } "git push origin main"
                if ($ok) {
                    if ($RepoStatus.LocalTagExists) {
                        Write-Host "  $C_GRAY[INFO]$C_RESET Local tag $TagName already exists; skipping tag creation."
                    } else {
                        $ok = Invoke-StepCmd "Create git tag $TagName" { git tag $TagName } "git tag $TagName"
                    }
                }
                if ($ok) {
                    $ok = Invoke-StepCmd "Push tag $TagName to origin" { git push origin $TagName } "git push origin $TagName"
                }
                Open-ReleaseUrl "$repo/actions/workflows/release.yml"
                Open-ReleaseUrl "$repo/releases/tag/$TagName"
                if ($ok) {
                    if (-not $script:DryRun) { $script:GitHubTriggered = $true }
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome "main + $TagName"
                } else {
                    Record-Result $key "FAILED" "Git push or tag failed"
                }
            }

            "pages" {
                Write-Host "  Note: .github/workflows/pages.yml auto-deploys on push to main when site/**, docs/img/**, or CHANGELOG.md change."
                Write-Host "  First-time setup: Settings -> Pages -> Source: GitHub Actions."
                Open-ReleaseUrl "$repo/actions/workflows/pages.yml"
                Open-ReleaseUrl "$repo/settings/pages"
                Open-ReleaseUrl "https://k-affan-th.github.io/RightType/"
                $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                Record-Result $key $outcome "Opened Pages workflow, settings, and live site"
            }

            "winget" {
                Wait-ForGitHubRelease $Version
                Write-Host "  Note: release.yml auto-submits to microsoft/winget-pkgs if secret WINGET_TOKEN is configured."
                $ok = Invoke-StepCmd "Generate WinGet manifests" {
                    pwsh -File (Join-Path $PSScriptRoot "winget.ps1") -Version $Version
                } "pwsh -File packaging\winget.ps1 -Version $Version"
                if ($ok) {
                    Write-Host "  Next steps:"
                    Write-Host "    - With wingetcreate: wingetcreate submit `"dist\winget\$Version`""
                    Write-Host "    - Or open PR to microsoft/winget-pkgs under manifests/k/k-affan-th/RightType/$Version/"
                }
                Open-ReleaseUrl "https://github.com/microsoft/winget-pkgs/pulls?q=is%3Apr+RightType"
                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome "dist\winget\$Version"
                } else {
                    Record-Result $key "FAILED" "winget.ps1 failed"
                }
            }

            "scoop" {
                Wait-ForGitHubRelease $Version
                $ok = Invoke-StepCmd "Generate Scoop manifest" {
                    pwsh -File (Join-Path $PSScriptRoot "scoop.ps1") -Version $Version
                } "pwsh -File packaging\scoop.ps1 -Version $Version"
                $note = "dist\scoop\righttype.json"
                if ($ok -and -not $script:DryRun) {
                    $bucketPath = Read-Host "  Optional local path to scoop-bucket clone (Enter to skip copy)"
                    if (-not [string]::IsNullOrWhiteSpace($bucketPath)) {
                        $bucketDir = Join-Path $bucketPath.Trim() "bucket"
                        if (Test-Path $bucketDir) {
                            $srcJson = Join-Path $root "dist\scoop\righttype.json"
                            $dstJson = Join-Path $bucketDir "righttype.json"
                            Copy-Item -LiteralPath $srcJson -Destination $dstJson -Force
                            Write-Host "  $C_GREEN[OK]$C_RESET Copied to $dstJson"
                            if (Confirm-Action "Commit and push bucket/righttype.json in $bucketPath?") {
                                $ok = Invoke-StepCmd "Stage bucket manifest" { git -C $bucketPath add bucket/righttype.json } "git -C `"$bucketPath`" add bucket/righttype.json"
                                if ($ok) { $ok = Invoke-StepCmd "Commit bucket manifest" { git -C $bucketPath commit -m "righttype: Update to version $Version" } "git -C `"$bucketPath`" commit -m `"righttype: Update to version $Version`"" }
                                if ($ok) { $ok = Invoke-StepCmd "Push scoop-bucket" { git -C $bucketPath push } "git -C `"$bucketPath`" push" }
                                $note = if ($ok) { "Updated & pushed scoop-bucket" } else { "scoop-bucket push failed" }
                            } else {
                                $note = "Copied to local scoop-bucket (not pushed)"
                            }
                        } else {
                            Write-Warning "Directory not found: $bucketDir"
                            $note = "Manifest ready; local bucket path missing"
                        }
                    }
                }
                Open-ReleaseUrl "https://github.com/k-affan-th/scoop-bucket"
                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome $note
                } else {
                    Record-Result $key "FAILED" $note
                }
            }

            "choco" {
                Wait-ForGitHubRelease $Version
                $ok = Invoke-StepCmd "Pack Chocolatey package (.nupkg)" {
                    pwsh -File (Join-Path $PSScriptRoot "choco.ps1") -Version $Version
                } "pwsh -File packaging\choco.ps1 -Version $Version"
                $nupkgRel = "dist\choco\righttype.$Version.nupkg"
                $note = $nupkgRel
                if ($ok) {
                    $chocoCmd = Get-Command choco -ErrorAction SilentlyContinue
                    if ($script:DryRun) {
                        Write-Host "  $C_YELLOW[DRY-RUN]$C_RESET Would offer: choco push `"$nupkgRel`" --source https://push.chocolatey.org/"
                    } elseif ($chocoCmd) {
                        if (Confirm-Action "Push $nupkgRel to Chocolatey Community Repository?") {
                            $secKey = Read-Host "  Chocolatey API key (Enter to use saved key)" -AsSecureString
                            $plainKey = $null
                            try {
                                if ($secKey -and $secKey.Length -gt 0) {
                                    $bstr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($secKey)
                                    try {
                                        $plainKey = [System.Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
                                    } finally {
                                        [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
                                    }
                                    $ok = Invoke-StepCmd "Push to Chocolatey" {
                                        & $chocoCmd.Source push (Join-Path $root $nupkgRel) --source https://push.chocolatey.org/ --api-key $plainKey
                                    } "choco push `"$nupkgRel`" --source https://push.chocolatey.org/ --api-key ***"
                                } else {
                                    $ok = Invoke-StepCmd "Push to Chocolatey" {
                                        & $chocoCmd.Source push (Join-Path $root $nupkgRel) --source https://push.chocolatey.org/
                                    } "choco push `"$nupkgRel`" --source https://push.chocolatey.org/"
                                }
                            } finally {
                                $plainKey = $null
                            }
                            $note = if ($ok) { "Pushed to Chocolatey" } else { "choco push failed" }
                        } else {
                            $note = "Packed locally (push skipped)"
                        }
                    } else {
                        Write-Warning "Chocolatey CLI ('choco') not found in PATH. Files are staged in dist\choco\package\."
                        $note = "Staged only (choco CLI missing)"
                    }
                }
                Open-ReleaseUrl "https://community.chocolatey.org/packages/righttype/"
                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome $note
                } else {
                    Record-Result $key "FAILED" $note
                }
            }

            "msix" {
                $arches = @("x64")
                if (-not $script:DryRun) {
                    $archInput = Read-Host "  Target arch(es) [x64 / arm64 / both] (default: x64)"
                    switch ($archInput.Trim().ToLowerInvariant()) {
                        "arm64" { $arches = @("arm64") }
                        "both"  { $arches = @("x64", "arm64") }
                        default { $arches = @("x64") }
                    }
                }

                $idName = $env:RIGHTTYPE_MSIX_IDENTITY
                $publisher = $env:RIGHTTYPE_MSIX_PUBLISHER
                $displayName = $env:RIGHTTYPE_MSIX_DISPLAY_NAME

                if ($script:DryRun) {
                    if (-not $idName) { $idName = "<IdentityName>" }
                    if (-not $publisher) { $publisher = "<Publisher>" }
                    if (-not $displayName) { $displayName = "<PublisherDisplayName>" }
                } else {
                    Write-Host "  Enter Partner Center Product identity values (or set RIGHTTYPE_MSIX_IDENTITY / RIGHTTYPE_MSIX_PUBLISHER / RIGHTTYPE_MSIX_DISPLAY_NAME):"
                    if (-not $idName) { $idName = (Read-Host "  IdentityName").Trim() }
                    if (-not $publisher) { $publisher = (Read-Host "  Publisher (CN=...)").Trim() }
                    if (-not $displayName) { $displayName = (Read-Host "  PublisherDisplayName").Trim() }
                }

                if (-not $idName -or -not $publisher -or -not $displayName) {
                    Write-Warning "Missing MSIX identity values; skipping MSIX packaging."
                    Record-Result $key "SKIPPED" "Missing Partner Center identity"
                    break
                }

                $ok = $true
                foreach ($arch in $arches) {
                    $exeRel = if ($arch -eq "arm64") { "target\aarch64-pc-windows-msvc\release\righttype.exe" } else { "target\release\righttype.exe" }
                    $exePath = Join-Path $root $exeRel
                    $needBuild = (-not (Test-Path $exePath))
                    if (-not $script:DryRun -and -not $needBuild) {
                        $needBuild = Confirm-Action "Rebuild release binary for $arch before packing MSIX?"
                    }
                    if ($needBuild) {
                        if ($arch -eq "arm64") {
                            $ok = Invoke-StepCmd "Build release binary ($arch)" {
                                cargo build --release --features winos --target aarch64-pc-windows-msvc
                            } "cargo build --release --features winos --target aarch64-pc-windows-msvc"
                        } else {
                            $ok = Invoke-StepCmd "Build release binary ($arch)" {
                                cargo build --release --features winos
                            } "cargo build --release --features winos"
                        }
                        if (-not $ok) { break }
                    }
                    $ok = Invoke-StepCmd "Build MSIX package ($arch)" {
                        pwsh -File (Join-Path $PSScriptRoot "msix.ps1") -IdentityName $idName -Publisher $publisher -PublisherDisplayName $displayName -Arch $arch
                    } "pwsh -File packaging\msix.ps1 -IdentityName `"$idName`" -Publisher `"$publisher`" -PublisherDisplayName `"$displayName`" -Arch $arch"
                    if (-not $ok) { break }
                }

                Open-ReleaseUrl "https://partner.microsoft.com/dashboard/windows/overview"
                Open-ReleaseUrl "https://apps.microsoft.com/detail/9p0xs6xqlmnc"

                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome ("arch: " + ($arches -join ", "))
                } else {
                    Record-Result $key "FAILED" "MSIX build failed"
                }
            }

            "verify" {
                Wait-ForGitHubRelease $Version
                $ok = Invoke-StepCmd "Verify package manifests" {
                    pwsh -File (Join-Path $PSScriptRoot "verify_packages.ps1") -Version $Version
                } "pwsh -File packaging\verify_packages.ps1 -Version $Version"
                if ($ok) {
                    $outcome = if ($script:DryRun) { "DRY-RUN" } else { "DONE" }
                    Record-Result $key $outcome "verify_packages.ps1 passed"
                } else {
                    Record-Result $key "FAILED" "verify_packages.ps1 failed"
                }
            }
        }
        Write-Host ""
    }
} finally {
    Pop-Location
}

Write-Host "$C_BOLD$C_CYAN==================== Release Summary (v$Version) ====================$C_RESET"
$hasFailure = $false
foreach ($r in $script:Results) {
    $color = switch ($r.Outcome) {
        "DONE"    { $C_GREEN }
        "DRY-RUN" { $C_YELLOW }
        "SKIPPED" { $C_GRAY }
        default   { $C_RED; $hasFailure = $true }
    }
    Write-Host ("  {0}[{1,-7}]{2} {3,-10} {4}" -f $color, $r.Outcome, $C_RESET, $r.Target, $r.Note)
}
Write-Host ""

if ($hasFailure) {
    exit 1
}
exit 0
