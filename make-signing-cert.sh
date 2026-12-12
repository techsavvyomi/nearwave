#!/bin/sh
# Makes a code-signing certificate that exists only on this Mac, and puts it in your
# login keychain. bundle.sh signs the app with it when it is there.
#
# Why: macOS remembers "allow incoming connections", local network access and folder
# access per signature. Without a certificate every build gets a new throwaway
# (ad-hoc) signature, so macOS asks again after each rebuild. With this one the
# signature stays the same from build to build.
#
# Run once. To remove it later: Keychain Access > login > My Certificates, delete it.
set -e
NAME="Nearwave Local Signing"

if security find-certificate -c "$NAME" >/dev/null 2>&1; then
  echo "\"$NAME\" is already in your keychain."
  exit 0
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
cat > "$TMP/cert.conf" <<CONF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
CONF

# macOS's own openssl (LibreSSL) writes the older .p12 format the keychain can read.
OPENSSL=/usr/bin/openssl
PASS=$(LC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24)
"$OPENSSL" req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$TMP/cert.conf" \
  -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
"$OPENSSL" pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -name "$NAME" \
  -passout "pass:$PASS" -out "$TMP/cert.p12"
security import "$TMP/cert.p12" -k "$HOME/Library/Keychains/login.keychain-db" \
  -P "$PASS" -T /usr/bin/codesign
echo "Added \"$NAME\" to your login keychain."
echo "The first build that uses it may ask to let codesign use the key: enter your Mac password and click Always Allow."
