# shellcheck shell=bash
# Font setup for local packaging; sourced after packaging/env.sh.
#
# The app embeds a craft-fonts checkout as its CJK/Arabic/Hebrew/Devanagari faces (see
# `apps/localmindmap/src/fonts.rs`). Releases must build with it: `CRAFT_FONTS_REQUIRED=1` below makes
# a missing face a build error instead of a release whose Japanese menus are boxes.
prepare_fonts() {
  # This repository vendors craft-fonts at assets/craft-fonts (the CI and release builds pass it
  # as CRAFT_FONTS_DIR); a sibling ../craft-fonts checkout still wins when it is the only one, and
  # nothing is downloaded: a missing folder is an error.
  local vendored="$ROOT/assets/craft-fonts"
  local font_dir="${CRAFT_FONTS_DIR:-}"
  if [[ -z "$font_dir" ]]; then
    if [[ -f "$vendored/fonts/manifest.txt" ]]; then font_dir="$vendored"; else font_dir="$ROOT/../craft-fonts"; fi
  fi
  # Relative overrides are documented relative to the workspace, regardless of the caller's cwd.
  case "$font_dir" in
    /*) ;;
    *) font_dir="$ROOT/$font_dir" ;;
  esac

  if [[ ! -f "$font_dir/fonts/manifest.txt" ]]; then
    echo "error: craft-fonts not found: $font_dir/fonts/manifest.txt is missing." >&2
    echo "       The fonts are mirrored from local-libs into assets/craft-fonts (run sync.ps1 -Asset craft-fonts there);" >&2
    echo "       or set CRAFT_FONTS_DIR to a complete craft-fonts folder." >&2
    return 1
  fi
  CRAFT_FONTS_DIR="$(cd "$font_dir" && pwd)" || return 1
  export CRAFT_FONTS_DIR
  # Fail the build if the required faces are missing, rather than ship empty glyph boxes.
  export CRAFT_FONTS_REQUIRED=1
  echo "==> embedding fonts from $CRAFT_FONTS_DIR"
}
