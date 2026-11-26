#!/bin/bash
# Builds "Tabby Pro.app" (a menu bar item to start and stop the Tabby Pro screen) and puts it in /Applications (your user account is an administrator, so no password is needed).
set -e
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(dirname "$here")"
nodebin="$(realpath "$(command -v node)")"
app="/Applications/Tabby Pro.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
swiftc -O "$here/TabbyPro.swift" -o "$app/Contents/MacOS/TabbyPro"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>local.tabbypro.menu</string>
  <key>CFBundleName</key><string>Tabby Pro</string>
  <key>CFBundleExecutable</key><string>TabbyPro</string>
  <key>CFBundleIconFile</key><string>TabbyPro</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSCalendarsUsageDescription</key><string>Tabby Pro shows your next meeting from your work calendar.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>Tabby Pro shows your next meeting from your work calendar.</string>
  <key>TabbyProDir</key><string>$repo</string>
  <key>TabbyProNode</key><string>$nodebin</string>
</dict></plist>
PLIST
mkdir -p "$app/Contents/Resources"
cp "$repo"/assets/runner/cat_*.png "$app/Contents/Resources/"
# The app icon (made by menubar/make-icon.cjs); Finder, Raycast and the Dock show it.
cp "$here/TabbyPro.icns" "$app/Contents/Resources/TabbyPro.icns"
# A fixed signing identity, so macOS remembers the permissions you grant (Calendar, login item) across rebuilds. An ad hoc
# signature changes with every build, and macOS then asks again each time. The certificate is a self-signed one in the login
# keychain; its name is internal and stays "DeskCat Local" so that no new certificate has to be made.
CERT="DeskCat Local"
if security find-identity -p codesigning | grep -q "$CERT"; then
  codesign --force --sign "$CERT" --identifier local.tabbypro.menu "$app"
else
  echo "No $CERT certificate: signing ad hoc, so macOS will ask for permissions again after each build."
  codesign --force --sign - "$app" >/dev/null 2>&1 || true
fi
echo "Built $app"
