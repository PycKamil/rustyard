#!/usr/bin/env bash
# Package Rustyard as a universal macOS app bundle.
#
#   scripts/macos-app.sh <version> <aarch64 binary> <x86_64 binary> <out dir>
#
# Writes <out dir>/Rustyard-<version>-macos-universal.zip (Rustyard.app) and
# its .sha256 file.
#
# Signing, from the environment:
#   MACOS_SIGN_IDENTITY  A Developer ID Application identity (its name or SHA-1
#                        hash) in the keychain. Unset: the bundle is ad-hoc
#                        signed and not notarized.
#   MACOS_KEYCHAIN       Optional: look for the identity only in this keychain.
# Notarization, only with MACOS_SIGN_IDENTITY, from one of:
#   NOTARY_PROFILE       A profile saved with `xcrun notarytool store-credentials`.
#   NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID
#                        An App Store Connect API key (.p8 file, key ID, issuer ID).
#   Neither: the bundle is signed but not notarized.
set -euo pipefail

version=${1:?version, for example v0.3.1}
arm=${2:?aarch64-apple-darwin binary}
intel=${3:?x86_64-apple-darwin binary}
out=${4:?output directory}

root=$(cd "$(dirname "$0")/.." && pwd)
plain=${version#v}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app=$work/Rustyard.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# One binary for both architectures.
lipo -create -output "$app/Contents/MacOS/rustyard" "$arm" "$intel"

# Icon: the logo is 256 px, so larger slots reuse the largest image.
iconset=$work/Rustyard.iconset
mkdir "$iconset"
logo=$root/crates/rustyard/assets/logo-256.png
for size in 16 32 128 256; do
  sips -z "$size" "$size" "$logo" --out "$iconset/icon_${size}x${size}.png" > /dev/null
  double=$((size * 2))
  [ "$double" -gt 256 ] && double=256
  sips -z "$double" "$double" "$logo" --out "$iconset/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Rustyard.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Rustyard</string>
  <key>CFBundleDisplayName</key><string>Rustyard</string>
  <key>CFBundleIdentifier</key><string>io.github.rustyardorg.rustyard</string>
  <key>CFBundleExecutable</key><string>rustyard</string>
  <key>CFBundleIconFile</key><string>Rustyard</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${plain}</string>
  <key>CFBundleVersion</key><string>${plain}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT License</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" > /dev/null

identity=${MACOS_SIGN_IDENTITY:-}
if [ -z "$identity" ]; then
  codesign --force --sign - "$app"
  codesign --verify --strict "$app"
  echo "Ad-hoc signed, not notarized." >&2
else
  # Hardened runtime and a secure timestamp: notarization requires both.
  codesign --force --options runtime --timestamp --sign "$identity" \
    ${MACOS_KEYCHAIN:+--keychain "$MACOS_KEYCHAIN"} "$app"
  codesign --verify --strict --deep --verbose=2 "$app"

  notary=()
  if [ -n "${NOTARY_PROFILE:-}" ]; then
    notary=(--keychain-profile "$NOTARY_PROFILE")
  elif [ -n "${NOTARY_KEY_ID:-}" ]; then
    notary=(--key "${NOTARY_KEY_PATH:?NOTARY_KEY_PATH, the .p8 file}"
            --key-id "$NOTARY_KEY_ID"
            --issuer "${NOTARY_ISSUER_ID:?NOTARY_ISSUER_ID}")
  fi

  if [ ${#notary[@]} -eq 0 ]; then
    echo "Signed with $identity, not notarized (no NOTARY_* credentials)." >&2
  else
    # The service takes a zip; the ticket is then stapled to the app itself,
    # so Gatekeeper can check it offline. The release zip is made after this.
    ditto -c -k --keepParent "$app" "$work/notarize.zip"
    result=$work/notarize.json
    xcrun notarytool submit "$work/notarize.zip" "${notary[@]}" \
      --wait --timeout 30m --output-format json > "$result" || true
    id=$(plutil -extract id raw -o - "$result" 2>/dev/null || true)
    status=$(plutil -extract status raw -o - "$result" 2>/dev/null || true)
    if [ "$status" != Accepted ]; then
      echo "Notarization failed (status: ${status:-none}, id: ${id:-none})." >&2
      cat "$result" >&2
      [ -n "$id" ] && xcrun notarytool log "$id" "${notary[@]}" >&2 || true
      exit 1
    fi
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    spctl --assess --type execute --verbose=2 "$app"
    echo "Signed with $identity and notarized ($id)." >&2
  fi
fi

mkdir -p "$out"
asset=Rustyard-$version-macos-universal.zip
ditto -c -k --keepParent "$app" "$out/$asset"
(cd "$out" && shasum -a 256 "$asset" > "$asset.sha256")
echo "$out/$asset"
