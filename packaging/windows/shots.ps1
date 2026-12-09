# The Microsoft Store screenshots, as recipes rather than as prose.
#
# `take-shots.ps1` beside this takes a set given the recipes for it, and
# `screenshot.ps1` under that is the driver and knows nothing about Tommy
# Flyleaf. Both are the same in every repository with a window to photograph. This file is the part that is this product's - which
# file, which shot, and what has to happen in the window before the shutter.
#
# Everything a person would change to retake the set lives at the top, and
# running it by hand on the Windows machine is the same command
# `shots-winstore` runs:
#
#     powershell -ExecutionPolicy Bypass -File packaging\windows\shots.ps1
#
# The file is opened through the shell, so what appears is whatever is
# registered for `.toml` on this machine. `install.ps1 -Default` is what makes
# that this application; without it the shell opens whichever editor claimed the
# extension, and the frame is a photograph of that.
#
# Author: David M. Anderson
# Built with AI assistance (Claude, Anthropic)

[CmdletBinding()]
param(
    # One plain capture, and nothing else. This is how a coordinate gets
    # measured when a recipe below grows one.
    [switch] $Reference,
    [string] $OutDir,
    # Which language's set to take. The listing is in two, and a German listing
    # showing an English window is a German listing of somebody else's
    # application. It is also the subdirectory the set lands in: `Take-Shots`
    # turns it into `en-US` or `de-DE`, and the Store files a frame by the
    # locale in its path.
    [ValidateSet('en', 'de')]
    [string] $Lang = 'en'
)

$ErrorActionPreference = 'Stop'

. "$PSScriptRoot\take-shots.ps1"

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

# --- the configuration ------------------------------------------------------

# 1366x768 is the Microsoft Store's minimum for a desktop screenshot, and a
# window this size looks like a window rather than like an advertisement.
$WIDTH = 1366
$HEIGHT = 768

# The file the marketing page and the demo show, so the listing shows it too.
# One per language: the document is most of what this frame shows, so a German
# listing opening the English sample would be mostly English pixels whatever
# language the window chrome is in. `packaging/macos/shots.sh` chooses between
# the same two.
$FILE = if ($Lang -eq 'de') {
    Join-Path $root 'packaging\sample.de.toml'
} else {
    Join-Path $root 'packaging\sample.toml'
}

# Opened under the name a person would have given it rather than under the
# repository's. The frame shows the file name, and `sample.toml` in a store
# listing says the picture is of a test fixture. The macOS set stages for this
# reason through `take-shots.sh`'s `staged_name`; the Windows driver has no
# equivalent, so the copy happens here.
$STAGED_NAME = if ($Lang -eq 'de') { 'auftragszettel.toml' } else { 'job-ticket.toml' }
$STAGED = Join-Path ([System.IO.Path]::GetTempPath()) $STAGED_NAME
Copy-Item -Force $FILE $STAGED

# What the recipes type, per language: a new title, and a new comment beside it.
# ASCII only, because Windows PowerShell reads this file as Windows-1252 and a
# dash outside ASCII is typed into the window as three wrong characters.
$TYPED = if ($Lang -eq 'de') { 'Auftragszettel: Neubindung' } else { 'Job ticket: rebind' }
$COMMENT = if ($Lang -eq 'de') { 'wird oben auf dem Zettel gedruckt' } else { 'printed at the head of the ticket' }

# The controls, read off a 1366x768 frame of the window at rest. Both sample
# files put the same keys in the same rows, so one set of points serves both
# languages.
$TITLE_VALUE = '360,159'
$TITLE_COMMENT = '660,159'
$KIND_PICKER = '275,399'

# The process the window belongs to, which the driver stops first so the frame
# holds this run's window and not a previous one's.
$PROCESS = 'flyleaf'

# Where the shots land. Not committed: a screenshot is a photograph of a build,
# and it is retaken when the interface changes.
if (-not $OutDir) { $OutDir = Join-Path $root 'dist\store' }

# --- the desktop's theme ----------------------------------------------------

# The application follows the system theme, which it reads at startup and no
# click reaches, so it is set before each launch and read back: a theme that
# did not take gives a frame identical to its pair.
$PERSONALIZE = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'

function Set-Theme([string] $which) {
    $light = if ($which -eq 'light') { 1 } else { 0 }
    New-Item -Path $PERSONALIZE -Force | Out-Null
    Set-ItemProperty -Path $PERSONALIZE -Name AppsUseLightTheme -Value $light -Type DWord
    $got = (Get-ItemProperty -Path $PERSONALIZE -Name AppsUseLightTheme).AppsUseLightTheme
    if ($got -ne $light) {
        Write-Error "shots.ps1: asked for the $which theme and the registry reads $got"
    }
    Write-Host "  desktop set to $which"
}

# --- the shots --------------------------------------------------------------

# An edit under way in every frame, because a window at rest reads as a viewer
# and the listing sells an editor. Light leads, since a fresh Windows runs apps
# light and the product page shows the first picture largest.
function Get-Shots {
    $editValue = @("click $TITLE_VALUE", 'key ctrl+a', "type $TYPED")
    $editComment = @("click $TITLE_COMMENT", 'key ctrl+a', "type $COMMENT", 'key return')
    $pickKind = @("click $KIND_PICKER")

    Shot '01-editing-a-value' $editValue -Before { Set-Theme 'light' }
    Shot '02-editing-a-comment' $editComment -Before { Set-Theme 'light' }
    Shot '03-the-kind-picker' $pickKind -Before { Set-Theme 'light' }
    Shot '04-editing-a-value-dark' $editValue -Before { Set-Theme 'dark' }
    Shot '05-editing-a-comment-dark' $editComment -Before { Set-Theme 'dark' }
    Shot '06-the-kind-picker-dark' $pickKind -Before { Set-Theme 'dark' }
}

Take-Shots -Launch @('shell', $STAGED) -Process $PROCESS `
    -Width $WIDTH -Height $HEIGHT -OutDir $OutDir -Lang $Lang -Reference:$Reference
