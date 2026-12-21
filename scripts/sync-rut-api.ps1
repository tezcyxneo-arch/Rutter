param(
    [string]$Source = (Join-Path $PSScriptRoot "../rut/src/lib.rs"),
    [switch]$Check
)

$ErrorActionPreference = "Stop"
$destination = Join-Path $PSScriptRoot "../src/rut_api.rs"
$sourceText = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $Source).Path)
$destinationPath = (Resolve-Path -LiteralPath $destination).Path
if ($Check) {
    $destinationText = [System.IO.File]::ReadAllText($destinationPath)
    if ($sourceText.Replace("`r`n", "`n") -ne $destinationText.Replace("`r`n", "`n")) {
        throw "The rut API snapshot is out of date."
    }
} else {
    [System.IO.File]::WriteAllText($destinationPath, $sourceText, [System.Text.UTF8Encoding]::new($false))
}
