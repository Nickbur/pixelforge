"""Turns the weights their authors publish for PyTorch into the ONNX files Pixelforge runs.

scripts/make-models.sh downloads everything and calls it; it is run once per version of a model, never by a user:

    python scripts/convert-models.py <folder with the weights and sources> <output folder>

Each file is checked against the PyTorch model before it is written out at half precision.
"""

import shutil
import sys
import types
from pathlib import Path

import numpy as np
import onnx
import onnxruntime
import torch
import torch.nn.functional as F
from onnxconverter_common import float16
from torch import nn


class Dense(nn.Module):
    """Five convolutions, each of which sees all before it (Real-ESRGAN)."""

    def __init__(self, width=64, growth=32):
        super().__init__()
        for index in range(1, 5):
            setattr(self, f"conv{index}", nn.Conv2d(width + (index - 1) * growth, growth, 3, 1, 1))
        self.conv5 = nn.Conv2d(width + 4 * growth, width, 3, 1, 1)

    def forward(self, x):
        seen = [x]
        for index in range(1, 5):
            seen.append(F.leaky_relu(getattr(self, f"conv{index}")(torch.cat(seen, 1)), 0.2))
        return self.conv5(torch.cat(seen, 1)) * 0.2 + x


class Trunk(nn.Module):
    def __init__(self):
        super().__init__()
        self.rdb1, self.rdb2, self.rdb3 = Dense(), Dense(), Dense()

    def forward(self, x):
        return self.rdb3(self.rdb2(self.rdb1(x))) * 0.2 + x


class Upscaler(nn.Module):
    """Real-ESRGAN's generator; the one for 2x folds four pixels into one first."""

    def __init__(self, scale, blocks):
        super().__init__()
        self.scale = scale
        self.conv_first = nn.Conv2d(12 if scale == 2 else 3, 64, 3, 1, 1)
        self.body = nn.Sequential(*[Trunk() for _ in range(blocks)])
        self.conv_body = nn.Conv2d(64, 64, 3, 1, 1)
        self.conv_up1 = nn.Conv2d(64, 64, 3, 1, 1)
        self.conv_up2 = nn.Conv2d(64, 64, 3, 1, 1)
        self.conv_hr = nn.Conv2d(64, 64, 3, 1, 1)
        self.conv_last = nn.Conv2d(64, 3, 3, 1, 1)

    def forward(self, x):
        if self.scale == 2:
            x = F.pixel_unshuffle(x, 2)
        x = self.conv_first(x)
        x = x + self.conv_body(self.body(x))
        for conv in (self.conv_up1, self.conv_up2):
            x = F.leaky_relu(conv(F.interpolate(x, scale_factor=2, mode="nearest")), 0.2)
        return self.conv_last(F.leaky_relu(self.conv_hr(x), 0.2))


def weights(path, *names):
    state = torch.load(path, map_location="cpu", weights_only=True)
    for name in names:
        if name in state:
            return state[name]
    return state


def export(model, side, target, opset=17):
    """Write `model` for pictures of `side` pixels, at half precision with ordinary numbers at both ends."""
    model.eval()
    sample = torch.rand(1, 3, side, side)
    whole = target.with_suffix(".full.onnx")
    with torch.no_grad():
        expected = model(sample).numpy()
        torch.onnx.export(
            model,
            sample,
            whole,
            input_names=["image"],
            output_names=["output"],
            opset_version=opset,
            dynamo=False,
        )
    compare(whole, sample, expected, 1e-3)
    half = float16.convert_float_to_float16(onnx.load(whole), keep_io_types=True, disable_shape_infer=False)
    onnx.save(half, target)
    compare(target, sample, expected, 2e-2)
    whole.unlink()
    print(f"ok {target.name}: {target.stat().st_size / 1e6:.0f} MB", flush=True)


def compare(path, sample, expected, most):
    options = onnxruntime.SessionOptions()
    options.log_severity_level = 3
    session = onnxruntime.InferenceSession(str(path), options, providers=["CPUExecutionProvider"])
    made = session.run(None, {session.get_inputs()[0].name: sample.numpy()})[0]
    off = float(np.abs(made - expected).mean() / np.abs(expected).mean())
    if off > most:
        raise SystemExit(f"FAIL {path.name}: the result is {off:.1%} away from PyTorch's")


def halve(source, target, sample):
    """The same model at half precision, for one published at full."""
    model = onnx.load(source)
    own = {node.name for node in model.graph.node if node.op_type == "Cast"}
    half = float16.convert_float_to_float16(model, keep_io_types=True, disable_shape_infer=False)
    # Steps of the model that ask for full precision by name are halved as well; the converter leaves them alone.
    for node in half.graph.node:
        if node.name in own:
            for attribute in node.attribute:
                if attribute.name == "to" and attribute.i == onnx.TensorProto.FLOAT:
                    attribute.i = onnx.TensorProto.FLOAT16
    onnx.save(half, target)
    options = onnxruntime.SessionOptions()
    options.log_severity_level = 3
    session = onnxruntime.InferenceSession(str(source), options, providers=["CPUExecutionProvider"])
    compare(target, sample, session.run(None, {session.get_inputs()[0].name: sample.numpy()})[0], 2e-2)
    print(f"ok {target.name}: {target.stat().st_size / 1e6:.0f} MB", flush=True)


def main(source, target):
    """Make every file that isn't in `target` yet."""
    target.mkdir(parents=True, exist_ok=True)
    for name, scale, blocks, side in [
        ("x4plus", 4, 23, 256),
        ("x2plus", 2, 23, 512),
        ("anime", 4, 6, 256),
    ]:
        made = target / f"upscale-{name}.onnx"
        if made.exists():
            continue
        model = Upscaler(scale, blocks)
        model.load_state_dict(weights(source / f"{name}.pth", "params_ema", "params"))
        export(model, side, made)

    if not (target / "denoise.onnx").exists():
        denoiser(source, target / "denoise.onnx")
    if not (target / "colorize.onnx").exists():
        colorizer(source, target / "colorize.onnx")
    if not (target / "matting.onnx").exists():
        halve(source / "vitmatte.onnx", target / "matting.onnx", torch.rand(1, 4, 640, 640))
    for name, part in [("object-see", "vision_encoder"), ("object-point", "prompt_encoder_mask_decoder")]:
        if not (target / f"{name}.onnx").exists():
            # One file instead of a graph and its weights apart.
            onnx.save(onnx.load(source / "sam" / f"{part}_fp16.onnx"), target / f"{name}.onnx")
            print(f"ok {name}.onnx", flush=True)
    for name, file in [("cutout-precise", "birefnet"), ("cutout-fast", "birefnet-lite"), ("inpaint", "lama")]:
        if not (target / f"{name}.onnx").exists():
            shutil.copy(source / f"{file}.onnx", target / f"{name}.onnx")
            print(f"ok {name}.onnx", flush=True)


def denoiser(source, target):
    # The authors' file imports a profiler it uses only when run by itself.
    sys.modules["thop"] = types.SimpleNamespace(profile=None)
    sys.path.insert(0, str(source / "SCUNet"))
    from models.network_scunet import SCUNet

    model = SCUNet(in_nc=3, config=[4, 4, 4, 4, 4, 4, 4], dim=64, input_resolution=512)
    model.load_state_dict(weights(source / "scunet.pth"))
    export(model, 512, target)


def colorizer(source, target):
    # The same here: the toolbox around the model wants OpenCV for training.
    sys.modules["cv2"] = types.SimpleNamespace()
    sys.path.insert(0, str(source / "DDColor"))
    from ddcolor.model import DDColor

    model = DDColor(
        encoder_name="convnext-t",
        decoder_name="MultiScaleColorDecoder",
        input_size=[512, 512],
        num_output_channels=2,
        last_norm="Spectral",
        do_normalize=False,
        num_queries=100,
        num_scales=3,
        dec_layers=9,
    )
    missing = model.load_state_dict(weights(source / "ddcolor.bin", "params"), strict=False)
    left = [key for key in missing.missing_keys if not key.endswith(("mean", "std"))]
    if left:
        raise SystemExit(f"FAIL colorize.onnx: no weights for {left[:5]}")
    export(model, 512, target)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
