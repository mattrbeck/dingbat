# Shared by tools/gba_hle_bios.sh and tools/nds_hle_bios.sh (sourced, with
# $src, $out and $tmp set): the SHA-1 an image names, rustfmt, and --check.

sha1() { python3 -c 'import hashlib,sys; print(hashlib.sha1(open(sys.argv[1],"rb").read()).hexdigest())' "$1"; }

# --check without binutils: the image must name the .s's SHA-1. Returns 0
# when that was the whole check (the caller exits), 1 to go on and assemble.
hle_bios_sha_only() {
  check=0
  [ "${1:-}" = --check ] && check=1
  [ "$check" = 1 ] || return 1
  command -v arm-none-eabi-as >/dev/null && return 1
  if grep -q "^//! hle_bios.s SHA-1 $(sha1 "$src")$" "$out"; then
    echo "$out names $src's SHA-1 (no arm-none-eabi-as here: not assembled)"
    return 0
  fi
  echo "$out was not generated from this $src: run $0" >&2
  exit 1
}

# rustfmt the generated $tmp/image.rs; then write it, or with --check
# compare it.
hle_bios_finish() {
  rustfmt --edition 2024 --config-path rust/rustfmt.toml "$tmp/image.rs"
  if [ "$check" = 1 ]; then
    if cmp -s "$tmp/image.rs" "$out"; then
      echo "$out is $src assembled"
    else
      diff "$out" "$tmp/image.rs" | head -20 >&2
      echo "$out is not $src assembled: run $0" >&2
      exit 1
    fi
  else
    cp "$tmp/image.rs" "$out"
    echo "wrote $out"
  fi
}
