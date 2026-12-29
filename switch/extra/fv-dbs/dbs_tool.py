# Decode/encode Siglus DBS text tables (see src/legacy/local_text.rs + lzss.rs).
import struct, sys

MASK = b"".join(struct.pack("<I", 0x89F4622D) for _ in range(64))
TILE = ["10011", "00110", "11101", "00100", "00011"]


def unmask(data):
    m = MASK
    return bytes(b ^ m[i % 256] for i, b in enumerate(data))


def lzss_decompress(src, expected):
    out = bytearray()
    i = 0
    n = len(src)
    while i < n and len(out) < expected:
        flags = src[i]
        i += 1
        for bit in range(8):
            if i >= n or len(out) >= expected:
                break
            if (flags >> bit) & 1:
                out.append(src[i])
                i += 1
                continue
            if i + 1 >= n:
                raise ValueError("truncated backref")
            word = src[i] | (src[i + 1] << 8)
            i += 2
            dist = word >> 4
            length = (word & 0xF) + 2
            if dist == 0:
                if len(out) != expected:
                    raise ValueError("early end")
                return bytes(out)
            start = len(out) - dist
            if start < 0:
                raise ValueError("bad distance")
            for k in range(length):
                out.append(out[start + k])
    if len(out) != expected:
        raise ValueError("short output %d/%d" % (len(out), expected))
    return bytes(out)


def tile_xor(buf):
    out = bytearray(buf)
    for i in range(0, len(out) - (len(out) % 4), 4):
        cell = i // 4
        bit = TILE[(cell // 16) % 5][(cell % 16) % 5]
        key = 0x7190C70E if bit == "1" else 0x499BF135
        kb = struct.pack("<I", key)
        for j in range(4):
            out[i + j] ^= kb[j]
    return bytes(out)


def decode_dbs(path):
    data = bytearray(open(path, "rb").read())
    assert struct.unpack_from("<I", data, 0)[0] == 1, "version"
    end = len(data) & ~3
    tail = len(data) - end
    for i in range(tail):
        data[end + i] ^= MASK[i]
    payload = bytes(data[4:])
    header = unmask(payload[:8])
    compressed, original = struct.unpack("<II", header)
    assert compressed == len(payload), (compressed, len(payload))
    masked = unmask(payload)
    table = bytearray(lzss_decompress(masked[8:], original))
    table = bytearray(tile_xor(table))
    word = lambda buf, off: struct.unpack_from("<I", buf, off)[0]
    dlen = word(table, 0)
    return bytes(table[:dlen])


def lzss_compress(data):
    # literal-only stream (flag bit 1 = literal); valid for the reader
    out = bytearray()
    i = 0
    n = len(data)
    while i < n:
        chunk = data[i:i + 8]
        flags = (1 << len(chunk)) - 1
        out.append(flags)
        out += chunk
        i += 8
    return bytes(out)


def encode_dbs(path_in, data_out_bytes):
    # data_out_bytes: the decoded "data" (table[..word(0)]) with word(0) already set
    buf = bytearray(data_out_bytes)
    if len(buf) % 4:
        buf += b"\x00" * (4 - len(buf) % 4)
    table = tile_xor(bytes(buf))
    stream = lzss_compress(table)
    payload = struct.pack("<II", len(stream) + 8, len(table)) + stream
    masked = unmask(payload)
    out = bytearray(struct.pack("<I", 1)) + bytearray(masked)
    # trailing partial word handling: mask tail bytes again (inverse of decoder step)
    end = len(out) & ~3
    tail = len(out) - end
    # NOTE: decoder un-masked tail first (data[end+i]^=MASK[i]) then container unmasked everything.
    # So encoder: mask everything (already), then mask tail again with MASK[i].
    for i in range(tail):
        out[end + i] ^= MASK[i]
    open(path_in, "wb").write(out)
    return len(out)


if __name__ == "__main__":
    src = sys.argv[1]
    d = decode_dbs(src)
    print("decoded len", len(d), "words:", [struct.unpack_from("<I", d, o)[0] for o in (0, 4, 8, 12, 16, 20, 24)])
    # quick roundtrip
    import tempfile, os
    tmp = src + ".rt"
    encode_dbs(tmp, d)
    d2 = decode_dbs(tmp)
    print("roundtrip:", d2 == d, "origsize", os.path.getsize(src), "newsize", os.path.getsize(tmp))
    os.remove(tmp)
