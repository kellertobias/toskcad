#!/usr/bin/env bash
# Install as an end user would, without the build runner's SDK or library set.
set -euo pipefail
if [[ $# != 1 || ! -f "$1" || "$1" != *.deb ]]; then
  echo "Expected exactly one ToskCAD .deb file" >&2
  exit 1
fi
package=$(realpath "$1")
for image in ubuntu:24.04 debian:13-slim; do
  echo "Checking $(basename "$package") on $image"
  docker run --rm -i --mount "type=bind,src=$package,dst=/tmp/toskcad.deb,readonly" \
    -e DEBIAN_FRONTEND=noninteractive "$image" sh -eu <<'CHECK'
apt-get -o Acquire::Retries=3 update --error-on=any
apt-get -o Acquire::Retries=3 install -y --no-install-recommends /tmp/toskcad.deb
test "$(dpkg-query -W -f='${Architecture}' toskcad)" = "$(dpkg --print-architecture)"
test "$(command -v toskcad)" = /usr/bin/toskcad
test -s /usr/share/icons/hicolor/512x512/apps/toskcad.png
test -s /usr/share/icons/hicolor/512x512/mimetypes/application-x-toskcad-project.png
test -s /usr/share/mime/packages/toskcad.xml
grep -Fx 'Exec=toskcad %f' /usr/share/applications/toskcad.desktop
grep -Fx 'Icon=toskcad' /usr/share/applications/toskcad.desktop
test -s /usr/lib/toskcad/resources/library/library.json
toskcad --diagnostics
toskcad --self-test /tmp/installed-check
apt-get purge -y toskcad
test ! -L /usr/bin/toskcad
test ! -e /usr/lib/toskcad/toskcad
CHECK
done
