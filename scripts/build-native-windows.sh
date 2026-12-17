#!/bin/sh
# Gets the native libraries for Pixelforge on Windows (BUILD.md, "Native
# libraries") into native/<library>/bin. Runs on macOS, Linux or WSL: libheif
# has no Windows build of its own, so it is compiled here with MinGW-w64; the
# others come as their authors built them.
#
#   heif         libheif with libde265 (HEIC) and dav1d (AVIF)
#   raw          LibRaw
#   jxl          libjxl
#
# Licences: as in build-native-macos.sh.
#
# Needs cmake, meson, ninja, nasm, unzip and x86_64-w64-mingw32-gcc.
#
# Usage, from the repository folder; without a name all three:
#     sh scripts/build-native-windows.sh [heif] [raw] [jxl]
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
NATIVE="$ROOT/native"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
GH=https://github.com
HOST=x86_64-w64-mingw32

# Download $1 to $WORK/$2 and stop unless its SHA-256 is $3.
fetch() {
    echo "Downloading $1"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 --output "$WORK/$2" "$1"
    actual="$(shasum -a 256 "$WORK/$2" | cut -d' ' -f1)"
    if [ "$actual" != "$3" ]; then
        echo "FAIL: the SHA-256 of $1 is $actual, expected $3" >&2
        exit 1
    fi
}

# A fresh native/$1 without the files of the Mac build beside it.
place() {
    rm -rf "$NATIVE/$1/bin"
    mkdir -p "$NATIVE/$1/bin"
}

heif() {
    for tool in cmake meson ninja nasm "$HOST-gcc"; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            echo "FAIL: $tool is missing" >&2
            exit 1
        fi
    done
    # The compiler's own libraries go inside, so no other DLL is needed.
    cat >"$WORK/windows.cmake" <<'EOC'
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER x86_64-w64-mingw32-gcc)
set(CMAKE_CXX_COMPILER x86_64-w64-mingw32-g++)
set(CMAKE_RC_COMPILER x86_64-w64-mingw32-windres)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_SHARED_LINKER_FLAGS_INIT "-static")
EOC
    cat >"$WORK/windows.meson" <<'EOC'
[binaries]
c = 'x86_64-w64-mingw32-gcc'
ar = 'x86_64-w64-mingw32-ar'
strip = 'x86_64-w64-mingw32-strip'
windres = 'x86_64-w64-mingw32-windres'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOC
    out="$WORK/heif"
    common="-GNinja -DCMAKE_BUILD_TYPE=Release -DCMAKE_TOOLCHAIN_FILE=$WORK/windows.cmake -DCMAKE_INSTALL_PREFIX=$out -DCMAKE_FIND_ROOT_PATH=$out -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_TESTING=OFF"

    fetch "$GH/strukturag/libde265/releases/download/v1.1.3/libde265-1.1.3.tar.gz" de265.tar.gz \
        554228bd17788c99a7e63b37ab5634722190e6e2bf60c1dcb01cef328e133905
    tar -xf "$WORK/de265.tar.gz" -C "$WORK"
    # shellcheck disable=SC2086
    cmake -S "$WORK/libde265-1.1.3" -B "$WORK/de265-build" $common \
        -DENABLE_SDL=OFF -DENABLE_DECODER=OFF -DENABLE_ENCODER=OFF >/dev/null
    cmake --build "$WORK/de265-build" >"$WORK/log" 2>&1 || { tail -30 "$WORK/log" >&2; exit 1; }
    cmake --install "$WORK/de265-build" >/dev/null

    fetch "https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz" dav1d.tar.xz \
        ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e
    tar -xf "$WORK/dav1d.tar.xz" -C "$WORK"
    meson setup "$WORK/dav1d-build" "$WORK/dav1d-1.5.5" --cross-file "$WORK/windows.meson" \
        --buildtype release --default-library static --prefix "$out" --libdir lib \
        -Denable_tools=false -Denable_tests=false >/dev/null
    ninja -C "$WORK/dav1d-build" install >/dev/null

    fetch "$GH/strukturag/libheif/releases/download/v1.23.7/libheif-1.23.7.tar.gz" heif.tar.gz \
        f7483e818503ea6224c8863e4a56ac02c7089021a98472c811c12aa19faf2475
    tar -xf "$WORK/heif.tar.gz" -C "$WORK"
    # shellcheck disable=SC2086
    PKG_CONFIG_LIBDIR="$out/lib/pkgconfig" cmake -S "$WORK/libheif-1.23.7" -B "$WORK/heif-build" $common \
        -DENABLE_PLUGIN_LOADING=OFF -DWITH_LIBDE265=ON -DWITH_DAV1D=ON -DWITH_DAV1D_PLUGIN=OFF \
        -DWITH_X265=OFF -DWITH_X264=OFF -DWITH_KVAZAAR=OFF -DWITH_UVG266=OFF -DWITH_VVDEC=OFF -DWITH_VVENC=OFF \
        -DWITH_AOM_DECODER=OFF -DWITH_AOM_ENCODER=OFF -DWITH_RAV1E=OFF -DWITH_SvtEnc=OFF \
        -DWITH_JPEG_DECODER=OFF -DWITH_JPEG_ENCODER=OFF -DWITH_OpenJPEG_DECODER=OFF -DWITH_OpenJPEG_ENCODER=OFF \
        -DWITH_OPENJPH_ENCODER=OFF -DWITH_FFMPEG_DECODER=OFF -DWITH_OpenH264_DECODER=OFF \
        -DWITH_UNCOMPRESSED_CODEC=OFF -DWITH_LIBSHARPYUV=OFF \
        -DWITH_EXAMPLES=OFF -DWITH_GDK_PIXBUF=OFF >/dev/null
    cmake --build "$WORK/heif-build" >"$WORK/log" 2>&1 || { tail -30 "$WORK/log" >&2; exit 1; }
    cmake --install "$WORK/heif-build" >/dev/null
    place heif
    cp "$out"/bin/*heif*.dll "$out"/bin/*de265*.dll "$NATIVE/heif/bin/"
    "$HOST-strip" "$NATIVE"/heif/bin/*.dll
    # The program opens heif.dll.
    if [ -f "$NATIVE/heif/bin/libheif.dll" ]; then
        mv "$NATIVE/heif/bin/libheif.dll" "$NATIVE/heif/bin/heif.dll"
    fi
    cp "$WORK/libheif-1.23.7/COPYING" "$NATIVE/heif/LICENSE.libheif.txt"
    cp "$WORK/libde265-1.1.3/COPYING" "$NATIVE/heif/LICENSE.libde265.txt"
    cp "$WORK/dav1d-1.5.5/COPYING" "$NATIVE/heif/LICENSE.dav1d.txt"
}

raw() {
    fetch "https://www.libraw.org/data/LibRaw-0.22.3-Win64.zip" raw.zip \
        4e2213a0b10e32199a30b9114a61376cdb40f94df861262b4a6dca659701276b
    unzip -q "$WORK/raw.zip" -d "$WORK/raw"
    place raw
    find "$WORK/raw" -name libraw.dll -exec cp {} "$NATIVE/raw/bin/" \;
    for name in LICENSE.LGPL LICENSE.CDDL COPYRIGHT; do
        find "$WORK/raw" -name "$name" -exec cp {} "$NATIVE/raw/$name.txt" \;
    done
}

jxl() {
    fetch "$GH/libjxl/libjxl/releases/download/v0.13.0/jxl-x64-windows.7z" jxl.7z \
        e5be5a7c4e187c1c6f7e3ca656dd79ca6895658b159c45565f00ae0465de1126
    mkdir -p "$WORK/jxl"
    bsdtar -xf "$WORK/jxl.7z" -C "$WORK/jxl"
    place jxl
    for name in jxl jxl_cms brotlicommon brotlidec brotlienc; do
        find "$WORK/jxl" -name "$name.dll" -exec cp {} "$NATIVE/jxl/bin/" \;
    done
    find "$WORK/jxl" -type f -iname "LICENSE*" -exec cp {} "$NATIVE/jxl/" \;
}

if [ $# -eq 0 ]; then
    set -- heif raw jxl
fi
for library in "$@"; do
    case "$library" in
        heif | raw | jxl) "$library" ;;
        *)
            echo "FAIL: there is no library $library" >&2
            exit 1
            ;;
    esac
    found="$(ls "$NATIVE/$library/bin/"*.dll 2>/dev/null || true)"
    if [ -z "$found" ]; then
        echo "FAIL: $library left no DLL" >&2
        exit 1
    fi
    echo "$found" | sed 's/^/ok: /'
done
