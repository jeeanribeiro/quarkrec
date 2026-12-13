"""Kill only a new debug QuarkRec self-test and decode its recoverable fragments."""
import argparse
import hashlib
import os
import pathlib
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--ffmpeg", default="ffmpeg")
parser.add_argument("--ffprobe", default="ffprobe")
args = parser.parse_args()
if os.name != "nt":
    raise SystemExit("This integration test requires Windows Graphics Capture")
exe = pathlib.Path("target/debug/quarkrec.exe").resolve(strict=True)
inspect = pathlib.Path("target/debug/examples/inspect.exe").resolve(strict=True)
for seconds in (1.9, 3.7):
    with tempfile.TemporaryDirectory(prefix="quarkrec-interrupt-") as folder:
        root = pathlib.Path(folder)
        proc = subprocess.Popen([exe], env=dict(os.environ, QUARKREC_WGC_TEST=folder))
        try:
            deadline = time.monotonic() + 14
            while not list(root.glob("*.partial.mp4")):
                if proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("The debug self-test did not start")
                time.sleep(.05)
            time.sleep(seconds)
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
        path, = root.glob("*.partial.mp4")
        before = hashlib.sha256(path.read_bytes()).digest()
        out = root / "recovered.mp4"
        print(f"Interrupted after {seconds} s, {path.stat().st_size} bytes", flush=True)
        subprocess.run([inspect, path, out], check=True)
        if hashlib.sha256(path.read_bytes()).digest() != before:
            raise ValueError("Original was modified")
        subprocess.run([args.ffmpeg, "-v", "error", "-xerror", "-i", out,
                        "-f", "null", "-"], check=True)
        subprocess.run([args.ffprobe, "-v", "error", "-show_entries",
                        "stream=codec_name,duration,width,height", "-of", "csv", out], check=True)
