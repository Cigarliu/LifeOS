"""Extract fixed frames from the synthetic 0.4.5 RenderLab AVC streams.

Only CI uses this tool. No codecs, test video or comparison data are packaged
with the released client. The inputs are the first 13 and 11 access units of
the artificial dual desktop in 84d86605, with its u32 length prefixes removed.
"""
import shutil
import subprocess
from pathlib import Path

def extract():
    try:
        from imageio_ffmpeg import get_ffmpeg_exe
        executable = get_ffmpeg_exe()
    except ImportError:
        executable = shutil.which("ffmpeg")
    root = Path(__file__).parent / "samples"
    for lane, frames in (("left", (0, 1, 10, 12)), ("right", (0, 10))):
        packed = subprocess.check_output([
            executable, "-v", "error", "-f", "h264", "-i", root / (lane + ".avc"),
            "-pix_fmt", "bgra", "-f", "rawvideo", "-",
        ])
        # Keep the matching compressed first picture for the isolated Ask
        # worker. The tool decodes the archive rather than a preview bitmap.
        target = root.parents[1] / "target"
        target.mkdir(exist_ok=True)
        first = subprocess.check_output([
            executable, "-v", "error", "-f", "h264", "-i", root / (lane + ".avc"),
            "-frames:v", "1", "-c:v", "copy", "-f", "h264", "-",
        ])
        (target / f"live-{lane}.avc").write_bytes(first)
        size = 1920 * 1080 * 4
        if len(packed) != (max(frames) + 1) * size:
            raise ValueError("Unexpected RenderLab fixture")
        for i in frames:
            path = root / (lane + (str(i) if i else "") + ".bgra")
            path.write_bytes(packed[i * size:(i + 1) * size])

if __name__ == "__main__":
    extract()
