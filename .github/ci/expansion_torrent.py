"""Single-ZIP BitTorrent metadata shared by local packaging and the signed feed."""
from hashlib import sha1
from pathlib import Path

# Keep the small metadata exchange within one 16 KiB BEP 9 block for the current full ZIP.
PIECE = 1024 * 1024
TRACKERS = (
    "https://tracker.aburaya.live:443/announce",
    "udp://tracker.opentrackr.org:1337/announce",
)


def _string(value: bytes) -> bytes:
    return str(len(value)).encode() + b":" + value


def _metadata(name, size, checksum, pieces):
    # Canonical BEP 3 single-file info dictionary. Only the ZIP belongs to the swarm.
    info = (b"d6:lengthi" + str(size).encode() + b"e4:name" + _string(name.encode())
            + b"12:piece lengthi" + str(PIECE).encode() + b"e6:pieces" + _string(pieces) + b"e")
    tiers = b"".join(b"l" + _string(t.encode()) + b"e" for t in TRACKERS)
    header = (b"d8:announce" + _string(TRACKERS[0].encode()) + b"13:announce-listl" + tiers
              + b"e7:comment" + _string(b"sha256:" + checksum.encode()) + b"4:info")
    return header + info + b"e", sha1(info, usedforsecurity=False).hexdigest()


def create(archive: Path, checksum: str) -> Path:
    with archive.open("rb") as stream:
        pieces = b"".join(sha1(block, usedforsecurity=False).digest()
                          for block in iter(lambda: stream.read(PIECE), b""))
    torrent, _ = _metadata(archive.name, archive.stat().st_size, checksum, pieces)
    output = archive.with_name(archive.name + ".torrent")
    output.write_bytes(torrent)
    return output


def source(name, size, checksum, raw):
    # Only accept our exact single-file format. Rebuild the whole envelope
    # around its fixed-length piece table, including name, length and ZIP digest.
    count = (size + PIECE - 1) // PIECE
    pieces = raw[-20 * count - 2:-2]
    expected, btih = _metadata(name, size, checksum, pieces)
    if not count or len(pieces) != 20 * count or expected != raw:
        raise ValueError(f"{name}: torrent does not match expansion archive")
    return dict(layout="files", magnet=f"magnet:?xt=urn:btih:{btih}",
                infohash_v1=btih, trackers=list(TRACKERS))
