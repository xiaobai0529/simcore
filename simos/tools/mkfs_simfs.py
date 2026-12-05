#!/usr/bin/env python3
# SPDX-License-Identifier: MulanPSL-2.0 OR Apache-2.0
"""
mkfs_simfs.py — Deterministic 512B-Sector SimFS Disk Image Builder & Validator.

Part of SimOS v1.0 on the SimCore RISC-V Full-System Simulator Platform.
Zero external dependencies (Python 3 standard library only).

On-Disk Layout (Little-Endian, 512-Byte Sectors for VirtIO-MMIO v2 Block @ 0x1000_1000):
  - Sector 0 (0x0000..0x01FF): Superblock (512 bytes)
      +0x00  magic              u32     0x53494D46 ("SIMF")
      +0x04  version            u32     1
      +0x08  total_sectors      u32     Total 512B sectors in image (>= 2, default >= 128)
      +0x0C  inode_count        u32     Active entries in Sector 1 (0..=8)
      +0x10  sector_size        u32     512
      +0x14  inode_table_sector u32     1
      +0x18  data_start_sector  u32     2
      +0x1C  max_inodes         u32     8
      +0x20  volume_label       u8[16]  NUL-padded ASCII/UTF-8 label (default "SIMOS_SIMFS_V1")
      +0x30  used_sectors       u32     2 + sum(inode.sector_count)
      +0x34  superblock_crc32   u32     IEEE 802.3 CRC-32 over bytes [0x00..0x34)
      +0x38  reserved           u8[456] Zero-filled (0x00)

  - Sector 1 (0x0200..0x03FF): Inode Table (8 x 64-byte entries = 512 bytes)
      +0x00  name               u8[32]  NUL-terminated, NUL-padded UTF-8 filename (<= 31 B)
      +0x20  start_sector       u32     Starting 512B sector index (>= 2)
      +0x24  size_bytes         u32     Exact logical file length in bytes
      +0x28  crc32              u32     IEEE 802.3 CRC-32 over exact file payload bytes
      +0x2C  sector_count       u32     Allocated 512B sectors = ceil(size_bytes / 512)
      +0x30  flags              u32     Bitmask (0x1=VALID, 0x2=EXEC, 0x4=TEXT)
      +0x34  reserved           u8[12]  Zero-filled (0x00)

  - Sector 2+ (0x0400..): Contiguous File Data Blocks
      Each file payload starts on a 512B sector boundary; tail bytes in the final
      occupied sector and all unallocated trailing sectors are deterministically 0x00.
"""

import sys

sys.dont_write_bytecode = True

import argparse
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import struct
import tempfile
from typing import Dict, List, Optional, Sequence, Tuple
import zlib

SECTOR_SIZE: int = 512
SIMFS_MAGIC: int = 0x53494D46  # "SIMF"
SIMFS_VERSION: int = 1

SUPERBLOCK_SECTOR: int = 0
INODE_TABLE_SECTOR: int = 1
DATA_START_SECTOR: int = 2

INODE_ENTRY_SIZE: int = 64
MAX_INODES: int = SECTOR_SIZE // INODE_ENTRY_SIZE  # 8 entries per 512B sector
MAX_NAME_BYTES: int = 31
DEFAULT_MIN_SECTORS: int = 128  # 64 KiB default VirtIO-Blk capacity
DEFAULT_LABEL: str = "SIMOS_SIMFS_V1"

INODE_F_VALID: int = 0x01
INODE_F_EXEC: int = 0x02
INODE_F_TEXT: int = 0x04

SUPERBLOCK_CORE_FMT: str = "<IIIIIIII16sI"  # 52 bytes (0x00..0x34)
SUPERBLOCK_FULL_FMT: str = "<IIIIIIII16sII456s"  # 512 bytes
INODE_FMT: str = "<32sIIIII12s"  # 64 bytes

EXEC_SUFFIXES = {".elf", ".s", ".asm", ".sc", ".sh"}


def _build_crc32_table() -> Tuple[int, ...]:
    """Builds the standard IEEE 802.3 reflected CRC-32 lookup table (0xEDB88320)."""
    table: List[int] = []
    for i in range(256):
        crc = i
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ 0xEDB88320
            else:
                crc >>= 1
        table.append(crc & 0xFFFFFFFF)
    return tuple(table)


_CRC32_TABLE: Tuple[int, ...] = _build_crc32_table()


def crc32_ieee(data: bytes) -> int:
    """Computes unsigned 32-bit IEEE 802.3 CRC-32 deterministically in pure Python."""
    crc = 0xFFFFFFFF
    table = _CRC32_TABLE
    for b in data:
        crc = table[(crc ^ b) & 0xFF] ^ (crc >> 8)
    return (crc ^ 0xFFFFFFFF) & 0xFFFFFFFF


class SimFsError(ValueError):
    """Raised when SimFS image construction or verification detects an invariant violation."""


@dataclass(frozen=True)
class SimFsSuperblock:
    """Parsed or constructed Sector 0 Superblock metadata."""

    magic: int
    version: int
    total_sectors: int
    inode_count: int
    sector_size: int
    inode_table_sector: int
    data_start_sector: int
    max_inodes: int
    volume_label: str
    used_sectors: int
    superblock_crc32: int


@dataclass(frozen=True)
class SimFsInode:
    """Parsed or constructed 64-byte Sector 1 Inode entry."""

    index: int
    name: str
    start_sector: int
    size_bytes: int
    crc32: int
    sector_count: int
    flags: int


@dataclass(frozen=True)
class SimFsVerificationReport:
    """Complete structural and cryptographic verification summary for a SimFS image."""

    image_bytes: int
    sha256_hex: str
    superblock: SimFsSuperblock
    inodes: Tuple[SimFsInode, ...]

    def to_dict(self) -> Dict[str, object]:
        return {
            "valid": True,
            "image_bytes": self.image_bytes,
            "sha256": self.sha256_hex,
            "superblock": {
                "magic_hex": f"0x{self.superblock.magic:08X}",
                "magic_ascii": "SIMF",
                "version": self.superblock.version,
                "total_sectors": self.superblock.total_sectors,
                "inode_count": self.superblock.inode_count,
                "sector_size": self.superblock.sector_size,
                "inode_table_sector": self.superblock.inode_table_sector,
                "data_start_sector": self.superblock.data_start_sector,
                "max_inodes": self.superblock.max_inodes,
                "volume_label": self.superblock.volume_label,
                "used_sectors": self.superblock.used_sectors,
                "superblock_crc32_hex": f"0x{self.superblock.superblock_crc32:08X}",
            },
            "inodes": [
                {
                    "index": ino.index,
                    "name": ino.name,
                    "start_sector": ino.start_sector,
                    "size_bytes": ino.size_bytes,
                    "sector_count": ino.sector_count,
                    "crc32_hex": f"0x{ino.crc32:08X}",
                    "flags_hex": f"0x{ino.flags:02X}",
                }
                for ino in self.inodes
            ],
        }


def _encode_fixed_cstring(text: str, field_len: int, field_desc: str) -> bytes:
    """Encodes an ASCII/UTF-8 identifier into a NUL-terminated, zero-padded fixed byte array."""
    if not text:
        raise SimFsError(f"{field_desc} must not be empty")
    if "\x00" in text:
        raise SimFsError(f"{field_desc} contains embedded NUL byte: {text!r}")
    raw = text.encode("utf-8")
    max_content = field_len - 1
    if len(raw) > max_content:
        raise SimFsError(
            f"{field_desc} '{text}' is {len(raw)} bytes (exceeds {max_content}-byte limit)"
        )
    return raw + b"\x00" * (field_len - len(raw))


def _decode_fixed_cstring(raw: bytes, field_desc: str) -> str:
    """Decodes a NUL-terminated fixed byte array and verifies deterministic zero-padding."""
    nul_pos = raw.find(b"\x00")
    if nul_pos < 0:
        raise SimFsError(f"{field_desc} is missing NUL terminator")
    head = raw[:nul_pos]
    tail = raw[nul_pos:]
    if any(b != 0 for b in tail):
        raise SimFsError(f"{field_desc} has non-zero garbage bytes after NUL terminator")
    try:
        return head.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise SimFsError(f"{field_desc} is not valid UTF-8: {exc}") from exc


def _infer_inode_flags(name: str, payload: bytes) -> int:
    flags = INODE_F_VALID
    suffix = Path(name).suffix.lower()
    if suffix in EXEC_SUFFIXES:
        flags |= INODE_F_EXEC
    try:
        payload.decode("utf-8")
        flags |= INODE_F_TEXT
    except UnicodeDecodeError:
        pass
    return flags


def _validate_simfs_filename(name: str) -> None:
    if not name or name in {".", ".."}:
        raise SimFsError(f"Invalid SimFS filename: {name!r}")
    if "/" in name or "\\" in name:
        raise SimFsError(
            f"SimFS v1 uses a flat root inode table; path separators not allowed in '{name}'"
        )
    _encode_fixed_cstring(name, 32, "Inode filename")


def build_simfs_image(
    files: Sequence[Tuple[str, bytes]],
    total_sectors: Optional[int] = None,
    volume_label: str = DEFAULT_LABEL,
) -> bytes:
    """
    Constructs a 100% deterministic SimFS v1 disk image in memory from `(name, bytes)` pairs.

    Raises `SimFsError` if constraints (max 8 inodes, name length <= 31B, unique names,
    or sector capacity) are violated.
    """
    if len(files) > MAX_INODES:
        raise SimFsError(
            f"SimFS Sector 1 Inode Table holds at most {MAX_INODES} files, got {len(files)}"
        )

    seen_names = set()
    for name, _ in files:
        _validate_simfs_filename(name)
        if name in seen_names:
            raise SimFsError(f"Duplicate filename in SimFS image: '{name}'")
        seen_names.add(name)

    label_bytes = _encode_fixed_cstring(volume_label, 16, "Volume label")

    next_sector = DATA_START_SECTOR
    inode_blobs: List[bytes] = []
    data_chunks: List[bytes] = []

    for name, payload in files:
        if not isinstance(payload, (bytes, bytearray, memoryview)):
            raise SimFsError(f"Payload for '{name}' must be bytes-like")
        raw_data = bytes(payload)
        size_bytes = len(raw_data)
        sector_count = (size_bytes + SECTOR_SIZE - 1) // SECTOR_SIZE if size_bytes > 0 else 0
        start_sector = next_sector
        file_crc = crc32_ieee(raw_data)
        flags = _infer_inode_flags(name, raw_data)
        name_field = _encode_fixed_cstring(name, 32, "Inode filename")

        inode_packed = struct.pack(
            INODE_FMT,
            name_field,
            start_sector,
            size_bytes,
            file_crc,
            sector_count,
            flags,
            b"\x00" * 12,
        )
        inode_blobs.append(inode_packed)

        if sector_count > 0:
            padded_len = sector_count * SECTOR_SIZE
            data_chunks.append(raw_data + b"\x00" * (padded_len - size_bytes))
            next_sector += sector_count

    used_sectors = next_sector
    if total_sectors is None:
        final_total_sectors = max(DEFAULT_MIN_SECTORS, used_sectors)
    else:
        if total_sectors < DATA_START_SECTOR:
            raise SimFsError(
                f"total_sectors ({total_sectors}) must be >= {DATA_START_SECTOR}"
            )
        if total_sectors < used_sectors:
            raise SimFsError(
                f"Image requires {used_sectors} sectors for metadata + files, "
                f"but --sectors specified {total_sectors}"
            )
        final_total_sectors = total_sectors

    while len(inode_blobs) < MAX_INODES:
        inode_blobs.append(b"\x00" * INODE_ENTRY_SIZE)
    sector1_inode_table = b"".join(inode_blobs)
    assert len(sector1_inode_table) == SECTOR_SIZE

    sb_core = struct.pack(
        SUPERBLOCK_CORE_FMT,
        SIMFS_MAGIC,
        SIMFS_VERSION,
        final_total_sectors,
        len(files),
        SECTOR_SIZE,
        INODE_TABLE_SECTOR,
        DATA_START_SECTOR,
        MAX_INODES,
        label_bytes,
        used_sectors,
    )
    sb_crc = crc32_ieee(sb_core)
    sector0_superblock = struct.pack(
        SUPERBLOCK_FULL_FMT,
        SIMFS_MAGIC,
        SIMFS_VERSION,
        final_total_sectors,
        len(files),
        SECTOR_SIZE,
        INODE_TABLE_SECTOR,
        DATA_START_SECTOR,
        MAX_INODES,
        label_bytes,
        used_sectors,
        sb_crc,
        b"\x00" * 456,
    )
    assert len(sector0_superblock) == SECTOR_SIZE

    free_sectors = final_total_sectors - used_sectors
    image = (
        sector0_superblock
        + sector1_inode_table
        + b"".join(data_chunks)
        + (b"\x00" * (free_sectors * SECTOR_SIZE))
    )
    assert len(image) == final_total_sectors * SECTOR_SIZE
    return image


def verify_simfs_bytes(image: bytes) -> SimFsVerificationReport:
    """
    Rigorously validates a raw SimFS v1 disk image buffer.

    Checks sector alignment, Sector 0 Superblock magic/version/geometry/CRC-32/padding,
    Sector 1 Inode Table 64B entries, non-overlapping contiguous data block allocation,
    exact payload IEEE CRC-32 checksums, and zeroed slack/unused regions.
    """
    if len(image) < DATA_START_SECTOR * SECTOR_SIZE:
        raise SimFsError(
            f"Image too small ({len(image)} bytes); minimum valid SimFS image is "
            f"{DATA_START_SECTOR * SECTOR_SIZE} bytes (2 sectors)"
        )
    if len(image) % SECTOR_SIZE != 0:
        raise SimFsError(
            f"Image size ({len(image)} bytes) is not a multiple of {SECTOR_SIZE}-byte sector size"
        )

    actual_sectors = len(image) // SECTOR_SIZE

    sb_raw = image[0:SECTOR_SIZE]
    (
        magic,
        version,
        total_sectors,
        inode_count,
        sector_size,
        inode_table_sector,
        data_start_sector,
        max_inodes,
        label_raw,
        used_sectors,
        sb_crc,
        sb_reserved,
    ) = struct.unpack(SUPERBLOCK_FULL_FMT, sb_raw)

    if magic != SIMFS_MAGIC:
        raise SimFsError(
            f"Superblock magic mismatch: expected 0x{SIMFS_MAGIC:08X} ('SIMF'), got 0x{magic:08X}"
        )
    if version != SIMFS_VERSION:
        raise SimFsError(
            f"Unsupported SimFS version: expected {SIMFS_VERSION}, got {version}"
        )
    if sector_size != SECTOR_SIZE:
        raise SimFsError(
            f"Superblock sector_size mismatch: expected {SECTOR_SIZE}, got {sector_size}"
        )
    if inode_table_sector != INODE_TABLE_SECTOR:
        raise SimFsError(
            f"Superblock inode_table_sector mismatch: expected {INODE_TABLE_SECTOR}, got {inode_table_sector}"
        )
    if data_start_sector != DATA_START_SECTOR:
        raise SimFsError(
            f"Superblock data_start_sector mismatch: expected {DATA_START_SECTOR}, got {data_start_sector}"
        )
    if max_inodes != MAX_INODES:
        raise SimFsError(
            f"Superblock max_inodes mismatch: expected {MAX_INODES}, got {max_inodes}"
        )
    if total_sectors != actual_sectors:
        raise SimFsError(
            f"Superblock total_sectors ({total_sectors}) != image sector count ({actual_sectors})"
        )
    if inode_count > MAX_INODES:
        raise SimFsError(
            f"Superblock inode_count ({inode_count}) exceeds max_inodes ({MAX_INODES})"
        )

    expected_sb_crc = crc32_ieee(sb_raw[:0x34])
    if sb_crc != expected_sb_crc:
        raise SimFsError(
            f"Superblock CRC-32 mismatch: stored 0x{sb_crc:08X} != computed 0x{expected_sb_crc:08X}"
        )
    if any(b != 0 for b in sb_reserved):
        raise SimFsError("Superblock reserved area [0x38..0x200) contains non-zero bytes")

    volume_label = _decode_fixed_cstring(label_raw, "Superblock volume_label")
    if not volume_label:
        raise SimFsError("Superblock volume_label is empty")

    superblock = SimFsSuperblock(
        magic=magic,
        version=version,
        total_sectors=total_sectors,
        inode_count=inode_count,
        sector_size=sector_size,
        inode_table_sector=inode_table_sector,
        data_start_sector=data_start_sector,
        max_inodes=max_inodes,
        volume_label=volume_label,
        used_sectors=used_sectors,
        superblock_crc32=sb_crc,
    )

    inode_table_raw = image[SECTOR_SIZE : 2 * SECTOR_SIZE]
    parsed_inodes: List[SimFsInode] = []
    seen_names = set()
    expected_next_sector = DATA_START_SECTOR

    for idx in range(MAX_INODES):
        entry_off = idx * INODE_ENTRY_SIZE
        entry_raw = inode_table_raw[entry_off : entry_off + INODE_ENTRY_SIZE]

        if idx >= inode_count:
            if any(b != 0 for b in entry_raw):
                raise SimFsError(
                    f"Unused inode slot #{idx} (>= inode_count={inode_count}) is not zero-filled"
                )
            continue

        (
            name_raw,
            start_sector,
            size_bytes,
            stored_crc,
            sector_count,
            flags,
            ino_reserved,
        ) = struct.unpack(INODE_FMT, entry_raw)

        name = _decode_fixed_cstring(name_raw, f"Inode #{idx} name")
        _validate_simfs_filename(name)
        if name in seen_names:
            raise SimFsError(f"Duplicate filename '{name}' in Inode #{idx}")
        seen_names.add(name)

        if (flags & INODE_F_VALID) == 0:
            raise SimFsError(f"Active Inode #{idx} ('{name}') is missing INODE_F_VALID bit")
        if any(b != 0 for b in ino_reserved):
            raise SimFsError(f"Inode #{idx} ('{name}') reserved tail is not zero-filled")

        expected_sectors = (size_bytes + SECTOR_SIZE - 1) // SECTOR_SIZE if size_bytes > 0 else 0
        if sector_count != expected_sectors:
            raise SimFsError(
                f"Inode #{idx} ('{name}') sector_count={sector_count} != ceil({size_bytes}/512)={expected_sectors}"
            )
        if start_sector < DATA_START_SECTOR:
            raise SimFsError(
                f"Inode #{idx} ('{name}') start_sector={start_sector} overlaps metadata (< {DATA_START_SECTOR})"
            )
        if start_sector != expected_next_sector:
            raise SimFsError(
                f"Inode #{idx} ('{name}') start_sector={start_sector} breaks contiguous layout "
                f"(expected {expected_next_sector})"
            )
        end_sector = start_sector + sector_count
        if end_sector > total_sectors:
            raise SimFsError(
                f"Inode #{idx} ('{name}') sectors [{start_sector}..{end_sector}) exceed "
                f"total_sectors={total_sectors}"
            )

        byte_start = start_sector * SECTOR_SIZE
        byte_end = byte_start + size_bytes
        payload = image[byte_start:byte_end]
        computed_crc = crc32_ieee(payload)
        if computed_crc != stored_crc:
            raise SimFsError(
                f"Inode #{idx} ('{name}') payload CRC-32 mismatch: "
                f"stored 0x{stored_crc:08X} != computed 0x{computed_crc:08X}"
            )

        if sector_count > 0:
            sector_tail_end = end_sector * SECTOR_SIZE
            tail_padding = image[byte_end:sector_tail_end]
            if any(b != 0 for b in tail_padding):
                raise SimFsError(
                    f"Inode #{idx} ('{name}') has non-zero slack bytes in final sector padding"
                )

        expected_next_sector = end_sector
        parsed_inodes.append(
            SimFsInode(
                index=idx,
                name=name,
                start_sector=start_sector,
                size_bytes=size_bytes,
                crc32=stored_crc,
                sector_count=sector_count,
                flags=flags,
            )
        )

    if used_sectors != expected_next_sector:
        raise SimFsError(
            f"Superblock used_sectors ({used_sectors}) != computed end sector ({expected_next_sector})"
        )

    sha256_hex = hashlib.sha256(image).hexdigest()
    return SimFsVerificationReport(
        image_bytes=len(image),
        sha256_hex=sha256_hex,
        superblock=superblock,
        inodes=tuple(parsed_inodes),
    )


def verify_simfs_file(img_path: Path) -> SimFsVerificationReport:
    """Reads `img_path` from disk and verifies all SimFS v1 invariants."""
    if not img_path.is_file():
        raise SimFsError(f"SimFS image file not found: '{img_path}'")
    return verify_simfs_bytes(img_path.read_bytes())


def extract_simfs_files(image: bytes) -> List[Tuple[SimFsInode, bytes]]:
    """Verifies `image` and returns `(SimFsInode, payload_bytes)` for every active inode."""
    report = verify_simfs_bytes(image)
    extracted: List[Tuple[SimFsInode, bytes]] = []
    for ino in report.inodes:
        start = ino.start_sector * SECTOR_SIZE
        end = start + ino.size_bytes
        extracted.append((ino, image[start:end]))
    return extracted


def format_report_table(report: SimFsVerificationReport, source_label: str) -> str:
    """Formats a human-readable summary of a verified SimFS image."""
    sb = report.superblock
    lines = [
        f"[SimFS v{sb.version}] Image: {source_label}",
        f"  Magic        : 0x{sb.magic:08X} (\"SIMF\")  |  Label        : {sb.volume_label}",
        f"  Geometry     : {sb.total_sectors} sectors x {sb.sector_size} B = {report.image_bytes} B "
        f"(used: {sb.used_sectors}/{sb.total_sectors} sectors)",
        f"  Inode Table  : Sector {sb.inode_table_sector} ({sb.inode_count}/{sb.max_inodes} active 64B entries)  |  "
        f"Data Start : Sector {sb.data_start_sector}",
        f"  SB CRC-32    : 0x{sb.superblock_crc32:08X}  |  Image SHA-256 : {report.sha256_hex[:16]}...",
        "  ------------------------------------------------------------------------------",
        "  IDX  NAME                             START_SEC  SECTORS  SIZE_BYTES  CRC32",
        "  ------------------------------------------------------------------------------",
    ]
    if not report.inodes:
        lines.append("  (empty filesystem — 0 files)")
    else:
        for ino in report.inodes:
            lines.append(
                f"  [{ino.index}]  {ino.name:<31}  {ino.start_sector:>9}  "
                f"{ino.sector_count:>7}  {ino.size_bytes:>10}  0x{ino.crc32:08X}"
            )
    lines.append("  ------------------------------------------------------------------------------")
    return "\n".join(lines)


def _collect_input_files(
    positional_files: Sequence[str],
    add_specs: Sequence[str],
    input_dir: Optional[str],
) -> List[Tuple[str, bytes]]:
    collected: List[Tuple[str, bytes]] = []

    if input_dir is not None:
        dir_path = Path(input_dir)
        if not dir_path.is_dir():
            raise SimFsError(f"--dir path is not a directory: '{input_dir}'")
        for child in sorted(dir_path.iterdir(), key=lambda p: p.name):
            if child.is_file() and not child.name.startswith("."):
                collected.append((child.name, child.read_bytes()))

    for spec in add_specs:
        if ":" in spec and not (len(spec) >= 3 and spec[1] == ":" and spec[2] in ("/", "\\")):
            host_s, guest_name = spec.rsplit(":", 1)
        elif spec.count(":") >= 2:
            host_s, guest_name = spec.rsplit(":", 1)
        else:
            host_s = spec
            guest_name = Path(spec).name
        host_p = Path(host_s)
        if not host_p.is_file():
            raise SimFsError(f"Input file not found: '{host_s}'")
        collected.append((guest_name, host_p.read_bytes()))

    for file_s in positional_files:
        host_p = Path(file_s)
        if not host_p.is_file():
            raise SimFsError(f"Input file not found: '{file_s}'")
        collected.append((host_p.name, host_p.read_bytes()))

    return collected


def run_selftest() -> int:
    """Runs the built-in deterministic unit & round-trip self-test suite."""
    # Suite 1: IEEE 802.3 CRC-32 golden vector & stdlib zlib equivalence
    golden_vec = b"123456789"
    assert crc32_ieee(golden_vec) == 0xCBF43926, "IEEE 802.3 CRC-32 standard vector failed"
    for sample in [b"", b"SIMF", b"\x00" * 512, bytes(range(256)) * 5]:
        assert crc32_ieee(sample) == (zlib.crc32(sample) & 0xFFFFFFFF), "CRC-32 stdlib mismatch"

    # Suite 2: Struct layout exact byte sizes & RV64 natural alignment checks
    assert struct.calcsize(SUPERBLOCK_FULL_FMT) == SECTOR_SIZE == 512
    assert struct.calcsize(INODE_FMT) == INODE_ENTRY_SIZE == 64
    assert MAX_INODES * INODE_ENTRY_SIZE == SECTOR_SIZE

    # Suite 3: Bit-exact determinism, multi-sector packing, and 0-byte edge case
    payload_boot = (
        b"# SimOS v1.0 Boot Configuration\n"
        b"console=uart0,0x10000000\n"
        b"root=virtio0,simfs\n"
        b"timer=sstc\n"
    )
    payload_multi_sector = bytes((i * 131 + 17) & 0xFF for i in range(1337))  # 3 sectors (1536 B)
    payload_sysc = (
        b"i64 main() {\n"
        b"    mmio_write8(0x10000000, 79);\n"
        b"    mmio_write8(0x10000000, 75);\n"
        b"    return 0;\n"
        b"}\n"
    )
    payload_empty = b""

    entries = [
        ("boot.cfg", payload_boot),
        ("matrix_lut.dat", payload_multi_sector),
        ("hello.sc", payload_sysc),
        ("empty.lock", payload_empty),
    ]

    img_1 = build_simfs_image(entries, total_sectors=128, volume_label="SIMOS_ROOT")
    img_2 = build_simfs_image(entries, total_sectors=128, volume_label="SIMOS_ROOT")
    assert img_1 == img_2, "SimFS builder is not deterministic across runs"
    assert len(img_1) == 128 * 512 == 65536

    # Verify raw binary field offsets in Sector 0 and Sector 1 directly
    magic_le, ver_le, tot_sec_le, ino_cnt_le = struct.unpack_from("<IIII", img_1, 0)
    assert magic_le == 0x53494D46
    assert ver_le == 1
    assert tot_sec_le == 128
    assert ino_cnt_le == 4

    ino1_name, ino1_start, ino1_size, ino1_crc = struct.unpack_from("<32sIII", img_1, 512 + 64)
    assert ino1_name.rstrip(b"\x00") == b"matrix_lut.dat"
    assert ino1_start == 3  # Sector 2 holds boot.cfg (1 sector), so matrix_lut.dat starts at Sector 3
    assert ino1_size == 1337
    assert ino1_crc == crc32_ieee(payload_multi_sector)

    # Suite 4: On-disk --verify & extraction round-trip in isolated TemporaryDirectory
    with tempfile.TemporaryDirectory(prefix="simfs_selftest_") as tmp_dir:
        tmp_path = Path(tmp_dir)
        img_file = tmp_path / "simos_test.img"
        img_file.write_bytes(img_1)

        report = verify_simfs_file(img_file)
        assert report.superblock.magic == SIMFS_MAGIC
        assert report.superblock.inode_count == 4
        assert report.superblock.used_sectors == 2 + 1 + 3 + 1 + 0  # 7 sectors

        extracted = extract_simfs_files(img_file.read_bytes())
        assert [(ino.name, data) for ino, data in extracted] == entries

        # Suite 5: Negative tamper-detection checks (must reject every corruption)
        # 5a) Corrupted Superblock magic
        bad_magic = bytearray(img_1)
        bad_magic[0] ^= 0xFF
        try:
            verify_simfs_bytes(bytes(bad_magic))
            raise AssertionError("Failed to detect corrupted superblock magic")
        except SimFsError:
            pass

        # 5b) Non-512B-aligned truncated image
        try:
            verify_simfs_bytes(img_1[:-1])
            raise AssertionError("Failed to detect non-sector-aligned image size")
        except SimFsError:
            pass

        # 5c) Single-bit data corruption in Sector 3 (matrix_lut.dat payload)
        bad_data = bytearray(img_1)
        bad_data[3 * 512 + 700] ^= 0x01
        try:
            verify_simfs_bytes(bytes(bad_data))
            raise AssertionError("Failed to detect 1-bit payload CRC-32 corruption")
        except SimFsError:
            pass

        # 5d) Corrupted Inode start_sector out-of-bounds
        bad_inode = bytearray(img_1)
        struct.pack_into("<I", bad_inode, 512 + 32, 999)
        try:
            verify_simfs_bytes(bytes(bad_inode))
            raise AssertionError("Failed to detect out-of-bounds inode start_sector")
        except SimFsError:
            pass

        # 5e) Exceeding max 8 inodes
        try:
            build_simfs_image([(f"f{i}.txt", b"x") for i in range(MAX_INODES + 1)])
            raise AssertionError("Failed to reject >8 inodes")
        except SimFsError:
            pass

    print(
        "[PASS] mkfs_simfs.py --selftest: all 5 suites verified "
        f"(magic=0x{SIMFS_MAGIC:08X} 'SIMF', 512B sectors, 64B inodes, IEEE CRC-32, tamper checks)!"
    )
    return 0


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="mkfs_simfs.py",
        description=(
            "SimOS v1.0 deterministic 512B-sector SimFS VirtIO disk image builder and validator."
        ),
    )
    parser.add_argument(
        "files",
        nargs="*",
        help="Input host files to pack into the root of the SimFS image.",
    )
    parser.add_argument(
        "-o",
        "--output",
        metavar="IMG_PATH",
        help="Output path for the generated .img SimFS disk image.",
    )
    parser.add_argument(
        "--add",
        action="append",
        default=[],
        metavar="HOST_PATH[:SIMFS_NAME]",
        help="Add a host file with an optional custom in-image filename (<= 31 bytes).",
    )
    parser.add_argument(
        "--dir",
        metavar="DIR_PATH",
        help="Pack all non-hidden regular files from DIR_PATH in sorted filename order.",
    )
    parser.add_argument(
        "--sectors",
        type=int,
        default=None,
        metavar="N",
        help=f"Total 512B sectors in output image (default: max({DEFAULT_MIN_SECTORS}, used)).",
    )
    parser.add_argument(
        "--label",
        default=DEFAULT_LABEL,
        metavar="LABEL",
        help=f"Volume label (<= 15 UTF-8 bytes, default: '{DEFAULT_LABEL}').",
    )
    parser.add_argument(
        "--verify",
        metavar="IMG_PATH",
        help="Verify Superblock, 64B Inode Table, sector bounds, and CRC-32 checksums of IMG_PATH.",
    )
    parser.add_argument(
        "-l",
        "--list",
        dest="list_img",
        metavar="IMG_PATH",
        help="Verify and display the Superblock and Inode directory listing of IMG_PATH.",
    )
    parser.add_argument(
        "--extract",
        metavar="IMG_PATH",
        help="Verify and extract all files from IMG_PATH into --out-dir.",
    )
    parser.add_argument(
        "--out-dir",
        metavar="DIR_PATH",
        help="Destination directory when using --extract.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON summary for --verify or --list.",
    )
    parser.add_argument(
        "--selftest",
        action="store_true",
        help="Run built-in deterministic layout, round-trip, and tamper-detection self-tests.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    try:
        if args.selftest:
            return run_selftest()

        if args.verify or args.list_img:
            target = Path(args.verify or args.list_img)
            report = verify_simfs_file(target)
            if args.json:
                print(json.dumps(report.to_dict(), indent=2, ensure_ascii=False))
            else:
                print(format_report_table(report, str(target)))
                print(
                    f"[PASS] SimFS image verified: '{target}' "
                    f"({report.superblock.inode_count} files, {report.image_bytes} bytes, 0 errors)"
                )
            return 0

        if args.extract:
            if not args.out_dir:
                raise SimFsError("--extract requires --out-dir <DIR_PATH>")
            src_img = Path(args.extract)
            dest_dir = Path(args.out_dir)
            items = extract_simfs_files(src_img.read_bytes())
            dest_dir.mkdir(parents=True, exist_ok=True)
            for ino, payload in items:
                (dest_dir / ino.name).write_bytes(payload)
            print(
                f"[PASS] Extracted {len(items)} verified file(s) from '{src_img}' -> '{dest_dir}'"
            )
            return 0

        if args.output:
            entries = _collect_input_files(args.files, args.add, args.dir)
            image = build_simfs_image(
                entries,
                total_sectors=args.sectors,
                volume_label=args.label,
            )
            report = verify_simfs_bytes(image)
            out_path = Path(args.output)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_bytes(image)
            if args.json:
                print(json.dumps(report.to_dict(), indent=2, ensure_ascii=False))
            else:
                print(format_report_table(report, str(out_path)))
                print(
                    f"[PASS] Built deterministic SimFS image -> '{out_path}' "
                    f"({report.image_bytes} bytes)"
                )
            return 0

        parser.print_help()
        return 0
    except SimFsError as exc:
        print(f"[SimFS ERROR] {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
