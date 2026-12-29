"""Compare the x64 PE icon resources with LifeOS.ico without running the EXEs."""
from pathlib import Path
from struct import error, pack, unpack_from
import sys

SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
RT_ICON, RT_GROUP_ICON = 3, 14


def expected_resources(ico):
    if unpack_from("<HHH", ico) != (0, 1, len(SIZES)):
        raise ValueError("Unexpected ICO header or image count")
    group = bytearray(ico[:6])
    resources = {}
    for index, size in enumerate(SIZES):
        entry = 6 + 16 * index
        width, height, length, offset = unpack_from("<BB6xII", ico, entry)
        if (width or 256, height or 256) != (size, size) or not length or offset + length > len(ico):
            raise ValueError(f"Invalid or missing {size}px ICO entry")
        # A group entry replaces the ICO file offset with a 16-bit resource ID.
        group.extend(ico[entry:entry + 12] + pack("<H", index + 1))
        resources[RT_ICON, index + 1] = ico[offset:offset + length]
    resources[RT_GROUP_ICON, 101] = group
    return resources


def check(exe, expected):
    pe, = unpack_from("<I", exe, 0x3C)
    if exe[:2] != b"MZ" or exe[pe:pe + 4] != b"PE\0\0" or unpack_from("<H", exe, pe + 24)[0] != 0x20B:
        raise ValueError("Expected a PE32+ image")
    count, optional_size = unpack_from("<H12xH", exe, pe + 6)
    sections = pe + 24 + optional_size

    def file_offset(rva):
        for i in range(count):
            start, length, raw = unpack_from("<III", exe, sections + i * 40 + 12)
            if start <= rva < start + length:
                return raw + rva - start
        raise ValueError(f"Unmapped resource address {rva:#x}")

    # PE32+ data directory entry 2 locates the root of the resource tree.
    root = file_offset(unpack_from("<I", exe, pe + 24 + 112 + 2 * 8)[0])
    for (kind, identifier), payload in expected.items():
        directory = root
        for depth, key in enumerate((kind, identifier, 0x0409)):
            named, numbered = unpack_from("<HH", exe, directory + 12)
            for i in range(named, named + numbered):
                name, child = unpack_from("<II", exe, directory + 16 + i * 8)
                if name == key and bool(child & 0x80000000) == (depth < 2):
                    directory = root + (child & 0x7FFFFFFF)
                    break
            else:
                raise ValueError(f"Missing resource type={kind} id={identifier} lang=0x0409")
        address, length = unpack_from("<II", exe, directory)
        offset = file_offset(address)
        if length != len(payload) or exe[offset:offset + length] != payload:
            raise ValueError(f"Resource type={kind} id={identifier} differs from LifeOS.ico")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("Usage: python qa/check-icon.py EXE [EXE ...]")
    path = Path(__file__).resolve().parents[1] / "native/LifeOS.ico"
    try:
        expected = expected_resources(path.read_bytes())
        for path in map(Path, sys.argv[1:]):
            check(path.read_bytes(), expected)
            print(f"{path}: icon group 101 and {len(SIZES)} images match LifeOS.ico")
    except (OSError, ValueError, error) as exc:
        raise SystemExit(f"{path}: {exc}")
