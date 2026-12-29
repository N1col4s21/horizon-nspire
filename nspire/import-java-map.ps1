# A Minecraft Java world (a map: Skyblock, parkour, a city...) made into a
# calculator save. Usage:
#   .\import-java-map.ps1 "C:\path\to\.minecraft\saves\My Map" [-Size 48]
# The result is out\import\<name>\ (level.dat.tns, chunks.tns, meshes.tns):
# copy that folder to the calculator into Horizon/hzr/saves/.
# -Size: the area kept around the player, in chunks a side (16 = 256 blocks);
# bigger maps take more of the calculator's storage (about 30 KB a chunk).
param(
    [Parameter(Mandatory = $true)][string]$World,
    [int]$Size = 48
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path (Join-Path $World "level.dat"))) {
    Write-Host "No level.dat in $World - pick the world's own folder (the one with level.dat in it)."
    exit 1
}
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$name = (Split-Path $World -Leaf) -replace '[^A-Za-z0-9_-]', '_'
$out = Join-Path $here "out\import\$name"
New-Item -ItemType Directory -Force $out | Out-Null
$wslWorld = (wsl wslpath -a "$World").Trim()
$wslOut = (wsl wslpath -a "$out").Trim()
$wslTool = (wsl wslpath -a (Join-Path $here "tools\dev\import.sh")).Trim()
Write-Host "Importing $World (area up to $Size x $Size chunks)..."
wsl bash "$wslTool" "$wslWorld" "$wslOut" $Size
if (-not (Test-Path (Join-Path $out "meshes.tns"))) {
    Write-Host "The import failed (see the lines above)."
    exit 1
}
Remove-Item -Recurse -Force (Join-Path $out "java-upgraded") -ErrorAction SilentlyContinue
Write-Host ""
Write-Host "Done: $out"
Write-Host "Copy the folder '$name' to the calculator into Horizon/hzr/saves/ (with TI Connect CE or TiLP)."
