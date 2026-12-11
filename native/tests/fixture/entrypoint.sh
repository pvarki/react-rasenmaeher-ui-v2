#!/bin/sh
set -eu

umask 077
material=/tmp/opendefence-fixture
mkdir "$material"
host=join.127.0.0.1.sslip.io

openssl req -new -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -days 2 -subj '/CN=OpenDefence fixture root' \
    -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' \
    -keyout "$material/root.key" -out "$material/root.pem" 2>/dev/null
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=$host" -keyout "$material/server.key" -out "$material/server.csr" 2>/dev/null
cat > "$material/server.ext" <<EOF_EXT
subjectAltName=DNS:$host,DNS:mtls.$host,DNS:outside.$host,DNS:join2.127.0.0.1.sslip.io,DNS:mtls.join2.127.0.0.1.sslip.io
extendedKeyUsage=serverAuth
keyUsage=critical,digitalSignature
EOF_EXT
openssl x509 -req -in "$material/server.csr" -CA "$material/root.pem" -CAkey "$material/root.key" \
    -set_serial 1 -days 1 -extfile "$material/server.ext" -out "$material/server.pem" 2>/dev/null

openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj '/CN=OpenDefence fixture issuer' -keyout "$material/issuer.key" -out "$material/issuer.csr" 2>/dev/null
cat > "$material/issuer.ext" <<EOF_EXT
basicConstraints=critical,CA:TRUE,pathlen:0
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid
EOF_EXT
openssl x509 -req -in "$material/issuer.csr" -CA "$material/root.pem" -CAkey "$material/root.key" \
    -set_serial 2 -days 1 -extfile "$material/issuer.ext" -out "$material/issuer.pem" 2>/dev/null

exec python /server.py
