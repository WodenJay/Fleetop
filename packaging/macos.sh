# Sourced by package.sh. Both archives must contain the same signed bundle.
if [[ $arch == aarch64 ]]; then arch=arm64; fi
[[ $(uname -m) == "$arch" ]]
lipo "$binary" -verify_arch "$arch"
lipo "$cli" -verify_arch "$arch"

stage=$work/volume
app=$stage/Fleetop.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m755 "$binary" "$app/Contents/MacOS/fleetop-gui"
install -m755 "$cli" "$app/Contents/MacOS/fleetop"
codesign --force --sign - --timestamp=none "$app/Contents/MacOS/fleetop"
cp "$assets/icon.icns" "$app/Contents/Resources/icon.icns"
plist=$app/Contents/Info.plist
plutil -create xml1 "$plist"
plutil -insert CFBundlePackageType -string APPL "$plist"
plutil -insert CFBundleIdentifier -string io.github.WodenJay.Fleetop "$plist"
plutil -insert CFBundleName -string Fleetop "$plist"
plutil -insert CFBundleExecutable -string fleetop-gui "$plist"
plutil -insert CFBundleIconFile -string icon.icns "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
plutil -insert NSHighResolutionCapable -bool true "$plist"
codesign --force --sign - --timestamp=none "$app"

verify_bundle() {
    local contents=$1/Fleetop.app/Contents
    codesign --verify --strict --verbose "$1/Fleetop.app"
    [[ -x $contents/MacOS/fleetop-gui && -x $contents/MacOS/fleetop ]]
    codesign --verify --strict "$contents/MacOS/fleetop"
    cmp "$app/Contents/MacOS/fleetop" "$contents/MacOS/fleetop"
    cmp "$app/Contents/MacOS/fleetop-gui" "$contents/MacOS/fleetop-gui"
    cmp "$plist" "$contents/Info.plist"
    cmp "$assets/icon.icns" "$contents/Resources/icon.icns"
}

ditto -c -k --keepParent "$app" "$output.zip"
ditto -x -k "$output.zip" "$work/update"
verify_bundle "$work/update"

ln -s /Applications "$stage/Applications"
hdiutil create -srcfolder "$stage" -volname Fleetop -format UDZO "$output.dmg"
hdiutil verify "$output.dmg"
(
    hdiutil attach -readonly -nobrowse -mountpoint "$work/mounted" "$output.dmg"
    trap 'hdiutil detach "$work/mounted"' EXIT
    [[ $(readlink "$work/mounted/Applications") == /Applications ]]
    verify_bundle "$work/mounted"
)
