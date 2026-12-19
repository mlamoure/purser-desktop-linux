#!/bin/sh
# Throwaway certificate authorities for the suite, made fresh for each run (all synthetic):
#   ca.pem / server.pem         "Purser's own CA" and its certificate for purser.suite.test (the
#                               app pins it from the connection link, #1332)
#   alt-ca.pem / alt-server.pem another Purser CA for the same name: what a reinstalled server
#                               presents (the app must say "identity changed", never accept it)
#   public-ca.pem / public-server.pem
#                               a "publicly trusted" CA (the desktops' system trust includes it)
#                               and its certificate for purser-public.suite.test
set -eu
out="$1"
[ -f "$out/server.pem" ] && exit 0
cd "$out"

make_ca() {  # make_ca <prefix> <common name>
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 \
    -subj "/CN=$2" -keyout "$1.key" -out "$1.pem" \
    -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
  openssl x509 -in "$1.pem" -outform der | openssl dgst -sha256 -r | cut -d' ' -f1 > "$1.sha256"
}

make_server() {  # make_server <ca prefix> <out prefix> <dns name>
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$3" \
    -keyout "$2.key" -out "$2.csr" 2>/dev/null
  printf 'subjectAltName=DNS:%s\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nkeyUsage=critical,digitalSignature\n' "$3" > ext.cnf
  openssl x509 -req -in "$2.csr" -CA "$1.pem" -CAkey "$1.key" -CAcreateserial -days 2 \
    -extfile ext.cnf -out "$2-leaf.pem" 2>/dev/null
  # The chain carries the CA, as Purser's HTTPS port does (#1332): the app pins it.
  cat "$2-leaf.pem" "$1.pem" > "$2.pem"
  rm -f "$2.csr" ext.cnf "$1.srl"
}

make_ca ca "Purser Suite CA (synthetic)"
make_ca alt-ca "Purser Suite CA after a reinstall (synthetic)"
make_ca public-ca "Suite Public CA (synthetic)"
make_server ca server purser.suite.test
make_server alt-ca alt-server purser.suite.test
make_server public-ca public-server purser-public.suite.test
# What the scripted browser trusts.
cat ca.pem public-ca.pem > browser-trust.pem
