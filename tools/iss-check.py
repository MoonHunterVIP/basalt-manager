#!/usr/bin/env python3
"""Мини-статика для installer/BasaltManager-Setup.iss.

Inno Setup (iscc) на этой машине недоступен, поэтому перед сборкой скрипт
проверяет то, что можно проверить без компилятора: BOM (без него iscc читает
.iss как ANSI), баланс begin/end в [Code], кавычки в строках кода, что каждый
{cm:...} объявлен в [CustomMessages] и наоборот, что WizardIsTaskSelected ссылается на
задачу из [Tasks], что {#...} определены через #define, что файлы из [Files] и
картинки из [Setup] лежат на месте, и что в секциях нет строк-продолжений без
`;` (их Inno считает директивами).

Запуск: tools/iss-check.py installer/BasaltManager-Setup.iss
"""
import re
import sys
import pathlib

p = pathlib.Path(sys.argv[1])
raw = p.read_bytes()
print('BOM:', raw[:3] == b'\xef\xbb\xbf')
text = raw.decode('utf-8-sig')
lines = text.split('\n')

# секция [Code]
try:
    start = next(i for i, l in enumerate(lines) if l.strip() == '[Code]')
except StopIteration:
    print('!! нет секции [Code]')
    sys.exit(1)
code = lines[start + 1:]

# 0) секционные строки до [Code]: без продолжений-без-`;` и со сбалансированными `{`
for n, l in enumerate(lines[:start], start=1):
    s = l.rstrip()
    if not s.strip():
        continue
    if s.startswith(' '):
        print(f'!! строка {n}: продолжение строки в секции (нет `;`): {s.strip()}')
    if s.lstrip().startswith(('#', ';')):
        continue  # ISPP (#define, {{ — экранированная скобка) и комментарии
    if s.count('{') - s.count('}') != 0 and '{#' not in s and '{cm:' not in s:
        print(f'!! строка {n}: несбалансированные {{}}: {s.strip()}')

# 1) баланс begin/end + процедура
depth = 0
funcs = []
for n, l in enumerate(code, start=start + 2):
    s = re.sub(r'//.*', '', l)
    s = re.sub(r'\{[^}]*\}', ' ', s)          # препроцессор/константы
    words = re.findall(r"[A-Za-z_][A-Za-z_0-9]*", s)
    for w in words:
        wl = w.lower()
        if wl in ('procedure', 'function'):
            funcs.append((n, w))
        elif wl == 'begin':
            depth += 1
        elif wl == 'try':
            depth += 1  # try ... finally ... end — end закрывает try
        elif wl == 'end':
            depth -= 1
            if depth < 0:
                print(f'!! строка {n}: лишний end при глубине 0: {l.strip()}')
                depth = 0
print(f'begin/end баланс: {depth}  (процедур/функций: {len(funcs)})')

# 2) кавычки в строках кода (каждая строка — чётное число "). Символьные
# литералы вида '"' и '\'' считываются вместе с кавычкой и не учитываются.
char_lit = re.compile(r"'(\\.|[^'\\])'")
for n, l in enumerate(code, start=start + 2):
    s = char_lit.sub("''", l.split('//')[0])
    if s.count('"') % 2:
        print(f'!! строка {n}: нечётное число кавычек: {l.strip()}')

# 3) {cm:...} — все должны быть объявлены в [CustomMessages]
cm_decl = set()
in_cm = False
for l in lines:
    if l.strip().lower() == '[custommessages]':
        in_cm = True
        continue
    if in_cm:
        if l.strip().startswith('[') and l.strip().endswith(']'):
            break
        m = re.match(r'^(en|ru)\.([A-Za-z0-9_]+)\s*=', l.strip())
        if m:
            cm_decl.add(m.group(2))
used = set()
for l in text.split('\n'):
    for m in re.finditer(r"\{cm:([A-Za-z0-9_]+)", l):
        used.add(m.group(1))
builtin = {'Cancel', 'OK', 'Yes', 'No'}
miss = {k for k in used if k not in cm_decl and k not in builtin}
print('cm объявлено:', len(cm_decl), '| использовано:', len(used),
      '| не найдено:', sorted(miss) or 'нет')
unused = cm_decl - used
print('cm не используется:', sorted(unused) or 'нет')

# 4) WizardIsTaskSelected / Tasks
tasks = set()
in_t = False
for l in lines:
    if l.strip().lower() == '[tasks]':
        in_t = True
        continue
    if in_t:
        if l.strip().startswith('[') and l.strip().endswith(']'):
            break
        m = re.match(r'^Name:\s*"([a-z]+)"', l.strip())
        if m:
            tasks.add(m.group(1))
sel = set(re.findall(r"WizardIsTaskSelected\('([a-z]+)'\)", text))
print('tasks:', sorted(tasks), '| WizardIsTaskSelected:', sorted(sel),
      '| нет в [Tasks]:', sorted(sel - tasks) or 'нет')

# 5) {#Define}
defs = set(re.findall(r'^#define\s+(\w+)', text, re.M))
used_defs = set(re.findall(r'\{#(\w+)', text))
print('define:', sorted(defs), '| не определено:', sorted(used_defs - defs) or 'нет')

# 6) пути файлов из [Files]/[Setup] — существуют ли
root = p.parent
check = re.findall(r'Source:\s*"([^"]+)"', text)
for d in ('SetupIconFile', 'WizardImageFile', 'WizardSmallImageFile',
          'InfoBeforeFile'):
    m = re.search(rf'^{d}=(\S+)', text, re.M)
    if m:
        check.append(m.group(1))
for c in check:
    f = (root / c.replace('\\', '/'))
    ok = f.exists()
    note = ''
    if not ok and c.startswith('dist'):
        note = '  (артефакт сборки: появляется после tools/build-installer-windows.sh)'
    print(f'файл {c}: {"есть" if ok else "НЕТ"}{note}')
