param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [Parameter(Mandatory = $true)]
    [string]$Out
)

$ErrorActionPreference = "Stop"

$repo = $env:GH_REPO
$cleanVersion = $Version.TrimStart("v")
$isPrerelease = $cleanVersion.Contains("-")

# Changelog section for this version (written by Knope from .changeset/).
$lines = Get-Content "CHANGELOG.md" -Encoding utf8 -ErrorAction SilentlyContinue
$capturing = $false
$section = @()
foreach ($line in $lines) {
    if ($line -match '^##\s+(.+)$') {
        $heading = $Matches[1].Trim()
        if ($capturing) { break }
        if ($heading -eq $cleanVersion -or $heading.StartsWith("$cleanVersion ")) {
            $capturing = $true
            continue
        }
    } elseif ($capturing) {
        $section += $line
    }
}

# Previous release tag: the newest v* tag before this one. Stable releases skip
# prereleases, so v0.3.1 compares against v0.3.0, not v0.3.1-rc.0.
$prev = git tag --list "v*" --sort=-v:refname |
    Where-Object { $_ -ne $Version } |
    Where-Object { $isPrerelease -or -not $_.TrimStart("v").Contains("-") } |
    Where-Object {
        git merge-base --is-ancestor $_ $Version 2>$null
        $LASTEXITCODE -eq 0
    } |
    Select-Object -First 1

# Pull requests merged since the previous tag, from "(#123)" in commit subjects.
$prs = @()
if ($prev) {
    $numbers = git log --format=%s "$prev..$Version" |
        ForEach-Object { [regex]::Matches($_, '\(#(\d+)\)') | ForEach-Object { [int]$_.Groups[1].Value } } |
        Sort-Object -Unique
    foreach ($n in $numbers) {
        $json = gh pr view $n --repo $repo --json number,title,author,url 2>$null
        if ($LASTEXITCODE -ne 0 -or -not $json) { continue }
        $prs += ($json | ConvertFrom-Json)
    }
}

$owner = $repo.Split("/")[0]

$isBot = { param($a) $a.is_bot -or $a.login -match '\[bot\]$' -or $a.login -like 'app/*' }
$humanPrs = $prs | Where-Object { -not (& $isBot $_.author) }
# Everyone except the repo owner gets thanked; mentioning them also makes GitHub
# show the Contributors avatars under the release.
$thanked = $humanPrs | ForEach-Object { $_.author.login } |
    Where-Object { $_ -ne $owner } | Sort-Object -Unique

$base = "zerorgb-$cleanVersion-windows-x64"
$linux = "zerorgb-$cleanVersion-linux-x64"
$dl = "https://github.com/$repo/releases/download/$Version"

$notes = @()
$notes += "## Download"
$notes += ""
$notes += "| Windows | What it is |"
$notes += "| --- | --- |"
$notes += "| [``$base-setup.exe``]($dl/$base-setup.exe) | Installer. Installed copies update themselves from Settings. |"
$notes += "| [``$base-portable.zip``]($dl/$base-portable.zip) | ``zerorgb-app.exe`` (GUI) + ``zerorgb.exe`` (CLI). Unzip anywhere and run. |"
$notes += "| [``$base-cli.zip``]($dl/$base-cli.zip) | ``zerorgb.exe`` only, for scripts and headless control. |"
$notes += ""
$notes += "| Linux | What it is |"
$notes += "| --- | --- |"
$notes += "| [``$linux.deb``]($dl/$linux.deb) | Debian 12+, Ubuntu 22.04+ and relatives. Installs the udev rules; updates itself from Settings. |"
$notes += "| [``$linux.rpm``]($dl/$linux.rpm) | Fedora 37+. Installs the udev rules; updates itself from Settings. |"
$notes += "| [``$linux.AppImage``]($dl/$linux.AppImage) | Runs on other distributions. Needs the udev rules once, see [docs/linux.md](https://github.com/$repo/blob/$Version/docs/linux.md). |"
$notes += "| [``$linux-cli.tar.gz``]($dl/$linux-cli.tar.gz) | ``zerorgb`` only, for scripts and headless control. |"
$notes += ""
$notes += "No plugins are bundled: the app recommends them from the plugin store (Plugins → Store) for the devices it finds. ``zerorgb-html-renderer-*`` is fetched by the app when an HTML widget needs it; you don't need to download it. Checksums are in ``SHA256SUMS``."
$notes += ""
$notes += "> [!NOTE]"
$notes += "> On Windows, USB, HID and GPU devices need no driver and no administrator rights. RAM RGB, the CPU temperature and motherboard fan speeds need [PawnIO](https://pawnio.eu/) and administrator rights; see [docs/pawnio-and-ram.md](https://github.com/$repo/blob/$Version/docs/pawnio-and-ram.md)."
$notes += ""
$notes += "## What's changed"
$notes += ""
if ($section.Count -gt 0) {
    # Knope writes each entry with its PR, commit and author (knope.toml change_templates).
    $notes += ($section -join "`n").Trim()
} else {
    $notes += "Release $Version."
}

if ($thanked.Count -gt 0) {
    $notes += ""
    $notes += "Thanks to " + (($thanked | ForEach-Object { "@$_" }) -join ", ") + "!"
}

if ($prev) {
    $notes += ""
    $notes += "**Full Changelog**: https://github.com/$repo/compare/$prev...$Version"
}

($notes -join "`n") | Out-File -FilePath $Out -Encoding utf8
# The PR lookups above may leave a non-zero $LASTEXITCODE (a PR that is gone, no token);
# the GitHub pwsh step would turn that into a failed step. The notes are written, so succeed.
exit 0
