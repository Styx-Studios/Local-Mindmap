# Font setup for local packaging; dot-sourced by package.ps1.
function Initialize-CraftFonts([string] $WorkspaceRoot) {
  $fontDir = $env:CRAFT_FONTS_DIR
  if (-not $fontDir) {
    # This fork vendors craft-fonts at assets/craft-fonts (the CI and release builds pass it as
    # CRAFT_FONTS_DIR); a sibling ../craft-fonts checkout still wins when it is the only one.
    $vendored = Join-Path $WorkspaceRoot 'assets/craft-fonts'
    if (Test-Path -LiteralPath (Join-Path $vendored 'fonts/manifest.txt') -PathType Leaf) { $fontDir = $vendored }
    else { $fontDir = Join-Path $WorkspaceRoot '../craft-fonts' }
  }
  if (-not [IO.Path]::IsPathRooted($fontDir)) { $fontDir = Join-Path $WorkspaceRoot $fontDir }

  # Nothing is downloaded: a missing folder is an error.
  $manifest = Join-Path $fontDir 'fonts/manifest.txt'
  if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) {
    throw "craft-fonts not found: $manifest is missing. The fonts are mirrored from local-libs into assets/craft-fonts (run sync.ps1 -Asset craft-fonts there); or set CRAFT_FONTS_DIR to a complete craft-fonts folder."
  }
  $env:CRAFT_FONTS_DIR = (Resolve-Path -LiteralPath $fontDir).Path
  $env:CRAFT_FONTS_REQUIRED = '1'
  Write-Output "==> embedding fonts from $env:CRAFT_FONTS_DIR"
}
