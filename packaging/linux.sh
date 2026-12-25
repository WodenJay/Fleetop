# Sourced by package.sh on Ubuntu 24.04 with squashfs-tools and desktop-file-utils.
[[ $(uname -m) == "$arch" ]]
case "$arch" in
    aarch64) sha=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
    x86_64)  sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
esac
curl --fail --location --retry 3 --output "$work/runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch"
printf '%s  %s\n' "$sha" "$work/runtime" | sha256sum --check
# ELF e_machine must match the pinned native runtime.
cmp -i 18 -n 2 "$work/runtime" "$binary"
cmp -i 18 -n 2 "$work/runtime" "$cli"

# tray-icon's ksni backend uses the desktop's D-Bus StatusNotifier host.
# It links no GTK or AppIndicator libraries into the AppImage.
app=$work/AppDir
install -Dm755 "$cli" "$app/usr/bin/fleetop"
install -Dm755 "$binary" "$app/usr/bin/fleetop-gui"
install -Dm644 "$assets/icon.png" "$app/usr/share/icons/hicolor/512x512/apps/fleetop.png"
install -Dm644 packaging/fleetop.desktop "$app/usr/share/applications/fleetop.desktop"
install -m755 packaging/AppRun "$app/AppRun"
ln -s usr/share/applications/fleetop.desktop "$app/fleetop.desktop"
ln -s usr/share/icons/hicolor/512x512/apps/fleetop.png "$app/fleetop.png"
ln -s fleetop.png "$app/.DirIcon"

# Type 2 AppImage: static runtime followed immediately by a SquashFS filesystem.
image=$output.AppImage
mksquashfs "$app" "$work/root.squashfs" -noappend -all-root -comp zstd -no-progress
cat "$work/runtime" "$work/root.squashfs" > "$image"
chmod +x "$image"
(cd "$work" && "$image" --appimage-extract)
root=$work/squashfs-root
[[ -x $root/AppRun && -x $root/usr/bin/fleetop ]]
cmp "$cli" "$root/usr/bin/fleetop"
cmp "$binary" "$root/usr/bin/fleetop-gui"
cmp packaging/AppRun "$root/AppRun"
[[ $(APPDIR="$root" ARGV0=Fleetop.AppImage "$root/AppRun" --version) == "fleetop-gui $version" ]]
ln -s "$image" "$work/fleetop"
[[ $("$work/fleetop" --appimage-extract-and-run --version) == "fleetop $version" ]]
cmp "$assets/icon.png" "$root/.DirIcon"
cmp packaging/fleetop.desktop "$root/fleetop.desktop"
desktop-file-validate "$root/fleetop.desktop"
ldd "$root/usr/bin/fleetop-gui" "$root/usr/bin/fleetop" | tee "$work/dependencies"
if grep -q 'not found' "$work/dependencies"; then exit 1; fi
