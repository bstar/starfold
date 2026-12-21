#!/usr/bin/env python3
"""Check native preview scenes without a display, user session or media device.

Run python3 scripts/test-preview-matrix.py target/release/starfold
Requires adjacent release helpers, ImageMagick 7 and ffmpeg.
"""
import json
import os
from pathlib import Path
import runpy
import socket
import subprocess
import sys
import tempfile
import time
import zipfile


def fixtures(root):
    (root / "00-tree").mkdir()
    (root / "00-tree/branch.txt").write_text("leaf")
    (root / "01.rs").write_text('fn main() { println!("日本語"); }')
    (root / "02.bin").write_bytes(bytes(range(256)))
    (root / "03-link").symlink_to("01.rs")
    photo = root / "04.png"
    subprocess.run(["magick", "-size", "120x80", "xc:lime", photo], check=True)
    make_pdf = runpy.run_path(str(Path(__file__).with_name("bench-previews.py")))["make_pdf"]
    make_pdf(root / "05.pdf", 3)
    for name in ("06.cbz", "07.zip"):
        with zipfile.ZipFile(root / name, "w") as archive:
            archive.write(photo, "page.png")
            archive.writestr("member.bin", bytes(range(256)))
    for name, source in [("08.m4a", "sine=duration=1"), ("09.mp4", "color=lime:s=160x90:d=1")]:
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", source,
                        "-threads", "2", root / name], check=True)
    (root / "10.txt").write_text("final sentinel")


def check(stream):
    def send(**message):
        stream.write(json.dumps(message).encode() + b"\n")
        stream.flush()

    # PORT's surface and static asset path, without a movie player.
    viewport = dict(columns=142, rows=106, width=1425, height=2124, generation=1)
    caps = dict(cell_presentation=False, pointer_precision="cells", pixel_geometry="measured", pixel_mouse=True, keyboard=True, paste=True,
                presentation_ack=True, native_surfaces=True, physical_text=True,
                native_skins=True, native_paths=True, native_gradients=True,
                pixel_layout=True, list_page_v1=True, video=False, video_player=False,
                original_media=False, animated_images=False, image_transport="none")
    send(type="hello", version=1, viewport=viewport, client="matrix", capabilities=caps)
    # Each step waits for the selected preview and its asset before sending a key.
    steps = [
        ("00-tree", "branch.txt", False, "down"),
        ("01.rs", "日本語", False, "down"),
        ("02.bin", "File metadata", False, "down"),
        ("03-link", "→ 01.rs", False, "down"),
        ("04.png", "png ·", True, "down"),
        ("05.pdf", "Page 1", True, "down"),
        ("06.cbz", "page.png", True, "down"),
        ("07.zip", "member.bin", False, "enter"),
        ("member.bin", "Binary data", False, "down"),
        ("page.png", "png ·", True, "backspace"),
        ("07.zip", "member.bin", False, "down"),
        ("08.m4a", "Sample rate", False, "down"),
        ("09.mp4", "Playback unavailable", True, "down"),
        ("10.txt", "final sentinel", False, None),
    ]
    assets = set()
    for index, (name, needle, image, key) in enumerate(steps):
        deadline = time.monotonic() + 8
        last = ""
        while True:
            if time.monotonic() >= deadline:
                raise TimeoutError((index, needle, last))
            try:
                line = stream.readline()
            except TimeoutError as exc:
                raise TimeoutError((index, needle, last[:180])) from exc
            if not line:
                raise EOFError("preview server closed")
            message = json.loads(line)
            if message["type"] == "asset" and message["png"].startswith("iVBOR"):
                assets.add(message["id"])
            if message["type"] != "scene":
                continue
            scene = message["scene"]
            ref = dict(revision=scene["revision"], generation=scene["viewport"]["generation"])
            send(type="presented", **ref)
            components = scene["components"]
            texts = [node["text"] for c in components if c["kind"] == "surface"
                     for node in c["surface"]["nodes"] if "text" in node]
            if "PREVIEW" not in texts:
                continue
            last = " ".join(texts[texts.index("PREVIEW") + 1:])
            images = {c["id"] for c in components if c["kind"] == "image"}
            if (last.startswith(name + " ") and needle in last
                    and bool(images) == image and images <= assets):
                print("OK", last[:75])
                break
        if key:
            send(type="input", id=index + 1, input=dict(kind="key", code=key, modifiers=0), **ref)


def main(binary):
    with tempfile.TemporaryDirectory(prefix="fold-matrix-") as tmp:
        root = Path(tmp)
        files = root / "files"
        files.mkdir()
        fixtures(files)
        env = dict(PATH=os.environ["PATH"], HOME=tmp, STARFOLD_DIR=str(root / "fold"),
                   XDG_RUNTIME_DIR=tmp, STARFOLD_MOVIE_LOOKUP="off", STARFOLD_UPDATE_CHECK="off")
        env["STARFOLD_CONFIG_DIR"] = str(root / "settings")
        (root / "settings").mkdir()
        (root / "settings/config.toml").write_text('[ui]\ntheme="playtronics"\ngraphical_palette="theme"\n')
        path = root / "fold/graphical/probe.sock"
        with subprocess.Popen([binary, "--graphical-server", "probe", "--directory", files],
                              cwd=root, env=env) as server:
            try:
                for _ in range(100):
                    if path.is_socket() or server.poll() is not None:
                        break
                    time.sleep(.05)
                with socket.socket(socket.AF_UNIX) as sock:
                    sock.settimeout(8)
                    sock.connect(str(path))
                    with sock.makefile("rwb") as stream:
                        check(stream)
            finally:
                server.terminate()
                try:
                    server.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    server.kill()


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
