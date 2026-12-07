#!/usr/bin/env python3
"""Prints the text of every {"ev":"out"} line of a host transcript.

The host writes one JSON object per line; a test fixture's own output is the
`text` field of the `out` events. `grep` cannot read that field: the text
carries escaped quotes (`\\"`) and braces, so a shell regex either stops early
or keeps the escapes and the comparison against node fails on punctuation that
is not there.

  python3 verify/extract_text.py run.jsonl > run.txt
"""
import json
import sys


def main(argv):
    if len(argv) != 1:
        sys.stderr.write("usage: extract_text.py FILE\n")
        return 2
    with open(argv[0], encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError:
                continue
            if obj.get("ev") == "out" and "text" in obj:
                sys.stdout.write(obj["text"] + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
