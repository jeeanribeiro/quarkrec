"""Decode an entire take. Optionally verify the five-second synthetic flash fixture."""
import argparse
import array
import json
import pathlib
import subprocess
import sys


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("file", type=pathlib.Path)
    ap.add_argument("--ffprobe", default="ffprobe")
    ap.add_argument("--ffmpeg", default="ffmpeg")
    ap.add_argument("--pulses", action="store_true", help="Only for the Windows synthetic test")
    ap.add_argument("--seconds", type=float)
    args = ap.parse_args()
    meta = json.loads(subprocess.check_output([
        args.ffprobe, "-v", "error", "-of", "json", "-show_streams", "-show_format", args.file
    ]))
    video = next(s for s in meta["streams"] if s["codec_type"] == "video")
    audio = next((s for s in meta["streams"] if s["codec_type"] == "audio"), None)
    duration = float(video.get("duration", meta["format"]["duration"]))
    if video["codec_name"] != "h264" or duration <= 0:
        raise ValueError("Expected H.264 video")
    if args.seconds and abs(duration - args.seconds) > .5:
        raise ValueError(f"Video duration {duration} differs from target {args.seconds}")
    if audio and (audio["codec_name"] != "aac" or audio["sample_rate"] != "48000"):
        raise ValueError("Expected 48 kHz AAC")
    cmd = [args.ffmpeg, "-nostdin", "-v", "error", "-xerror", "-i", args.file]
    subprocess.run([*cmd, "-f", "null", "-"], check=True)
    result = dict(width=video["width"], height=video["height"], seconds=duration,
                  frames=video.get("nb_frames"), bytes=args.file.stat().st_size,
                  audio=audio and audio["codec_name"])
    if args.pulses:
        if not audio or abs(duration - 5) > .1 or video["width"] != 640:
            raise ValueError("Use the five-second synthetic A/V fixture")
        gray = subprocess.check_output([*cmd, "-t", "5.1", "-an", "-vf", "scale=1:1,format=gray",
                                        "-vsync", "0", "-f", "rawvideo", "-"])
        pcm = array.array("h", subprocess.check_output([
            *cmd, "-t", "5.1", "-vn", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"
        ]))
        if sys.byteorder != "little":
            pcm.byteswap()
        flashes = [i for i, x in enumerate(gray) if x > 140]
        if len(flashes) != 4:
            raise ValueError(f"Expected 4 flashes, got {flashes}")
        offsets = []
        for frame in flashes:
            t = frame / 30
            start = int((t - .15) * 48000)
            pulse = next(i for i in range(start, start + 14400) if abs(pcm[i]) > 4000)
            delta = pulse / 48000 + float(audio.get("start_time", 0)) - t - float(video.get("start_time", 0))
            offsets.append(round(delta * 1000, 2))
        result["offset_ms"] = offsets
        if max(map(abs, offsets)) >= 50:
            raise ValueError(f"Audio offset over target {offsets}")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
