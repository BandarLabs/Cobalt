"""Read local Kobo uImages and prepare the experimental Mark 6 boot probe."""

import hashlib
import re
import struct
import sys
import zipfile
import zlib
from pathlib import Path

MAX_IMAGE = 8 << 20


def gunzip(data, start, limit):
    decoder = zlib.decompressobj(31)
    result = decoder.decompress(data[start:], limit)
    if not decoder.eof:
        raise ValueError("oversize or incomplete embedded gzip stream")
    return result


def inspect_image(name, data):
    # The U-Boot header and payload each have a CRC. These checks detect
    # damage and wrong formats, not publisher authenticity.
    header = data[:64]
    magic, crc, _, size, load, entry, payload_crc, os_id, arch, kind, compression = (
        struct.unpack(">7I4B", header[:32])
    )
    if (
        (magic, os_id, arch, kind, compression) != (0x27051956, 5, 2, 2, 0)
        or len(data) != 64 + size
        or zlib.crc32(header[:4] + bytes(4) + header[8:]) != crc
        or zlib.crc32(data[64:]) != payload_crc
        or data[100:104] != bytes.fromhex("18286f01")
    ):
        raise ValueError(f"invalid ARM Linux uImage: {name}")
    image = gunzip(data, data.index(b"\x1f\x8b\x08", 64), 32 << 20)
    version = re.search(rb"Linux version ([-a-zA-Z0-9.+_]+)", image)
    if not version:
        raise ValueError(f"missing kernel release: {name}")
    config = gunzip(image, image.index(b"IKCFG_ST") + 8, 2 << 20)
    flags = dict(re.findall(rb"^CONFIG_(\w+)=([ym])$", config, re.M))
    for flag in re.findall(rb"^# CONFIG_(\w+) is not set$", config, re.M):
        flags[flag] = b"n"
    keys = b"MACH_MX50_RDP MACH_MX6SL_NTX MACH_MX6Q_SABRELITE BLK_DEV_INITRD NAMESPACES WLAN BT TUN".split()
    features = " ".join(f"{k.decode()}={flags.get(k,b'?').decode()}" for k in keys)
    print(
        name,
        version[1].decode(),
        hashlib.sha256(data).hexdigest(),
        features,
        flush=True,
    )
    return load, entry, flags


def inspect_update(path):
    with zipfile.ZipFile(path) as update:
        kernels = [
            m
            for m in update.infolist()
            if re.fullmatch(r"upgrade/(mx50|mx6sl)-ntx/uImage-[A-Za-z0-9]+", m.filename)
        ]
        if not kernels:
            raise ValueError("no Mark 5 or Mark 6 kernel images")
        for member in kernels:
            if member.file_size > MAX_IMAGE:
                raise ValueError("unexpected kernel size")
            inspect_image(member.filename, update.read(member))


def tag(number, payload):
    payload += bytes(-len(payload) % 4)
    return struct.pack("<II", 2 + len(payload) // 4, number) + payload


def ntx_boot(work, kernel, archive):
    """Use the NTX board ID on QEMU's different i.MX6Q machine."""
    with kernel.open("rb") as source:
        data = source.read(MAX_IMAGE + 1)
    if len(data) > MAX_IMAGE:
        raise ValueError("unexpected kernel size")
    load, entry, flags = inspect_image(kernel.name, data)
    if (load, entry) != (0x10008000, 0x10008000) or any(
        flags.get(k) != b"y" for k in (b"MACH_MX6SL_NTX", b"BLK_DEV_INITRD")
    ):
        raise ValueError("requires a Mark 6 NTX kernel with external initrd support")

    # ARM boot ABI. mov r0,#0 then load r1 (machine), r2 (tags) and pc
    # from the three literal words directly after these four instructions.
    start = struct.pack(
        "<7I", 0xE3A00000, 0xE59F1004, 0xE59F2004, 0xE59FF004, 4308, 0x10000100, entry
    )
    cmdline = (
        b"console=ttymxc0,115200 rdinit=/init init=/init keep_bootcon "
        b"earlyprintk initcall_debug ignore_loglevel loglevel=8 panic=1 "
        b"hwcfg_p=0x2ffff000 hwcfg_sz=512\0"
    )
    tags = (
        tag(0x54410001, struct.pack("<III", 1, 4096, 0))
        + tag(0x54410002, struct.pack("<II", 512 << 20, 0x10000000))
        + tag(0x54420005, struct.pack("<II", 0x18000000, archive.stat().st_size))
        + tag(0x54410009, cmdline)
        + bytes(8)
    )
    # Synthetic placeholder only. No reader-specific hardware or owner data.
    hwcfg = b"HW CONFIG v2.7\x00\x3f".ljust(512, b"\0")
    args = ["-M", "sabrelite", "-m", "512M", "-smp", "1"]
    for name, address, content in [
        ("start", 0x10000000, start),
        ("tags", 0x10000100, tags),
        ("uImage", load - 64, data),
        ("hwcfg", 0x2FFFF000, hwcfg),
        (archive.name, 0x18000000, None),
    ]:
        if content is not None:
            (work / name).write_bytes(content)
        path = str(work / name).replace(",", ",,")
        cpu = ",cpu-num=0" if name == "start" else ""
        args.extend(
            ["-device", f"loader,file={path},force-raw=on,addr={address:#x}{cpu}"]
        )
    return args


if __name__ == "__main__":
    if len(sys.argv) == 1:
        raise SystemExit("usage: python3 kobo_kernel.py UPDATE.zip ...")
    for filename in sys.argv[1:]:
        inspect_update(Path(filename))
