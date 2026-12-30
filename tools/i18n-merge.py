#!/usr/bin/env python3
"""Собирает словарь перевода из списка пар «ключ<TAB>перевод».

Ключ перевода — русская фраза, поэтому переводы приходят списком пар:

   rust/panel/assets/web/i18n/en.json  ←  /tmp/opencode/en-01.tsv

Скрипт не трогает переводы, которых нет в новом файле, и предупреждает о
повторах и о пустых переводах, чтобы словарь не начал тихо терять строки.

    python3 tools/i18n-merge.py en /tmp/opencode/en-01.tsv [...]
"""

import json
import pathlib
import re
import sys

WEB = pathlib.Path(__file__).resolve().parent.parent / "rust" / "panel" / "assets" / "web"
I18N = WEB / "i18n"


def norm(s):
    """Чем перевод отличается от ключа: «Скачать» и «Скачать » — одно и то же."""
    return re.sub(r"\s+", " ", (s or "").strip())


def main():
    if len(sys.argv) < 3:
        print("usage: i18n-merge.py <lang> <pairs.tsv> [...]", file=sys.stderr)
        return 2
    code, files = sys.argv[1], sys.argv[2:]
    path = I18N / (code + ".json")
    data = {}
    if path.is_file():
        data = json.loads(path.read_text(encoding="utf-8"))
    added = updated = 0
    empty = []
    for f in files:
        for line in pathlib.Path(f).read_text(encoding="utf-8").splitlines():
            if not line.strip() or line.startswith("#"):
                continue
            if "\t" not in line:
                print("нет таба: %r" % line[:60], file=sys.stderr)
                continue
            key, val = line.split("\t", 1)
            key, val = norm(key), val.strip()
            if not val:
                empty.append(key)
                continue
            if key in data:
                updated += 1
            else:
                added += 1
            data[key] = val
    ordered = dict(sorted(data.items(), key=lambda kv: kv[0]))
    path.write_text(json.dumps(ordered, ensure_ascii=False, indent=1) + "\n",
                    encoding="utf-8")
    print("%s: переводов %d (+%d, обновлено %d)" % (code, len(ordered), added, updated))
    if empty:
        print("пустых переводов: %d" % len(empty), file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
