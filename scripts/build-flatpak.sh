#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
    echo "Usage: $0 <amd64.deb> <output-directory>" >&2
    exit 2
fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
package=$(realpath -- "$1")
output="$2"
version=$(jq -er .version "$root/src-tauri/tauri.conf.json")
app_id=io.github.rsipka.ReacherCM
runtime_branch=51
bundle="ReacherCM_${version}_amd64.flatpak"
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo

if [[ $(dpkg-deb -f "$package" Package) != reacher-cm ||
      $(dpkg-deb -f "$package" Architecture) != amd64 ||
      $(dpkg-deb -f "$package" Version) != "$version" ]]; then
    echo "Expected the Reacher CM amd64 Debian package for $version." >&2
    exit 1
fi

staging=$(mktemp -d)
trap 'rm -rf -- "$staging"' EXIT
dpkg-deb --extract "$package" "$staging/deb"

# Tauri loads AppIndicator at startup. GNOME 51 supplies GTK and WebKitGTK
# but none of the tray libraries. Use checked Ubuntu 24.04 packages.
archive=https://archive.ubuntu.com/ubuntu
while read -r checksum path; do
    curl --fail --silent --show-error --location --retry 3 \
        "$archive/$path" --output "$staging/tray.deb"
    printf '%s  %s\n' "$checksum" "$staging/tray.deb" | sha256sum --check --status
    dpkg-deb --extract "$staging/tray.deb" "$staging/tray"
done <<'PACKAGES'
1d34a37a9782176d0845540a03da328301cfbffbd465b5a07f9fe025625a4075 pool/main/liba/libayatana-appindicator/libayatana-appindicator3-1_0.5.93-1build3_amd64.deb
2b2b7a68a1d1f2668bae0dc56b0fcc2e3b220f762d9aec3c2828f15779105c36 pool/main/a/ayatana-ido/libayatana-ido3-0.4-0_0.10.1-1build2_amd64.deb
b3d7ac6dc1808086709960891f8070f072a97e8de0dba973edbf168ba31b8820 pool/main/liba/libayatana-indicator/libayatana-indicator3-7_0.9.4-1build1_amd64.deb
50697e24febeeafc896ffecbb9dc811b0d576f0e14fa2c5ded37f25e007b0dfc pool/main/libd/libdbusmenu/libdbusmenu-glib4_18.10.20180917~bzr492+repack1-3.1ubuntu5_amd64.deb
be9211290e51d056a1ff2234f311efdb21cc3adf85cd28f0ca080aaad1de3fad pool/main/libd/libdbusmenu/libdbusmenu-gtk3-4_18.10.20180917~bzr492+repack1-3.1ubuntu5_amd64.deb
PACKAGES

build="$staging/build"
flatpak build-init --arch=x86_64 "$build" "$app_id" org.gnome.Sdk org.gnome.Platform "$runtime_branch"
files="$build/files"
share="$staging/deb/usr/share"

install -Dm755 "$staging/deb/usr/bin/reachercm" "$files/bin/reachercm"
install -Dm644 "$root/LICENSE" "$files/share/licenses/reachercm/LICENSE"
install -d "$files/lib"
cp -a "$staging"/tray/usr/lib/x86_64-linux-gnu/*.so.* "$files/lib/"
for copyright in "$staging"/tray/usr/share/doc/*/copyright; do
    install -Dm644 "$copyright" "$files/share/licenses/$(basename "$(dirname "$copyright")")/copyright"
done
install -Dm644 "$root/src-tauri/linux/flatpak-tray-sources.txt" "$files/share/licenses/flatpak-tray-sources.txt"

desktop="$files/share/applications/$app_id.desktop"
install -Dm644 "$share/applications/ReacherCM.desktop" "$desktop"
sed -i -e "s/^Icon=reachercm$/Icon=$app_id/" \
    -e 's/^Name=ReacherCM$/Name=Reacher CM/' \
    -e 's/^Categories=$/Categories=Network;RemoteAccess;/' "$desktop"

metainfo="$files/share/metainfo/$app_id.metainfo.xml"
install -Dm644 "$share/metainfo/com.reachercm.client.metainfo.xml" "$metainfo"
sed -i -e "s|<id>com.reachercm.client</id>|<id>$app_id</id>|" \
    -e "s|>ReacherCM.desktop<|>$app_id.desktop<|" "$metainfo"

for size in 32x32 128x128; do
    install -Dm644 "$share/icons/hicolor/$size/apps/reachercm.png" \
        "$files/share/icons/hicolor/$size/apps/$app_id.png"
done
install -Dm644 "$root/src-tauri/icons/128x128@2x.png" \
    "$files/share/icons/hicolor/256x256/apps/$app_id.png"

desktop-file-validate "$desktop"
appstreamcli validate --no-net "$metainfo"

flatpak build-finish --command=reachercm \
    --share=network --share=ipc \
    --socket=wayland --socket=fallback-x11 --device=dri \
    --socket=pulseaudio --socket=ssh-auth \
    --talk-name=org.freedesktop.secrets \
    --talk-name=org.kde.StatusNotifierWatcher "$build"
flatpak build-export "$staging/repo" "$build" stable
flatpak build-bundle --arch=x86_64 --runtime-repo="$flathub" \
    "$staging/repo" "$staging/$bundle" "$app_id" stable

mkdir -p -- "$output"
mv -- "$staging/$bundle" "$output/$bundle"
(cd "$output" && sha256sum "$bundle" > "$bundle.sha256")
