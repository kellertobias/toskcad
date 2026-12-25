#!/usr/bin/env bash
set -euo pipefail

# The Ubuntu 24.04 runners also have unrelated vendor repositories. A vendor
# outage must not block installing window libraries from Ubuntu itself.
sources=/etc/apt/sources.list.d/ubuntu.sources
if [[ ! -s "$sources" ]]; then
  echo "Missing Ubuntu package sources at $sources" >&2
  exit 1
fi
options=(
  -o "Dir::Etc::sourcelist=$sources"
  -o Dir::Etc::sourceparts=-
  -o Acquire::Retries=3
)
sudo apt-get "${options[@]}" update --error-on=any
sudo apt-get "${options[@]}" install -y libwayland-dev libxkbcommon-dev dpkg-dev
