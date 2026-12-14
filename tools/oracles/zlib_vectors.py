import json
import platform
import random
import sys
import zlib


def deflate(data, level, strategy, mem_level=8):
    c = zlib.compressobj(level, zlib.DEFLATED, -15, mem_level, strategy)
    return c.compress(data) + c.flush()


def inputs(rng):
    yield "empty", b""
    yield "one byte", b"A"
    yield "zeros 4096", bytes(4096)
    yield "ascii text", b"the quick brown fox jumps over the lazy dog. " * 40
    yield "long repeat 9000", b"abc" * 3000
    yield "random 1000", bytes(rng.getrandbits(8) for _ in range(1000))
    yield "low entropy 2000", bytes(rng.choice(b"ab") for _ in range(2000))
    yield "packet-like", b"".join(
        bytes([rng.randrange(1, 128)]) + bytes(rng.getrandbits(8) for _ in range(rng.randrange(0, 60)))
        for _ in range(40)
    )
    head = bytes(rng.getrandbits(8) for _ in range(300))
    yield "max distance", head + b"\x00" * 32468 + head
    for n in range(12):
        size = rng.choice([1, 2, 17, 255, 256, 257, 600, 1024])
        alphabet = rng.randrange(1, 257)
        yield f"mixed {n}", bytes(rng.randrange(alphabet) for _ in range(size))


def main():
    out = sys.argv[1]
    rng = random.Random(0x1E55)
    strategies = [
        ("default", zlib.Z_DEFAULT_STRATEGY),
        ("filtered", zlib.Z_FILTERED),
        ("huffman_only", zlib.Z_HUFFMAN_ONLY),
        ("rle", zlib.Z_RLE),
        ("fixed", zlib.Z_FIXED),
    ]
    corpus = {}
    valid = []
    for name, data in inputs(rng):
        corpus[name] = data.hex()
        for level in (0, 1, 6, 9):
            for sname, strategy in strategies:
                if level == 0 and sname != "default":
                    continue
                if len(data) > 2000 and (level, sname) not in ((1, "default"), (6, "default"), (6, "rle"), (9, "fixed")):
                    continue
                valid.append({
                    "name": f"{name} level {level} {sname}",
                    "input": name,
                    "deflated": deflate(data, level, strategy).hex(),
                })
    sync = zlib.compressobj(6, zlib.DEFLATED, -15)
    flushed = sync.compress(b"hello ") + sync.flush(zlib.Z_SYNC_FLUSH) + sync.compress(b"world") + sync.flush()
    corpus["hello world"] = b"hello world".hex()
    valid.append({"name": "sync flush in the middle", "input": "hello world", "deflated": flushed.hex()})

    base = deflate(b"the quick brown fox jumps over the lazy dog. " * 40, 6, zlib.Z_DEFAULT_STRATEGY)
    stored = deflate(b"stored block body", 0, zlib.Z_DEFAULT_STRATEGY)
    invalid = [
        {"name": "truncated half", "deflated": base[: len(base) // 2].hex()},
        {"name": "truncated last byte", "deflated": base[:-1].hex()},
        {"name": "reserved block type 3", "deflated": bytes([0x07, 0x00]).hex()},
        {"name": "stored LEN/NLEN mismatch", "deflated": (stored[:3] + bytes([stored[3] ^ 0xFF]) + stored[4:]).hex()},
        {"name": "stored block truncated", "deflated": stored[:-3].hex()},
        {"name": "no final block", "deflated": "0000ffff"},
        {"name": "distance too far back", "deflated": bytes([0x63, 0x00, 0x42, 0x00, 0x00]).hex()},
        {"name": "zlib header instead of raw", "deflated": zlib.compress(b"x" * 300)[:2].hex() + "ff"},
    ]
    invalid.append({
        "name": "invalid distance code (found by the mutation test)",
        "deflated": "0dc6370100300c0330c7933fe3f6d3198ee20c2bd5fc914e44ccac3828d6fc39d35cb86349e00a8e384a8ed707",
    })
    mutated = []
    for n in range(400):
        size = rng.randrange(1, 200)
        data = bytes(rng.randrange([2, 8, 256][n % 3]) for _ in range(size))
        raw = bytearray(deflate(data, rng.choice([0, 1, 6, 9]), rng.choice(strategies)[1]))
        kind = n % 3
        if kind == 0:
            raw[rng.randrange(len(raw))] ^= 1 << rng.randrange(8)
        elif kind == 1:
            del raw[rng.randrange(1, len(raw)):]
        else:
            raw[rng.randrange(len(raw))] = rng.getrandbits(8)
        d = zlib.decompressobj(-15)
        try:
            inflated = d.decompress(bytes(raw))
            verdict = inflated.hex() if d.eof else None
        except zlib.error:
            verdict = None
        mutated.append({"deflated": bytes(raw).hex(), "inflated": verdict})
    doc = {
        "generator": "tools/oracles/zlib_vectors.py",
        "python": platform.python_version(),
        "zlib_compile": zlib.ZLIB_VERSION,
        "zlib_runtime": zlib.ZLIB_RUNTIME_VERSION,
        "wbits": -15,
        "inputs": corpus,
        "valid": valid,
        "invalid": invalid,
        "mutated": mutated,
    }
    with open(out, "w", encoding="utf-8") as f:
        json.dump(doc, f, indent=0)
        f.write("\n")


if __name__ == "__main__":
    main()
