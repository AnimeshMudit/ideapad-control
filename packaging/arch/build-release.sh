#!/usr/bin/env bash
# Build a shareable, portable pacman package from a git ref. Installs nothing.
#
#   packaging/arch/build-release.sh [--ref <git-ref>] [--out <dir>]
#
# Defaults: --ref HEAD, --out ./dist. Needs: git, makepkg, cargo, bsdtar, zstd, gzip.
#
# Why not just `makepkg`? A plain makepkg on a distro that tunes for the host (CachyOS
# sets -march=native) makes a package that can crash with "illegal instruction" on other
# CPUs, embeds your home directory in the binaries through Rust build paths, and records
# every package installed on your machine in .BUILDINFO. This script avoids all three:
#   * generic x86-64 compiler flags
#   * --remap-path-prefix for $HOME and the build directory
#   * the package is repacked without .BUILDINFO (pacman does not need it)
# The PKGBUILD in this directory is the one for the AUR (it builds on the user's machine).
set -euo pipefail

ref=HEAD
out=dist
while [ $# -gt 0 ]; do
  case "$1" in
    --ref) ref="${2:?--ref needs a value}"; shift 2 ;;
    --out) out="${2:?--out needs a value}"; shift 2 ;;
    -h|--help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

for tool in git makepkg cargo bsdtar zstd gzip sha256sum; do
  command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done
[ "$(id -u)" -ne 0 ] || { echo "run as a normal user, not root (makepkg refuses root)" >&2; exit 1; }

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
commit=$(git -C "$repo" rev-parse --verify "$ref^{commit}")
mkdir -p "$out"; out=$(cd "$out" && pwd)

pkgname=$(sed -n "s/^pkgname=//p" "$here/PKGBUILD")
pkgver=$(sed -n "s/^pkgver=//p" "$here/PKGBUILD")
pkgrel=$(sed -n "s/^pkgrel=//p" "$here/PKGBUILD")
file="$pkgname-$pkgver-$pkgrel-x86_64.pkg.tar.zst"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo "==> building $file from ${commit:0:7} ($ref)"

# Source tarball of exactly the committed files (uncommitted changes are not included).
git -C "$repo" archive --format=tar.gz --prefix="$pkgname-$pkgver/" -o "$work/$pkgname-$pkgver.tar.gz" "$commit"
sum=$(sha256sum "$work/$pkgname-$pkgver.tar.gz" | cut -d' ' -f1)
cp "$here/$pkgname.install" "$work/"

# Temporary PKGBUILD: local source + its checksum + portable, path-clean compiler flags.
cat > "$work/flags.txt" <<'EOF'
  export RUSTFLAGS="-C opt-level=3 -C target-cpu=x86-64 --remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$srcdir=/build --remap-path-prefix=$HOME=/home/user"
  export CFLAGS="-O2 -pipe -fno-plt -fexceptions"
  export CXXFLAGS="$CFLAGS"
EOF
sed -e "s|^source=.*|source=(\"\$pkgname-\$pkgver.tar.gz\")|" \
    -e "s|^sha256sums=.*|sha256sums=('$sum')|" \
    -e '/^  cd "\$pkgname-\$pkgver"$/r '"$work/flags.txt" \
    "$here/PKGBUILD" > "$work/PKGBUILD"
grep -q 'target-cpu=x86-64' "$work/PKGBUILD" || { echo "failed to inject build flags" >&2; exit 1; }

( cd "$work" && makepkg -f --noconfirm --nocolor >"$work/makepkg.log" 2>&1 ) || {
  echo "makepkg failed; last lines:" >&2; tail -25 "$work/makepkg.log" >&2; exit 1; }

# Repack without .BUILDINFO and rebuild .MTREE the way makepkg does.
x="$work/unpacked"; mkdir "$x"
bsdtar -xf "$work/$file" -C "$x"
rm -f "$x/.BUILDINFO" "$x/.MTREE"
( cd "$x"
  LC_ALL=C find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort | tr '\n' '\0' \
    | LANG=C bsdtar -cf - --format=mtree --uid 0 --gid 0 --numeric-owner \
        --options='!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link' --null --files-from - \
    | gzip -c -f -n > .MTREE
  LC_ALL=C find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort | tr '\n' '\0' \
    | LANG=C bsdtar --no-fflags --uid 0 --gid 0 --numeric-owner -cnf - --null --files-from - | zstd -c -z -q -T0 - > "$out/$file" )

# Files must belong to root: the unpack above ran as you, and a package that records your uid
# would let you overwrite what the root daemon executes. (Releases up to 0.1.9-1 had this flaw.)
if bsdtar -tvf "$out/$file" | awk '$3 != "root" && $3 != "0" || $4 != "root" && $4 != "0"' | grep -q .; then
  echo "refusing: the package has files not owned by root" >&2
  rm -f "$out/$file"; exit 1
fi

# Refuse to hand out a package that still carries the builder's identity.
user=$(id -un)
leak=$(for f in "$x"/usr/bin/*; do strings -a "$f"; done | grep -cF -e "/home/$user" -e "$work" || true)
if [ "$leak" -ne 0 ]; then
  echo "refusing: $leak build-machine path(s) found inside the binaries" >&2
  rm -f "$out/$file"; exit 1
fi

( cd "$out" && sha256sum "$file" > "$file.sha256" )
echo "==> done"
ls -l "$out/$file" "$out/$file.sha256"
cat "$out/$file.sha256"
