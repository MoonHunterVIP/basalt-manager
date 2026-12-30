#!/usr/bin/env python3
"""Сверка перевода панели: какие русские фразы интерфейс просит перевести.

Ключ перевода — сама русская фраза: `B.t('Скачать модель')`. Словаря `ru` нет,
там фраза и есть текст. Остальные языки — `i18n/<lang>.json` с теми же ключами.

Скрипт собирает четыре множества:

  1. ключи из JS — вызовы `t('…')`, `B.t('…')` (в том числе с аргументами);
  2. текстовые узлы `app.html` — то, что интерфейс показывает без `B.t()`;
  3. серверные шаблоны `rust/panel/src/msg.rs` — их панель переводит полем
     снимка (`fork.message`, `manager_update.note`), литерала в JS у них нет;
  4. ключи в словарях `i18n/*.json`.

Дальше он честно говорит, где расхождение: каких строк нет в словаре и какие
переводы в словаре никому не нужны. Нужными считаются и ключи `B.t()`, и
подписи `app.html`: последние переводит `B.localizeStatic` в `core.js` — он
меняет узлы текста и атрибуты, когда строка совпала с ключом целиком.

Отдельная проверка — `--raw`: русские строки JS, которые не стоят внутри
вызова перевода. Такой текст словарь не спрашивает никогда, и «без перевода 0»
его не видит (подпись в карте-константе, а в `t()` она приходит по переменной —
для словаря ключа нет).

    python3 tools/i18n-scan.py                 # сводка по всем языкам
    python3 tools/i18n-scan.py --keys          # все нужные строки по одной на строку
    python3 tools/i18n-scan.py --missing en    # чего не хватает в en.json
    python3 tools/i18n-scan.py --html          # только строки app.html
    python3 tools/i18n-scan.py --raw           # русские строки JS вне t()
    python3 tools/i18n-scan.py --fill en       # шаблон словаря: ключ -> ""
"""

import argparse
import collections
import html
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
WEB = ROOT / "rust" / "panel" / "assets" / "web"
JS = WEB / "js"
I18N = WEB / "i18n"
APP_HTML = WEB / "app.html"

# Кириллица в тексте — признак фразы, которую надо переводить.
CYR = re.compile("[а-яёА-ЯЁ]")

# t('…') / B.t("…") / t(`…`), включая вложенные кавычки через экранирование.
CALL = re.compile(r"(?:\bB\.)?\bt\(\s*('(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\"|`(?:[^`\\]|\\.)*`)")

# B.plural(n, 'пак', 'пака', 'паков') — словарь хранит все три формы, и они
# такие же ключи, как и фразы из t(). Без них счётчики оставались бы русскими:
# ключ ищется по форме, выбранной Intl.PluralRules для языка интерфейса.
PLURAL_CALL = re.compile(r"\bB\.plural\(")
LITERAL = re.compile(r"'(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\"")


def norm(s):
    return re.sub(r"\s+", " ", (s or "").strip())


def _call_tail(src, start):
    """Текст вызова от `start` до закрывающей скобки (скобки внутри аргументов)."""
    depth, i = 1, start
    while i < len(src) and depth:
        ch = src[i]
        if ch == '(':
            depth += 1
        elif ch == ')':
            depth -= 1
        i += 1
    return src[start:i - 1]


def js_keys():
    """Ключи, которые интерфейс просит у словаря."""
    out = collections.OrderedDict()
    for f in sorted(JS.glob("*.js")):
        src = f.read_text(encoding="utf-8")
        for m in CALL.finditer(src):
            raw = m.group(1)
            val = raw[1:-1]
            if not CYR.search(val):
                continue
            val = val.replace("\\'", "'").replace('\\"', '"').replace("\\`", "`")
            out.setdefault(norm(val), []).append(f.name)
        for m in PLURAL_CALL.finditer(src):
            for lit in LITERAL.finditer(_call_tail(src, m.end())):
                val = lit.group(0)[1:-1]
                if not CYR.search(val):
                    continue
                val = val.replace("\\'", "'").replace('\\"', '"')
                out.setdefault(norm(val), []).append(f.name)
    return out


# -----------------------------------------------------------------------------
# Строки вне t()
# -----------------------------------------------------------------------------
LIT = re.compile(r"'(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\"|`(?:[^`\\]|\\.)*`")

# Первый аргумент перевода, если он литерал: нужен, чтобы поймать `t('а' + 'б')`.
LEAD_LIT = re.compile(r"\s*('(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\")")

# Регулярка с кавычкой внутри (`/'/g`) сбивает разбор строк: строка «начинается»
# внутри шаблона и тянется через половину файла. Поэтому такие шаблоны сначала
# вырезаются. Первый и последний символ тела не пробел: деление вида `a / b / c`
# на регулярку похоже быть не должно.
REGEX = re.compile(
    r"(?<![\w)\]'\"])/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/*\s\\\n])"
    r"(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n])*?(?<![ ])/[a-z]*")

# Вызов перевода целиком (первый аргумент — не обязательно литерал), и журнал
# разработчика: обе области проверка ниже считает «переведёнными».
T_CALL = re.compile(r"(?:\bB\.)?\bt\(")
DEV_CALL = re.compile(r"\bconsole\.\w+\(")

# Локальная метка на строке файла: `// i18n-local` — строка русская намеренно
# (например, название языка на его языке в списке языков).
LOCAL = "i18n-local"


# Аргументы, которые перевод обязан сохранить: `{gpu}` в серверном шаблоне,
# `{0}` в форме множественного числа.
ARG = re.compile(r"\{([A-Za-z0-9_]*)\}")

# Серверные шаблоны сообщений: их ключи живут не в JS, а в константах Rust.
MSG_RS = ROOT / "rust" / "panel" / "src" / "msg.rs"
MSG_CONST = re.compile(r'pub const (\w+): &str = ("(?:[^"\\]|\\(?:.|\n))*")')
RUST_CONT = re.compile(r"\\\n[ \t]*")


def _blank_regexes(src):
    def sub(m):
        t = m.group(0)
        if "'" not in t and '"' not in t:
            return t
        # настоящая регулярка короткая и без HTML: `/</g` встречается в коде
        # панелей, а `<code>…</code>` внутри строки — нет
        if ";" in t or "<" in t or len(t) > 60:
            return t
        return "".join(c if c == "\n" else " " for c in t)

    return REGEX.sub(sub, src)


def _blank_comments(src):
    """Комментарии заменяются пробелами, позиции строк не меняются.

    Иначе проверка ниже путает кавычки из русского комментария с кодом.
    """
    out, i, n = [], 0, len(src)
    while i < n:
        ch = src[i]
        if ch in "'\"`":
            j = i + 1
            while j < n:
                if src[j] == "\\":
                    j += 2
                    continue
                if src[j] == ch:
                    break
                j += 1
            out.append(src[i:min(j + 1, n)])
            i = j + 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif src.startswith("/*", i):
            j = src.find("*/", i + 2)
            j = n if j < 0 else j + 2
            out.append("".join(c if c == "\n" else " " for c in src[i:j]))
            i = j
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def _cut(src, spans, start, end):
    """Вырезает из куска исходника области, которые уже покрыты t()."""
    keep, pos = [], start
    for a, b in sorted(spans):
        if b <= start or a >= end:
            continue
        keep.append(src[pos:a])
        pos = max(pos, b)
    keep.append(src[pos:end])
    return "".join(keep)


def js_raw():
    """Русские строки JS, которые словарь не спрашивает.

    Ключ перевода появляется только там, где код зовёт `t()`/`B.plural()`.
    Подпись, лежащая в карте-константе и передаваемая в `t()` по переменной
    (`t(info.desc)`), словарю не видна: интерфейс показывает русский в любом
    языке, и сводка «без перевода 0» этого не замечает. Здесь ровно этот класс
    ошибок: кириллица в строке, которая не внутри вызова перевода.

    Не считаются: журнал разработчика (`console.*`) и строки с меткой
    `i18n-local` — они русские нарочно.
    """
    out = []
    for f in sorted(JS.glob("*.js")):
        original = f.read_text(encoding="utf-8")
        skip = {i for i, line in enumerate(original.split("\n")) if LOCAL in line}
        src = _blank_comments(_blank_regexes(original))
        covered = []
        # Весь список аргументов перевода покрыт: `t((res && res.message) || 'Готово.')`
        # спрашивает словарь про резервную фразу, хотя литерал не первым идёт.
        for pat in (T_CALL, PLURAL_CALL, DEV_CALL):
            for m in pat.finditer(src):
                tail = _call_tail(src, m.end())
                covered.append((m.end(), m.end() + len(tail)))
        for m in LIT.finditer(src):
            a, b = m.span()
            if src[:a].count("\n") in skip:
                continue
            body = _cut(src, covered, a, b)
            if not CYR.search(body):
                continue
            out.append((f.name, src[:a].count("\n") + 1, norm(m.group(0)[1:-1])))
        # отдельный случай: ключ склеен из двух строк — словарь такой ключ не
        # найдёт, и фраза останется русской, хотя выглядит переведённой
        for m in T_CALL.finditer(src):
            lead = LEAD_LIT.match(src, m.end())
            if not lead:
                continue
            if not re.match(r"\s*\+", src[lead.end():lead.end() + 8]):
                continue
            out.append((f.name, src[:m.start()].count("\n") + 1,
                        "ключ склеен из строк: " + norm(lead.group(0)[1:-1])))
    return out


TAG = re.compile(r"<[^>]+>")
SKIP_BLOCK = re.compile(
    r"<(script|style|svg|template|noscript)\b.*?</\1>", re.S | re.I)
# Абзацы со склейкой внутри: фразу переводит элемент целиком (ключ — его
# innerHTML), см. B.localizeStatic в core.js. Атрибут ровно «data-t» —
# соседние data-tier и data-theme не подходят.
OPEN_TAG = re.compile(r"<([a-zA-Z][a-zA-Z0-9]*)((?:\"[^\"]*\"|[^>])*)>")
HAS_DATA_T = re.compile(r"""(?:^|\s)data-t(?:\s|=|$)""")
# Атрибуты, текст которых видит пользователь. `data-label`/`data-unit` графиков
# интерфейс читает сам (launch.js), поэтому они тоже ключи перевода.
ATTRS = ("title", "aria-label", "placeholder", "data-label", "data-unit", "alt")


def html_texts():
    """Видимые строки app.html: их интерфейс не прогоняет через B.t().

    Ключи соответствуют ровно тому, что переводит `B.localizeStatic`: узлу
    текста целиком (переносы и отступы свёрнуты) или значению служебного
    атрибута. По строке файла не делим: абзац, написанный в несколько строк,
    для браузера — один узел текста. Элементы с `data-t` дают по одному ключу —
    со своими тегами внутри, и их содержимое больше не распадает на куски.
    """
    src = APP_HTML.read_text(encoding="utf-8")
    # строка с меткой i18n-local: текст написан намеренно и не переводится,
    # например название языка интерфейса на его собственном языке
    src = "\n".join(" " if LOCAL in ln else ln for ln in src.split("\n"))
    src = SKIP_BLOCK.sub(" ", src)
    out = collections.OrderedDict()

    # 1) элементы data-t: ключ — их innerHTML, содержимое вырезаем, чтобы оно
    #    не распалось на текстовые узлы
    cuts = []
    for m in OPEN_TAG.finditer(src):
        if not HAS_DATA_T.search(m.group(2) or ""):
            continue
        tag = m.group(1)
        close = src.find("</%s>" % tag, m.end())
        if close < 0:
            continue
        out.setdefault(norm(src[m.end():close]), ["data-t"])
        cuts.append((m.end(), close))
    for start, end in reversed(cuts):
        src = src[:start] + src[end:]

    # 2) текстовые узлы между тегами
    for chunk in TAG.split(src):
        txt = norm(html.unescape(chunk))
        if txt and CYR.search(txt):
            out.setdefault(txt, []).append("text")
    # 2) подписи в атрибутах
    for attr in ATTRS:
        for m in re.finditer(attr + r'\s*=\s*"([^"]*)"', src):
            txt = norm(html.unescape(m.group(1)))
            if txt and CYR.search(txt):
                out.setdefault(txt, []).append(attr)
    return out


def wanted(keys, texts):
    """Что словарь обязан содержать: ключи JS плюс подписи app.html.

    Строки разметки переводит не код, а переводчик разметки
    (`B.localizeStatic` в core.js): он меняет узлы текста, когда строка
    совпала с ключом целиком. Поэтому они требуют перевода наравне с
    вызовами `B.t()`.
    """
    out = collections.OrderedDict(keys)
    keyset = {norm(k) for k in keys}
    for txt, where in texts.items():
        if norm(txt) not in keyset:
            out.setdefault(txt, ['app.html:' + (where[0] if where else 'text')])
    for txt, where in msg_templates().items():
        out.setdefault(txt, where)
    return out


def msg_templates():
    """Серверные шаблоны сообщений (`rust/panel/src/msg.rs`).

    У них нет литерала в JS: панель переводит поле снимка (`fork.message`,
    `manager_update.note`), а аргументы подставляет из `fork.args`. Ключами
    считаются строковые константы этого файла — поменяли фразу в Rust, и
    проверка сразу требует новый перевод.
    """
    out = collections.OrderedDict()
    if not MSG_RS.is_file():
        return out
    src = MSG_RS.read_text(encoding="utf-8")
    for m in MSG_CONST.finditer(src):
        # `\` в конце строки — перенос литерала: перевода строки в тексте нет
        val = RUST_CONT.sub("", m.group(2)[1:-1]).replace('\\"', '"')
        if not CYR.search(val):
            continue
        out.setdefault(norm(val), []).append("msg.rs:" + m.group(1))
    return out


def arg_names(phrase):
    """Именованные аргументы фразы: `{gpu}`, `{path}`. Перевод обязан сохранить
    каждый из них, иначе в интерфейсе останется дыра вместо карты или пути."""
    return set(ARG.findall(phrase or ""))


def load_lang(code):
    f = I18N / (code + ".json")
    if not f.is_file():
        return {}
    try:
        return json.loads(f.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e:
        print("%s: битый JSON: %s" % (f, e), file=sys.stderr)
        return {}


def langs():
    return sorted(f.stem for f in I18N.glob("*.json"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--keys", action="store_true", help="все ключи JS")
    ap.add_argument("--html", action="store_true", help="все строки app.html")
    ap.add_argument("--missing", metavar="LANG", help="ключи без перевода")
    ap.add_argument("--fill", metavar="LANG", help="шаблон словаря с пустыми значениями")
    ap.add_argument("--extra", metavar="LANG", help="переводы, у которых нет ключа")
    ap.add_argument("--raw", action="store_true", help="русские строки JS вне вызовов перевода")
    args = ap.parse_args()

    keys = js_keys()
    texts = html_texts()
    need = wanted(keys, texts)

    if args.raw:
        raw = js_raw()
        for f, line, txt in raw:
            print("%s:%d: %s" % (f, line, txt))
        print("строк вне t(): %d" % len(raw))
        return 0

    if args.keys:
        for k in need:
            print(k)
        return 0
    if args.html:
        for k in texts:
            print(k)
        return 0
    if args.missing or args.fill or args.extra:
        code = args.missing or args.fill or args.extra
        have = load_lang(code)
        have_norm = {norm(k) for k in have}
        if args.fill:
            data = {k: have.get(k, "") for k in need}
            print(json.dumps(data, ensure_ascii=False, indent=1))
            return 0
        if args.missing:
            for k in need:
                if norm(k) not in have_norm:
                    print(k)
        else:
            want = {norm(k) for k in need}
            for k in have:
                if norm(k) not in want:
                    print(k)
        return 0

    tpl = msg_templates()
    keyset = {norm(k) for k in keys}
    html_only = [t for t in texts if norm(t) not in keyset]
    both = keyset | {norm(t) for t in texts}
    msg_only = [t for t in tpl if norm(t) not in both]
    print("нужных строк: %d (JS %d + разметка %d + сервер %d), языков: %d"
          % (len(need), len(keys), len(html_only), len(msg_only), len(langs())))
    for code in langs():
        have = load_lang(code)
        by_norm = {norm(k): v for k, v in have.items()}
        miss = [k for k in need if norm(k) not in by_norm]
        extra = [k for k in have if norm(k) not in {norm(x) for x in need}]
        # перевод обязан сохранить каждый именованный аргумент: иначе вместо
        # карты или пути в интерфейсе останется дыра
        lost = [k for k in need if arg_names(k) - arg_names(by_norm.get(norm(k), ""))]
        print("%-4s переводов %4d · без перевода %4d · лишних %4d · аргументов потеряно %d"
              % (code, len(have), len(miss), len(extra), len(lost)))
        for k in lost[:6]:
            print("     %s → %s" % (sorted(arg_names(k)), norm(by_norm.get(norm(k), ""))[:90]))
    raw = js_raw()
    if raw:
        print("русских строк вне t(): %d — для словаря их не существует (--raw)"
              % len(raw))
    return 0


if __name__ == "__main__":
    sys.exit(main())
