#!/usr/bin/env python3
"""Bake source GLBs into the directional, fixed-palette atlas used by the mine."""

import argparse
import math
import tempfile
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix, Vector
from PIL import Image, ImageEnhance, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ROOT / "art/ground"
SPRITES = ROOT / "assets/ground"
DIRECTIONS = 8
WALK_FRAMES = 4


def light(name, position, power, color, size):
    data = bpy.data.lights.new(name, "AREA")
    data.energy = power
    data.color = color
    data.shape = "DISK"
    data.size = size
    obj = bpy.data.objects.new(name, data)
    bpy.context.collection.objects.link(obj)
    obj.location = position
    obj.rotation_euler = (-obj.location).to_track_quat("-Z", "Y").to_euler()


def stage(frame_size, scale):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 8
    scene.cycles.use_denoising = True
    scene.render.threads_mode = "FIXED"
    scene.render.threads = 8
    scene.render.resolution_x = scene.render.resolution_y = frame_size * 3
    scene.render.resolution_percentage = 100
    scene.render.film_transparent = True
    scene.render.image_settings.color_mode = "RGBA"
    scene.view_settings.view_transform = "Standard"

    scene.world = bpy.data.worlds.new("Ambient")
    scene.world.use_nodes = True
    scene.world.node_tree.nodes["Background"].inputs[0].default_value = (0.48, 0.55, 0.69, 1)
    scene.world.node_tree.nodes["Background"].inputs[1].default_value = 0.42
    light("Key", (-3, -4, 6), 730, (1.0, 0.87, 0.71), 4.0)
    light("Fill", (3, 1, 4), 520, (0.65, 0.8, 1.0), 3.0)

    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    bpy.context.collection.objects.link(camera)
    target = Vector((0, 0, 0.36))
    camera.location = target + Vector((0, -2.6, 4.9))
    camera.rotation_euler = (target - camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.type = "ORTHO"
    camera.data.ortho_scale = scale
    scene.camera = camera
    return scene


def import_mesh(name):
    bpy.ops.import_scene.gltf(filepath=str(SOURCES / f"{name}.glb"))
    meshes = [obj for obj in bpy.context.selected_objects if obj.type == "MESH"]
    if len(meshes) != 1:
        raise ValueError(f"Expected one mesh in {name}.glb, got {len(meshes)}")
    mesh = meshes[0]
    mesh.data.transform(mesh.matrix_world)
    mesh.matrix_world = Matrix.Identity(4)
    mesh.rotation_mode = "XYZ"
    coordinates = np.empty(len(mesh.data.vertices) * 3, dtype=np.float32)
    mesh.data.vertices.foreach_get("co", coordinates)
    coordinates = coordinates.reshape((-1, 3))
    lo, hi = coordinates.min(axis=0), coordinates.max(axis=0)
    origin = (lo + hi) / 2
    origin[2] = lo[2]
    coordinates = (coordinates - origin) / (hi - lo).max()
    return mesh, coordinates


def pose(mesh, base, name, frame):
    vertices = base.copy()
    if frame > 0:
        phase = math.tau * (frame - 1) / WALK_FRAMES + math.pi / 4
        weight = np.clip(1 - base[:, 2] / (0.50 if name == "pilot" else 0.30), 0, 1)
        side = np.clip(base[:, 0] / 0.066, -1, 1)
        if name == "robot":
            side *= np.clip(base[:, 1] / 0.18, -1, 1)
        stride = np.sin(phase) * side
        lift = np.maximum(np.cos(phase) * side, 0)
        vertices[:, 1] += weight * stride * (0.14 if name == "pilot" else 0.10)
        vertices[:, 2] += weight * lift * 0.056
        vertices[:, 2] += (1 - weight) * 0.018 * abs(math.sin(phase))
    mesh.data.vertices.foreach_set("co", vertices.ravel())
    mesh.data.update()


def pixelate(image, size):
    image = image.resize((size, size), Image.Resampling.BOX)
    alpha = image.getchannel("A").point(lambda value: 255 if value >= 102 else 0)
    outline = alpha.filter(ImageFilter.MaxFilter(3))
    rgba = Image.new("RGBA", alpha.size, (36, 31, 41))
    rgba.putalpha(outline)
    body = ImageEnhance.Contrast(image.convert("RGB")).enhance(1.13)
    body = ImageEnhance.Color(body).enhance(1.18)
    body.putalpha(alpha)
    rgba.alpha_composite(body)
    return rgba


def palette_atlas(atlas, colors):
    # Form the palette from opaque pixels so the background never takes a slot.
    pixels = np.asarray(atlas)
    opaque = pixels[pixels[:, :, 3] > 0][:, :3]
    if not len(opaque):
        raise ValueError("The sprite atlas is empty")
    color_strip = Image.fromarray(opaque.reshape(1, -1, 3))
    reference = color_strip.quantize(colors=colors, dither=Image.Dither.NONE)
    quantized = atlas.convert("RGB").quantize(palette=reference, dither=Image.Dither.NONE).convert("RGBA")
    quantized.putalpha(atlas.getchannel("A"))
    return quantized


def bake(name, output, preview):
    gate = name == "gate"
    frame_size = 96 if gate else 48
    columns = 4 if gate else DIRECTIONS
    rows = 1 if gate or preview else WALK_FRAMES + 1
    scene = stage(frame_size, 1.25 if gate else (1.23 if name == "pilot" else 1.35))
    mesh, base = import_mesh(name)
    atlas = Image.new("RGBA", (frame_size * columns, frame_size * rows))
    with tempfile.TemporaryDirectory(prefix="ground-bake-") as directory:
        scene.render.filepath = str(Path(directory) / "frame.png")
        for row in range(rows):
            pose(mesh, base, name, row)
            for column in range(columns):
                if gate:
                    angle = -column * math.pi / 2
                else:
                    angle = math.pi / 2 - column * math.tau / DIRECTIONS
                mesh.rotation_euler.z = angle
                bpy.context.view_layer.update()
                bpy.ops.render.render(write_still=True)
                with Image.open(scene.render.filepath) as image:
                    frame = pixelate(image.convert("RGBA"), frame_size)
                atlas.paste(frame, (column * frame_size, row * frame_size))

    palette_atlas(atlas, 42 if gate else 34).save(output / f"{name}.png", optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("models", nargs="*", choices=["pilot", "robot", "gate"])
    parser.add_argument("--output", type=Path, default=SPRITES)
    parser.add_argument("--preview", action="store_true", help="Render just the idle row")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for name in args.models or ("pilot", "robot", "gate"):
        bake(name, args.output, args.preview)


if __name__ == "__main__":
    main()
