# -*- coding: utf-8 -*-
"""Build FV-fan-translation text dbs for the Switch port.

Takes the official Chinese Steam CLANNAD text tables (dat/text00..20.dbs,
which carry both `ja` and `zh` per row) and replaces the `ja` field with the
FV fan translation (japanese.json from the old 2.2.0 port) so that the game's
"Japanese only (仅日文)" mode shows the fan translation.

Matching:
  * story opening.json nodes map node id -> "@db:<id>"; FV messages are keyed
    by node id, so this covers ids whose node ids are not purely numeric
    (e.g. hill.question).
  * numeric-suffix FV keys and FV choices are used as an additional fallback.
  * rows that are referenced by the story/direction/caption/timeline assets
    but have no FV entry fall back to the official Chinese text (zh).

No game text is contained in this script; you must supply your own copies of
the official game files and the fan translation.

Usage:
  python make_fv_dbs.py --dbs <orig>/dat --assets <repo>/assets \
      --fv japanese.json --out out_dir
"""
import argparse
import json
import os
import re
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dbs_tool import decode_dbs, encode_dbs

REF_FILES = (
    "after44-prefix-witnesses.json",
    "after44-profile-witnesses.json",
    "checkpoints.json",
    "native-captions.json",
    "opening.json",
    "prologue.json",
    "timeline-scenes.json",
    "timeline.json",
)

W = lambda b, o: struct.unpack_from("<I", b, o)[0]


def read_str(pool, off):
    end = off
    while struct.unpack_from("<H", pool, end)[0] != 0:
        end += 2
    return pool[off:end].decode("utf-16-le", errors="surrogatepass")


def build_map(story, fv):
    ms = fv["messages"]
    mp = {}
    for n in story["nodes"]:
        t = n.get("text") or ""
        if t.startswith("@db:"):
            for x in t[4:].split(","):
                if x.isdigit() and int(x) not in mp:
                    v = ms.get(n["id"])
                    if v and v["text"]:
                        mp[int(x)] = v["text"]
    for k, v in ms.items():
        suf = k.rsplit(".", 1)[-1]
        if suf.isdigit():
            mp.setdefault(int(suf), v["text"])
    for k, v in fv.get("choices", {}).items():
        if k.isdigit():
            mp.setdefault(int(k), v)
    return mp


def referenced_ids(assets):
    refs = set()
    for dp, dn, fn in os.walk(assets):
        for f in fn:
            if f.endswith(".json") and f in REF_FILES:
                s = open(os.path.join(dp, f), encoding="utf-8").read()
                for m in re.finditer(r"@db:([0-9,]+)", s):
                    for x in m.group(1).split(","):
                        if x:
                            refs.add(int(x))
    return refs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dbs", required=True, help="official dat directory")
    ap.add_argument("--assets", required=True, help="repo assets directory")
    ap.add_argument("--fv", required=True, help="FV japanese.json")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    story = json.load(open(os.path.join(args.assets, "story", "opening.json"), encoding="utf-8"))
    fv = json.load(open(args.fv, encoding="utf-8"))
    mp = build_map(story, fv)
    refs = referenced_ids(args.assets)
    os.makedirs(args.out, exist_ok=True)

    replaced = same = fallback = 0
    for i in range(21):
        name = "text%02d.dbs" % i
        d = decode_dbs(os.path.join(args.dbs, name))
        dlen, count, cols, w3, w4, start, pool = (W(d, o) for o in (0, 4, 8, 12, 16, 20, 24))
        rows = []
        for r in range(count):
            ro = start + r * 16
            who_o, ja_o, zh_o, key = struct.unpack_from("<IIII", d, ro)
            who = read_str(d, pool + who_o)
            ja = read_str(d, pool + ja_o)
            zh = read_str(d, pool + zh_o)
            if key in mp and mp[key] and mp[key] != ja:
                ja = mp[key]
                replaced += 1
            elif mp.get(key) == ja and mp.get(key):
                same += 1
            elif ja and zh and ja != zh and key in refs:
                ja = zh
                fallback += 1
            rows.append((who, ja, zh, key))
        new_pool = bytearray()
        new_rows = bytearray()

        def put(s):
            o = len(new_pool)
            new_pool.extend(s.encode("utf-16-le", errors="surrogatepass") + b"\x00\x00")
            return o

        for who, ja, zh, key in rows:
            a, b, c = put(who), put(ja), put(zh)
            new_rows += struct.pack("<IIII", a, b, c, key)
        ns = len(d[:start]) + len(new_rows)
        head = bytearray(d[:start])
        struct.pack_into("<I", head, 0, ns + len(new_pool))
        struct.pack_into("<I", head, 24, ns)
        nd = bytes(head) + bytes(new_rows) + bytes(new_pool)
        out_path = os.path.join(args.out, name)
        encode_dbs(out_path, nd)
        assert decode_dbs(out_path) == nd
    print("fv-replaced:", replaced, "same-as-FV:", same, "fallback-zh:", fallback)


if __name__ == "__main__":
    main()
