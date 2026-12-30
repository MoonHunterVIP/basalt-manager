#!/usr/bin/env python3
"""Дописывает перевод по порядку ключей: переводы — одна строка на ключ.

Ключ перевода — русская фраза, и печатать её второй раз незачем: скрипт сам
берёт ключи, для которых перевода ещё нет (в том же порядке, что
`tools/i18n-scan.py --missing`), и подставляет под них строки из файла.

    python3 tools/i18n-scan.py --missing en > /tmp/opencode/missing-en.txt
    # в файл переводов — ровно столько строк, сколько пропущено
    python3 tools/i18n-add.py en /tmp/opencode/tr-en.txt

Пустая строка перевода не допускается: словарь не должен молча съедать фразы.
Переводы, которые уже есть, скрипт не трогает, поэтому файл можно дописывать
 частями.
"""

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
# Файл сканера называется i18n-scan.py — с дефисом, поэтому его нельзя
# импортировать как модуль; грузим его напрямую по пути.
import importlib.util  # noqa: E402

_spec = importlib.util.spec_from_file_location("i18n_scan", HERE / "i18n-scan.py")
_i18n_scan = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_i18n_scan)
js_keys, norm, I18N = _i18n_scan.js_keys, _i18n_scan.norm, _i18n_scan.I18N


def main():
    if len(sys.argv) < 3:
        print("usage: i18n-add.py <lang> <translations.txt> [...]", file=sys.stderr)
        return 2
    code, files = sys.argv[1], sys.argv[2:]
    path = I18N / (code + ".json")
    data = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    have = {norm(k) for k in data}
    missing = [k for k in js_keys() if norm(k) not in have]

    vals = []
    for f in files:
        vals += pathlib.Path(f).read_text(encoding="utf-8").splitlines()
    vals = [v.strip() for v in vals if v.strip() and not v.lstrip().startswith("#")]

    if len(vals) > len(missing):
        print("переводов %d, а без перевода всего %d — лишние: %s"
              % (len(vals), len(missing), vals[len(missing):][:3]), file=sys.stderr)
        vals = vals[:len(missing)]
    for i, v in enumerate(vals):
        data[missing[i]] = v
    ordered = dict(sorted(data.items(), key=lambda kv: kv[0]))
    path.write_text(json.dumps(ordered, ensure_ascii=False, indent=1) + "\n",
                    encoding="utf-8")
    print("%s: переводов %d · добавлено %d · без перевода осталось %d"
          % (code, len(ordered), len(vals), len(missing) - len(vals)))
    print("первый добавленный ключ: %s" % (missing[0] if vals else "—"))
    print("последний добавленный ключ: %s" % (missing[len(vals) - 1] if vals else "—"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
