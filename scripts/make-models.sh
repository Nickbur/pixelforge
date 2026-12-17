#!/bin/sh
# Makes the AI models (spec 7) from their sources into models/ (BUILD.md, "When
# a library or a model changes"); scripts/get-runtime.mjs downloads the result.
# Every file comes from its authors or from their own ONNX release, at a fixed
# version, and is checked against its SHA-256. The weights published for PyTorch
# are turned into ONNX by scripts/convert-models.py, in a Python environment that
# is thrown away.
#
# Licences: BiRefNet and ViTMatte's code MIT; SAM 2.1, LaMa,
# SCUNet, DDColor and ViTMatte's weights Apache-2.0; Real-ESRGAN BSD-3-Clause.
#
# Needs Python 3.11, about 6 GB of free space and 15 minutes.
#
# Usage, from the repository folder: sh scripts/make-models.sh
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
HF=https://huggingface.co
GH=https://github.com

# Download $1 to $WORK/$2 and stop unless its SHA-256 is $3.
fetch() {
    mkdir -p "$(dirname "$WORK/$2")"
    echo "Downloading $1"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 --output "$WORK/$2" "$1"
    actual="$(shasum -a 256 "$WORK/$2" | cut -d' ' -f1)"
    if [ "$actual" != "$3" ]; then
        echo "FAIL: the SHA-256 of $1 is $actual, expected $3" >&2
        exit 1
    fi
}

fetch "$HF/onnx-community/BiRefNet-ONNX/resolve/534d3c82d3/onnx/model_fp16.onnx" birefnet.onnx \
    3654c741eb80bd926ada8fed1713b506ccf8d30eb1f6487e87eb9f234f33df09
fetch "$HF/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba1/onnx/model_fp16.onnx" birefnet-lite.onnx \
    d39b897ceb16ae654c1731f3dba0cf9b368d9cae74b5a57459b455cc8bfec402
fetch "$HF/Xenova/vitmatte-small-composition-1k/resolve/6bc1297f61/onnx/model.onnx" vitmatte.onnx \
    bf28d2e0be2c073286e88d60ad649d7123da2749a2d99133fd1098d5887e0225
SAM="$HF/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80/onnx"
fetch "$SAM/vision_encoder_fp16.onnx" sam/vision_encoder_fp16.onnx \
    f236074c31a7ba9d1e00362e8c29cb95bf9dcdd61e208048493902878d9dc4db
fetch "$SAM/vision_encoder_fp16.onnx_data" sam/vision_encoder_fp16.onnx_data \
    557e013522bace72a6b8441f66747f1c4b2a237d1e3c86f84dba86b6d814ec1f
fetch "$SAM/prompt_encoder_mask_decoder_fp16.onnx" sam/prompt_encoder_mask_decoder_fp16.onnx \
    b36b0f515864220402b18054e37f236e7ef33486a7716fb45d0df17c64332392
fetch "$SAM/prompt_encoder_mask_decoder_fp16.onnx_data" sam/prompt_encoder_mask_decoder_fp16.onnx_data \
    33fc89eb7fb87fd638c7232a5bb6f8a1743bd4eee1a4aadca88a141f5b35945f
fetch "$HF/Carve/LaMa-ONNX/resolve/c3c0c9e468/lama_fp32.onnx" lama.onnx \
    1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6
fetch "$HF/piddnad/ddcolor_paper_tiny/resolve/main/pytorch_model.bin" ddcolor.bin \
    8a1277bc90a1bfbb6d2d83933a9a6bc821931879ca93e26e4fcec12165d41fce
ESRGAN="$GH/xinntao/Real-ESRGAN/releases/download"
fetch "$ESRGAN/v0.1.0/RealESRGAN_x4plus.pth" x4plus.pth \
    4fa0d38905f75ac06eb49a7951b426670021be3018265fd191d2125df9d682f1
fetch "$ESRGAN/v0.2.1/RealESRGAN_x2plus.pth" x2plus.pth \
    49fafd45f8fd7aa8d31ab2a22d14d91b536c34494a5cfe31eb5d89c2fa266abb
fetch "$ESRGAN/v0.2.2.4/RealESRGAN_x4plus_anime_6B.pth" anime.pth \
    f872d837d3c90ed2e05227bed711af5671a6fd1c9f7d7e91c911a61f155e99da
fetch "$GH/cszn/KAIR/releases/download/v1.0/scunet_color_real_psnr.pth" scunet.pth \
    fa78899ba2caec9d235a900e91d96c689da71c42029230c2028b00f09f809c2e

# The code that describes the two networks, as their authors have it.
git clone --quiet --depth 1 "$GH/cszn/SCUNet" "$WORK/SCUNet"
git clone --quiet --depth 1 "$GH/piddnad/DDColor" "$WORK/DDColor"

python3.11 -m venv "$WORK/python"
"$WORK/python/bin/pip" install --quiet --disable-pip-version-check \
    torch torchvision onnx onnxruntime onnxconverter-common numpy timm einops
"$WORK/python/bin/python" "$ROOT/scripts/convert-models.py" "$WORK" "$ROOT/models"
