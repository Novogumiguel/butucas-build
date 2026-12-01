#!/bin/bash
# Fetches what a build with NVIDIA DLSS needs from NVIDIA's public DLSS SDK
# (github.com/NVIDIA/DLSS) into third_party/dlss, which git ignores: the NGX
# headers (read when writing src/dlss.rs), the license, the static library
# crates/victory-gpu/build.rs links when it finds it, and nvngx_dlss.dll
# (the feature NGX loads at run time). Then build as usual; VICTORY_DLSS=ngx
# turns it on in a run.
#
# The SDK is NVIDIA's (NVIDIA RTX SDKs license, third_party/dlss/LICENSE.txt):
# use on your own machine with an NVIDIA GPU. It may not be put under an
# open-source license, and this program is GPL, so a build with it is not
# to be given to others; nothing of it is committed.
# Usage: scripts/dlss/fetch.sh [commit]   (the commit last tested by default)
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
D="$ROOT/third_party/dlss"
SHA=${1:-9981c6350dc58c0ce21f024fd65e31e851c31689}
B="https://raw.githubusercontent.com/NVIDIA/DLSS/$SHA"
mkdir -p "$D/include" "$D/lib/Windows_x86_64/x64" "$D/lib/Windows_x86_64/rel"
for f in nvsdk_ngx.h nvsdk_ngx_defs.h nvsdk_ngx_helpers.h nvsdk_ngx_helpers_d3d.h nvsdk_ngx_params.h; do
    curl -sSfL "$B/include/$f" -o "$D/include/$f"
done
curl -sSfL "$B/LICENSE.txt" -o "$D/LICENSE.txt"
curl -sSfL "$B/lib/Windows_x86_64/x64/nvsdk_ngx_d.lib" -o "$D/lib/Windows_x86_64/x64/nvsdk_ngx_d.lib"
curl -sSfL "$B/lib/Windows_x86_64/rel/nvngx_dlss.dll" -o "$D/lib/Windows_x86_64/rel/nvngx_dlss.dll"
echo "$SHA" > "$D/COMMIT"
echo "DLSS SDK $SHA in $D"
