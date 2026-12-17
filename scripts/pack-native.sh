#!/bin/sh
# Packs native/ for the release the libraries are downloaded from (BUILD.md,
# "When a library or a model changes"): one archive for each system, with the
# licence texts, into target/runtime. It prints the size and the SHA-256 that
# runtime.json has to have.
#
# Usage, from the repository folder: sh scripts/pack-native.sh
set -eu

cd "$(dirname "$0")/.."
OUT=target/runtime
mkdir -p "$OUT"
export COPYFILE_DISABLE=1

# $1 is the system, $2 the folder of its libraries; the rest are the licences.
pack() {
    system="$1"
    folder="$2"
    shift 2
    archive="$OUT/native-$system.tar.gz"
    # No times and no owner: the same files make the same archive.
    tar --format ustar --uid 0 --gid 0 --uname '' --gname '' --options 'gzip:!timestamp' \
        -czf "$archive" "native/heif/$folder" "native/raw/$folder" "native/jxl/$folder" "$@"
    echo "$(basename "$archive"): $(wc -c <"$archive" | tr -d ' ') bytes, $(shasum -a 256 "$archive" | cut -d' ' -f1)"
}

HEIF="native/heif/LICENSE.dav1d.txt native/heif/LICENSE.libde265.txt native/heif/LICENSE.libheif.txt"
# shellcheck disable=SC2086
pack macos-arm64 lib $HEIF native/raw/COPYRIGHT.LibRaw.txt native/raw/LICENSE.LibRaw-CDDL.txt \
    native/raw/LICENSE.LibRaw-LGPL.txt native/raw/LICENSE.libjpeg-turbo.txt native/jxl/LICENSE.*.txt
# shellcheck disable=SC2086,SC2046
pack windows-x64 bin $HEIF native/raw/COPYRIGHT.txt native/raw/LICENSE.CDDL.txt native/raw/LICENSE.LGPL.txt \
    $(ls native/jxl/LICENSE.* | grep -v '\.txt$')
