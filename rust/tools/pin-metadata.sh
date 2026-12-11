#!/bin/sh
# RUSTC_WRAPPER for profiles that cross targets (ios-pgo.sh): cargo's
# -C metadata hashes the target triple in, and rustc derives every symbol
# name from it, so a profile recorded on the Mac would name no function of
# the iOS build. For a crate built for a --target this pins it to the
# crate's name, the same on every target; extra-filename still keeps the
# files apart. Not for builds that link two versions of one crate.
rustc=$1
shift
case " $* " in
  *" --target "*) ;;
  *) exec "$rustc" "$@" ;;
esac
name=""
prev=""
for a in "$@"; do
  [ "$prev" = "--crate-name" ] && name=$a
  prev=$a
done
prev=""
for a in "$@"; do
  shift
  case "$a" in
    metadata=*) [ "$prev" = "-C" ] && a="metadata=pinned-$name" ;;
    -Cmetadata=*) a="-Cmetadata=pinned-$name" ;;
  esac
  set -- "$@" "$a"
  prev=$a
done
exec "$rustc" "$@"
