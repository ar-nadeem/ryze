#!/usr/bin/env bash
# Builds the small ffmpeg that is packed into Ryze: only what the app uses, no
# network, no GPL parts (so it is under the LGPL 2.1 or later).
#
#   tools/build-ffmpeg.sh windows-x86_64   on Linux, with mingw-w64
#   tools/build-ffmpeg.sh linux-x86_64     on Linux
#   tools/build-ffmpeg.sh macos-aarch64    on a Mac
#   tools/build-ffmpeg.sh macos-x86_64     on a Mac
#
# Needs a C compiler, make, nasm (for x86) and curl. The result goes to
# vendor/ffmpeg/<target>/, where build.rs finds it.
set -euo pipefail

version=8.1.4
sha256="${FFMPEG_SHA256:-8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac}"
target="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
work="${FFMPEG_WORK:-$root/target/ffmpeg}/$target"
out="$root/vendor/ffmpeg/$target"
mkdir -p "$work" "$out"
cd "$work"

archive="ffmpeg-$version.tar.xz"
[ -f "$archive" ] || curl -fsSL --retry 3 -o "$archive" "https://ffmpeg.org/releases/$archive"
if command -v sha256sum > /dev/null; then sum=$(sha256sum "$archive"); else sum=$(shasum -a 256 "$archive"); fi
[ "${sum%% *}" = "$sha256" ] || { echo "wrong checksum: ${sum%% *}" >&2; exit 1; }
tar xf "$archive"
cd "ffmpeg-$version"

options=(
  --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug
  --disable-shared --enable-static --disable-ffplay --disable-ffprobe --disable-avdevice
  --enable-small --enable-zlib
  --enable-protocol=file,pipe
  --enable-demuxer=mov,matroska,mpegts,h264,hevc,aac,mp3,pcm_s16le,image2,image_png_pipe,image_jpeg_pipe
  --enable-decoder=h264,hevc,mjpeg,png,aac,mp3,opus,pcm_alaw,pcm_mulaw,pcm_s16le,pcm_s16be
  --enable-encoder=mjpeg,png,aac
  --enable-muxer=mp4,mjpeg,image2,image2pipe,adts,null
  --enable-parser=h264,hevc,aac,mpegaudio,opus,mjpeg,png
  --enable-bsf=aac_adtstoasc,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,null
  --enable-filter=select,scale,format,null,aresample,aformat,anull,trim,atrim,transpose,hflip,vflip,rotate
)
name=ffmpeg
case "$target" in
  windows-x86_64)
    name=ffmpeg.exe
    options+=(--enable-cross-compile --cross-prefix=x86_64-w64-mingw32- --arch=x86_64 --target-os=mingw32 --enable-w32threads --extra-ldflags=-static) ;;
  linux-x86_64) options+=(--enable-pthreads --extra-ldflags=-static) ;;
  macos-aarch64) options+=(--arch=arm64 --enable-pthreads --cc="clang -arch arm64 -mmacosx-version-min=11.0") ;;
  macos-x86_64) options+=(--enable-cross-compile --target-os=darwin --arch=x86_64 --enable-pthreads --cc="clang -arch x86_64 -mmacosx-version-min=11.0") ;;
  *) echo "unknown target $target" >&2; exit 1 ;;
esac

./configure "${options[@]}" || { tail -20 ffbuild/config.log; exit 1; }
make -j"$(getconf _NPROCESSORS_ONLN)" "$name"
cp "$name" "$out/$name"
cp COPYING.LGPLv2.1 "$out/"
ls -l "$out"
