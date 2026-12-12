"""Package a release build made with x86_64-pc-windows-gnu, without installing it."""

import argparse
from hashlib import sha256
from pathlib import Path
import struct
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]


def verify(data, name, subsystem, library):
    """Reject mixed architectures, debug desktop executables and missing DLLs."""
    if len(data) < 64 or data[:2] != b"MZ":
        raise ValueError(f"Missing DOS header in {name}")
    pe = struct.unpack_from("<I", data, 60)[0]
    if pe + 96 > len(data) or data[pe:pe+4] != b"PE\0\0":
        raise ValueError(f"Missing PE header in {name}")
    machine, sections = struct.unpack_from("<HH", data, pe + 4)
    length, flags, magic = struct.unpack_from("<HHH", data, pe + 20)
    actual = struct.unpack_from("<H", data, pe + 24 + 68)[0]
    if machine != 0x8664 or magic != 0x20B or not sections or length < 72:
        raise ValueError(f"Expected x64 PE32+ in {name}")
    if not flags & 2 or bool(flags & 0x2000) != library or actual != subsystem:
        raise ValueError(f"Unexpected PE subsystem or file type in {name}")
    if pe + 24 + length + 40 * sections > len(data):
        raise ValueError(f"Incomplete section table in {name}")
    for i in range(sections):
        size, offset = struct.unpack_from("<II", data, pe + 24 + length + 40 * i + 16)
        if size and offset + size > len(data):
            raise ValueError(f"Truncated section in {name}")


def package(directory, output):
    members = {}
    # Only named binaries are packaged. Ignore build caches and user profiles.
    for name, subsystem, library in [
        ("obobsang.exe", 2, False),
        ("obobsang-cli.exe", 3, False),
        ("WebView2Loader.dll", 3, True),
    ]:
        data = (directory / name).read_bytes()
        verify(data, name, subsystem, library)
        members[name] = data
    members["LICENSE"] = (ROOT / "LICENSE").read_bytes()
    members["README.md"] = (ROOT / "docs/windows.md").read_bytes()
    members["SHA256SUMS"] = "".join(
        f"{sha256(data).hexdigest()}  {name}\n" for name, data in members.items()
    ).encode("ascii")
    with ZipFile(output, "x", compression=ZIP_DEFLATED) as package_file:
        for name, data in members.items():
            package_file.writestr("obobsang/" + name, data)
    with ZipFile(output) as package_file:
        for name, data in members.items():
            if package_file.read("obobsang/" + name) != data:
                raise ValueError(f"Verification failed for {name}")
    print(f"{sha256(output.read_bytes()).hexdigest()}  {output.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    package(args.directory, args.output)
