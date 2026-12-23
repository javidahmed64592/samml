"""Writes a RAR5 archive of stored (uncompressed) files, for SAMML's tests.

    python3 make_rar5.py out.rar root_folder [path ...]

Each path (relative to root_folder) goes in as a file or a folder, named
as given. RARLAB's tools can't be redistributed or run in CI, and a stored
archive is simple enough to write from the format's description:
https://www.rarlab.com/technote.htm
"""

import os
import sys
import zlib


def vint(n):
    out = bytearray()
    while True:
        byte = n & 0x7F
        n >>= 7
        out.append(byte | (0x80 if n else 0))
        if not n:
            return bytes(out)


def block(kind, flags, fields, data_size=None):
    """A header: CRC32, size, then type, flags, [data size] and fields."""
    body = vint(kind) + vint(flags)
    if data_size is not None:
        body += vint(data_size)
    body += fields
    sized = vint(len(body)) + body
    return zlib.crc32(sized).to_bytes(4, "little") + sized


def file_block(name, path):
    stat = os.stat(path)
    is_dir = os.path.isdir(path)
    data = b"" if is_dir else open(path, "rb").read()
    file_flags = 0x0002 | (0x0001 if is_dir else 0x0004)  # mtime, dir or CRC
    fields = vint(file_flags) + vint(len(data)) + vint(stat.st_mode)  # Unix attributes: the whole st_mode
    fields += int(stat.st_mtime).to_bytes(4, "little")
    if not is_dir:
        fields += zlib.crc32(data).to_bytes(4, "little")
    fields += vint(0)  # compression: version 0, stored
    fields += vint(1)  # made on Unix
    encoded = name.encode("utf-8")
    fields += vint(len(encoded)) + encoded
    return block(2, 0x0002, fields, data_size=len(data)) + data


def main():
    out, root, *names = sys.argv[1:]
    archive = b"Rar!\x1a\x07\x01\x00"
    archive += block(1, 0, vint(0))  # main header, no archive flags
    for name in names:
        archive += file_block(name, os.path.join(root, name))
    archive += block(5, 0, vint(0))  # end of archive
    with open(out, "wb") as f:
        f.write(archive)


main()
