#!/usr/bin/env bash
set -euo pipefail

usage() {
    echo 'Usage: bash packaging/build.sh arch|deb|rpm [--debug | --bin-dir DIR] [--output DIR] [--revision N]' >&2
    exit 2
}
[[ $# -ge 1 ]] || usage
format=$1
shift
case "$format" in arch|deb|rpm) ;; *) usage ;; esac
root=$(cd "$(dirname "$0")/.." && pwd)
bin_dir="$root/target/release"
output="$root/target/packages"
revision=1
while (($#)); do
    case "$1" in
        --debug) bin_dir="$root/target/debug"; shift ;;
        --bin-dir) (($# >= 2)) || usage; bin_dir=$2; shift 2 ;;
        --output) (($# >= 2)) || usage; output=$2; shift 2 ;;
        --revision) (($# >= 2)) || usage; revision=$2; shift 2 ;;
        *) usage ;;
    esac
done
[[ "$revision" =~ ^[1-9][0-9]*$ ]] || usage
version=$(awk -F '"' '/^version = "/ { print $2; exit }' "$root/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Unsupported Cargo version' >&2; exit 1; }
bin_dir=$(cd "$bin_dir" && pwd)
mkdir -p "$output"
output=$(cd "$output" && pwd)
for binary in aurora aurorad aurora-glass; do
    [[ -f "$bin_dir/$binary" && -x "$bin_dir/$binary" ]] || { echo "Missing executable: $binary" >&2; exit 1; }
done
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
stage="$tmp/stage"
mkdir -p "$stage/core/usr/bin" "$stage/core/usr/lib/systemd/user" \
    "$stage/gui/usr/bin" "$stage/gui/usr/share/applications" \
    "$stage/gui/usr/share/icons/hicolor/scalable/apps"
install -m 755 "$bin_dir/aurora" "$bin_dir/aurorad" "$stage/core/usr/bin/"
install -m 755 "$bin_dir/aurora-glass" "$stage/gui/usr/bin/"
install -Dm644 "$root/packaging/assets/aurora-tracking.desktop" "$stage/core/etc/xdg/autostart/aurora-tracking.desktop"
install -m 644 "$root/packaging/assets/aurorad.service" "$stage/core/usr/lib/systemd/user/"
install -m 644 "$root/packaging/assets/io.github.chikobara.Aurora.Desktop.desktop" "$stage/gui/usr/share/applications/"
install -m 644 "$root/packaging/assets/io.github.chikobara.Aurora.Desktop.svg" "$stage/gui/usr/share/icons/hicolor/scalable/apps/"

case "$format" in
    arch)
        [[ -f "$bin_dir/aurora-pacman-helper" && -x "$bin_dir/aurora-pacman-helper" ]] || {
            echo 'Missing executable: aurora-pacman-helper' >&2; exit 1;
        }
        install -D -m 755 "$bin_dir/aurora-pacman-helper" "$stage/core/usr/lib/aurora/aurora-pacman-helper"
        # makepkg deliberately refuses root. Run this branch as a regular user.
        (( EUID != 0 )) || { echo 'Run Arch packaging as a non-root user' >&2; exit 1; }
        arch=$(uname -m)
        mkdir "$tmp/arch"
        cp "$root/packaging/arch/PKGBUILD" "$tmp/arch/"
        (
            cd "$tmp/arch"
            export AURORA_VERSION="$version" AURORA_REVISION="$revision" AURORA_ARCH="$arch" AURORA_STAGE="$stage"
            makepkg --nodeps --noconfirm
        )
        cp "$tmp/arch/"*.pkg.tar.* "$output/"
        ;;
    deb)
        arch=$(dpkg --print-architecture)
        # dpkg-shlibdeps resolves dependencies against the target distribution.
        mkdir -p "$tmp/debian"
        cat > "$tmp/debian/control" <<'CONTROL'
Source: aurora-maintenance
Section: utils
Priority: optional
Maintainer: Aurora Packaging <packaging@localhost>
Standards-Version: 4.7.0

Package: aurora-maintenance-core
Architecture: any
Description: Aurora command-line tools
CONTROL
        for part in core gui; do
            dir="$stage/$part"
            if [[ "$part" == core ]]; then
                depends=$(cd "$tmp" && dpkg-shlibdeps -O -e"$dir/usr/bin/aurora" -e"$dir/usr/bin/aurorad" | sed -n 's/^shlibs:Depends=//p')
                desc='Aurora command-line tools and user service'
            else
                depends=$(cd "$tmp" && dpkg-shlibdeps -O -e"$dir/usr/bin/aurora-glass" | sed -n 's/^shlibs:Depends=//p')
                [[ -n "$depends" ]] || { echo 'Could not resolve GUI shared libraries' >&2; exit 1; }
                depends="aurora-maintenance-core (= $version-$revision), libvulkan1, libxkbcommon0, libwayland-client0, libx11-6, libxcursor1, libxi6, libxrandr2, $depends"
                desc='Aurora Glass desktop application'
            fi
            [[ -n "$depends" ]] || { echo 'Could not resolve shared libraries' >&2; exit 1; }
            mkdir -p "$dir/DEBIAN"
            cat > "$dir/DEBIAN/control" <<CONTROL
Package: aurora-maintenance-$part
Version: $version-$revision
Architecture: $arch
Section: utils
Priority: optional
Maintainer: Aurora Packaging <packaging@localhost>
Depends: $depends
Description: $desc
CONTROL
            dpkg-deb --build --root-owner-group "$dir" "$output/aurora-maintenance-${part}_${version}-${revision}_${arch}.deb"
        done
        ;;
    rpm)
        arch=$(rpm --eval '%{_arch}')
        mkdir -p "$tmp/rpm/"{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
        rpmbuild -bb "$root/packaging/fedora/aurora.spec" \
            --define "_topdir $tmp/rpm" --define "_aurora_stage $stage" \
            --define "_aurora_version $version" --define "_aurora_revision $revision" \
            --define "_aurora_arch $arch"
        find "$tmp/rpm/RPMS" -name '*.rpm' -exec cp {} "$output/" \;
        ;;
esac
echo "Packages written to $output"
