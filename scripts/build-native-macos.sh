#!/bin/sh
# Builds the native libraries of spec 9.1 for Pixelforge on macOS (BUILD.md,
# "Native libraries") into native/<library>:
#   heif  libheif with libde265 (HEIC) and dav1d (AVIF)
#   raw   LibRaw, for the raw files of cameras
#   jxl   libjxl, which writes JPEG XL
#
# Licences (spec PF11): libheif and libde265 are LGPL-3.0, LibRaw is LGPL-2.1
# or CDDL-1.0. They stay separate dylibs that the program opens when a file
# needs one, so anyone can put their own build in place. dav1d (BSD-2-Clause),
# libjpeg-turbo, Highway, Brotli and skcms are permissive and linked inside.
# No x265: it is GPL (spec PF12).
#
# Needs the Xcode Command Line Tools and Homebrew's cmake, meson, ninja and
# nasm.
#
# Usage, from the repository folder: sh scripts/build-native-macos.sh
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
NATIVE="$ROOT/native"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
JOBS="$(sysctl -n hw.ncpu)"
export MACOSX_DEPLOYMENT_TARGET=11.0

for tool in cmake meson ninja nasm; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "FAIL: $tool is missing: brew install cmake meson ninja nasm" >&2
        exit 1
    fi
done

# Download $1 to $2 and stop unless its SHA-256 is $3.
fetch() {
    echo "Downloading $1"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 --output "$2" "$1"
    actual="$(shasum -a 256 "$2" | cut -d' ' -f1)"
    if [ "$actual" != "$3" ]; then
        echo "FAIL: the SHA-256 of $1 is $actual, expected $3" >&2
        exit 1
    fi
    tar -xf "$2" -C "$WORK"
}

# The libraries name themselves @rpath/..., and find each other in their own
# folder.
CMAKE_COMMON="-GNinja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_NAME_DIR=@rpath -DCMAKE_MACOSX_RPATH=ON -DCMAKE_INSTALL_RPATH=@loader_path -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_TESTING=OFF"

build() {
    cmake --build "$1" --parallel "$JOBS" >"$1.log" 2>&1 || {
        tail -40 "$1.log" >&2
        exit 1
    }
    cmake --install "$1" >>"$1.log"
}

# Only the libraries themselves, each under the name the others look for: $1 is
# the folder in native/, the rest the dylibs to keep.
keep() {
    folder="$NATIVE/$1"
    shift
    mkdir -p "$folder/lib"
    for library in "$@"; do
        name="$(basename "$(otool -D "$library" | tail -1)")"
        cp -L "$library" "$folder/lib/$name"
        strip -x "$folder/lib/$name"
        # A library copied out of its build folder still looks there.
        otool -l "$folder/lib/$name" | grep -A2 LC_RPATH | sed -n 's/^ *path \(.*\) (offset.*/\1/p' |
            while read -r path; do
                install_name_tool -delete_rpath "$path" "$folder/lib/$name"
            done
        install_name_tool -add_rpath @loader_path "$folder/lib/$name"
        codesign --force --sign - "$folder/lib/$name"
    done
}

# HEIC and AVIF.
fetch "https://github.com/strukturag/libde265/releases/download/v1.1.3/libde265-1.1.3.tar.gz" \
    "$WORK/de265.tar.gz" "554228bd17788c99a7e63b37ab5634722190e6e2bf60c1dcb01cef328e133905"
# shellcheck disable=SC2086
cmake -S "$WORK/libde265-1.1.3" -B "$WORK/de265-build" $CMAKE_COMMON \
    -DCMAKE_INSTALL_PREFIX="$WORK/heif-deps" -DENABLE_SDL=OFF -DENABLE_DECODER=OFF -DENABLE_ENCODER=OFF >/dev/null
build "$WORK/de265-build"

fetch "https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz" \
    "$WORK/dav1d.tar.xz" "ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e"
meson setup "$WORK/dav1d-build" "$WORK/dav1d-1.5.5" --buildtype release --default-library static \
    --prefix "$WORK/heif-deps" --libdir lib -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C "$WORK/dav1d-build" install >/dev/null

fetch "https://github.com/strukturag/libheif/releases/download/v1.23.7/libheif-1.23.7.tar.gz" \
    "$WORK/heif.tar.gz" "f7483e818503ea6224c8863e4a56ac02c7089021a98472c811c12aa19faf2475"
# shellcheck disable=SC2086
PKG_CONFIG_PATH="$WORK/heif-deps/lib/pkgconfig" PKG_CONFIG_LIBDIR="$WORK/heif-deps/lib/pkgconfig" \
    cmake -S "$WORK/libheif-1.23.7" -B "$WORK/heif-build" $CMAKE_COMMON \
    -DCMAKE_INSTALL_PREFIX="$WORK/heif-out" -DCMAKE_PREFIX_PATH="$WORK/heif-deps" \
    -DCMAKE_IGNORE_PREFIX_PATH="$(brew --prefix)" \
    -DENABLE_PLUGIN_LOADING=OFF -DWITH_LIBDE265=ON -DWITH_DAV1D=ON -DWITH_DAV1D_PLUGIN=OFF \
    -DWITH_X265=OFF -DWITH_X264=OFF -DWITH_KVAZAAR=OFF -DWITH_UVG266=OFF -DWITH_VVDEC=OFF -DWITH_VVENC=OFF \
    -DWITH_AOM_DECODER=OFF -DWITH_AOM_ENCODER=OFF -DWITH_RAV1E=OFF -DWITH_SvtEnc=OFF \
    -DWITH_JPEG_DECODER=OFF -DWITH_JPEG_ENCODER=OFF -DWITH_OpenJPEG_DECODER=OFF -DWITH_OpenJPEG_ENCODER=OFF \
    -DWITH_OPENJPH_ENCODER=OFF -DWITH_FFMPEG_DECODER=OFF -DWITH_OpenH264_DECODER=OFF \
    -DWITH_UNCOMPRESSED_CODEC=OFF -DWITH_LIBSHARPYUV=OFF \
    -DWITH_EXAMPLES=OFF -DWITH_GDK_PIXBUF=OFF >/dev/null
build "$WORK/heif-build"
rm -rf "$NATIVE/heif"
keep heif "$WORK/heif-out/lib/libheif.1.dylib" "$(ls "$WORK/heif-deps/lib/"libde265.*.dylib | head -1)"
cp "$WORK/libheif-1.23.7/COPYING" "$NATIVE/heif/LICENSE.libheif.txt"
cp "$WORK/libde265-1.1.3/COPYING" "$NATIVE/heif/LICENSE.libde265.txt"
cp "$WORK/dav1d-1.5.5/COPYING" "$NATIVE/heif/LICENSE.dav1d.txt"

# Camera RAW. libjpeg-turbo is for the DNG files packed with a loss.
fetch "https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/3.2.1/libjpeg-turbo-3.2.1.tar.gz" \
    "$WORK/jpeg.tar.gz" "c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f"
# shellcheck disable=SC2086
cmake -S "$WORK/libjpeg-turbo-3.2.1" -B "$WORK/jpeg-build" $CMAKE_COMMON \
    -DCMAKE_INSTALL_PREFIX="$WORK/raw-deps" -DENABLE_SHARED=OFF -DWITH_TURBOJPEG=OFF >/dev/null
build "$WORK/jpeg-build"
fetch "https://www.libraw.org/data/LibRaw-0.22.3.tar.gz" "$WORK/raw.tar.gz" "789f3c33466210a1a0907f747a97c715d21bbf4af712f257fcbbd90111b227e4"
(
    cd "$WORK/LibRaw-0.22.3"
    ./configure --prefix="$WORK/raw-out" --disable-static --disable-examples --disable-openmp \
        --disable-lcms --enable-jpeg --enable-zlib \
        CPPFLAGS="-I$WORK/raw-deps/include" LDFLAGS="-L$WORK/raw-deps/lib" CXXFLAGS="-O3" >/dev/null
    make -j"$JOBS" >"$WORK/raw.log" 2>&1 || {
        tail -40 "$WORK/raw.log" >&2
        exit 1
    }
    make install >>"$WORK/raw.log"
)
rm -rf "$NATIVE/raw"
# The thread-safe one: pictures are opened off the main thread.
keep raw "$(ls "$WORK/raw-out/lib/"libraw_r.*.dylib | grep -v 'libraw_r\.dylib' | head -1)"
for library in "$NATIVE/raw/lib/"*.dylib; do
    install_name_tool -id "@rpath/$(basename "$library")" "$library"
    codesign --force --sign - "$library"
done
cp "$WORK/LibRaw-0.22.3/LICENSE.LGPL" "$NATIVE/raw/LICENSE.LibRaw-LGPL.txt"
cp "$WORK/LibRaw-0.22.3/LICENSE.CDDL" "$NATIVE/raw/LICENSE.LibRaw-CDDL.txt"
cp "$WORK/LibRaw-0.22.3/COPYRIGHT" "$NATIVE/raw/COPYRIGHT.LibRaw.txt"
cp "$WORK/libjpeg-turbo-3.2.1/LICENSE.md" "$NATIVE/raw/LICENSE.libjpeg-turbo.txt"

# JPEG XL. Its own script fetches the libraries it is tested with.
fetch "https://github.com/libjxl/libjxl/archive/refs/tags/v0.13.0.tar.gz" "$WORK/jxl.tar.gz" "24d18c9af2d1f5a17730b3f8d3f70a5c16e5ac303f5d9d5fe9dc00cf7ca82af2"
(cd "$WORK/libjxl-0.13.0" && sh ./deps.sh >"$WORK/jxl-deps.log" 2>&1) || {
    tail -20 "$WORK/jxl-deps.log" >&2
    exit 1
}
# shellcheck disable=SC2086
cmake -S "$WORK/libjxl-0.13.0" -B "$WORK/jxl-build" $CMAKE_COMMON \
    -DCMAKE_INSTALL_PREFIX="$WORK/jxl-out" -DCMAKE_IGNORE_PREFIX_PATH="$(brew --prefix)" \
    -DBUILD_SHARED_LIBS=ON -DJPEGXL_STATIC=OFF -DJPEGXL_ENABLE_TOOLS=OFF -DJPEGXL_ENABLE_DOXYGEN=OFF \
    -DJPEGXL_ENABLE_MANPAGES=OFF -DJPEGXL_ENABLE_BENCHMARK=OFF -DJPEGXL_ENABLE_EXAMPLES=OFF \
    -DJPEGXL_ENABLE_JNI=OFF -DJPEGXL_ENABLE_SJPEG=OFF -DJPEGXL_ENABLE_OPENEXR=OFF \
    -DJPEGXL_ENABLE_PLUGINS=OFF -DJPEGXL_ENABLE_JPEGLI=OFF -DJPEGXL_ENABLE_SKCMS=ON >/dev/null
build "$WORK/jxl-build"
rm -rf "$NATIVE/jxl"
keep jxl $(for name in jxl jxl_cms brotlicommon brotlienc brotlidec; do
    ls "$WORK/jxl-out/lib/lib$name."*.dylib "$WORK/jxl-build/third_party/brotli/lib$name."*.dylib 2>/dev/null |
        grep -E "lib$name\.[0-9.]+\.dylib$" | sort | head -1
done)
cp "$WORK/libjxl-0.13.0/LICENSE" "$NATIVE/jxl/LICENSE.libjxl.txt"
for name in highway brotli skcms; do
    cp "$WORK/libjxl-0.13.0/third_party/$name/LICENSE" "$NATIVE/jxl/LICENSE.$name.txt"
done

# Nothing may come from this machine's Homebrew: it isn't on other Macs.
for library in "$NATIVE"/*/lib/*.dylib; do
    if otool -L "$library" | tail -n +2 | grep -q "$(brew --prefix)"; then
        echo "FAIL: $library needs a Homebrew library" >&2
        otool -L "$library" >&2
        exit 1
    fi
    echo "ok: $library"
done
