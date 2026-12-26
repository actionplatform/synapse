#!/usr/bin/env bash
set -euo pipefail

out="${1:?usage: shell.sh <directory>}"
build=FRP-6354-g5f09fb446
commit=5f09fb446adf81d005f0aad9dc47eca19ac3b74c

mkdir -p "$out"
cd "$out"

fetch() {
  curl -sSfL --retry 5 -o "$2" "$1"
  echo "$3  $2" | sha256sum -c -
}

fetch "https://frippery.org/files/busybox/busybox-w64u-$build.exe" busybox.exe \
  36b266923fc5765b42f5f981319f39568498fba60b53ccf26e8fc1e575e2a9a9
fetch "https://github.com/rmyorston/busybox-w32/archive/$commit.tar.gz" busybox-w32-source.tar.gz \
  5fe1444e4a15aa6b5f96590016df1ac994803eaf2d4042a5ec856289ad924839

tar -xzOf busybox-w32-source.tar.gz "busybox-w32-$commit/LICENSE" > busybox-LICENSE.txt

cat > busybox-NOTICE.txt <<EOF
busybox.exe is busybox-w32 $build, a separate program that Synapse starts to run shell commands.
It is free software under the GNU General Public License, version 2: see busybox-LICENSE.txt.
Synapse itself is under the Apache License 2.0.

The complete source of this build is the file busybox-w32-source.tar.gz, published with every
Synapse release that carries busybox.exe:
https://github.com/actionplatform/synapse/releases

Upstream: https://github.com/rmyorston/busybox-w32, commit $commit
EOF
