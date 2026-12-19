#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Живой чёрный тест значка в трее Rust-панели (партия 8).

Проверки — через сессионную шину D-Bus (PyGObject/gi — та же библиотека,
что и у Python-версии панели для её трея). Если gi или сессионная шина
недоступны, D-Bus-проверки пропускаются: панель обязана работать и без
трея (отказ best-effort).

Покрытие:
  * имя org.kde.StatusNotifierItem-{pid}-1 появляется на шине;
  * регистрация у watcher'а (RegisteredStatusNotifierItems);
  * свойства SNI: Category/Id/Title/Status/IconName/IconThemePath/
    ItemIsMenu/Menu/IconPixmap (24×24 и 48×48, порядок байт A,R,G,B);
  * меню: GetLayout (7 пунктов: подписи, enabled/disabled, разделители),
    GetProperty, GetGroupProperties (порядок ids), AboutToShow=False;
  * «Выход» (Event clicked id=7): панель завершается по SIGTERM — код 143.

Запуск: python3 tests/rusttraytest.py
"""
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

PROJ = Path(__file__).resolve().parents[1]
RUST_BIN = PROJ / "rust" / "target" / "release" / "basalt-manager-panel"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rusttraytest"
PANEL_PORT = 8102
FAIL = []

try:
    from gi.repository import Gio, GLib

    HAVE_GI = True
except ImportError:
    HAVE_GI = False


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def pval(v):
    """Значение свойства: Gio может отдать вложенный Variant."""
    return v.unpack() if isinstance(v, GLib.Variant) else v


def main():
    if not RUST_BIN.exists():
        raise SystemExit(f"Нет бинарника {RUST_BIN}\nСоберите: cd rust && cargo build --release -j 2")
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", PANEL_PORT))
        except OSError:
            raise SystemExit(f"Порт {PANEL_PORT} занят — тест его не займёт")
    if SANDBOX.exists():
        shutil.rmtree(SANDBOX)
    home = SANDBOX / "home"
    state = SANDBOX / "state"
    (home / "Basalt" / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    dead_port = free_port()
    (home / "Basalt" / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    env = dict(os.environ)
    env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state))
    log = SANDBOX / "panel.log"
    # БЕЗ --no-tray: значок должен появиться (отказ best-effort, если шины нет)
    p = subprocess.Popen(
        [str(RUST_BIN), "--port", str(PANEL_PORT), "--no-browser"],
        env=env, cwd=str(home), stdout=open(log, "w"), stderr=subprocess.STDOUT,
        text=True, start_new_session=True)

    try:
        # панель обязана работать и без трея
        deadline = time.monotonic() + 40
        up = False
        while time.monotonic() < deadline:
            if p.poll() is not None:
                out = log.read_text() if log.exists() else ""
                raise SystemExit(f"панель завершилась (код {p.returncode}):\n{out}")
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{PANEL_PORT}/api/state", timeout=2) as r:
                    up = r.status == 200
                if up:
                    break
            except Exception:
                time.sleep(0.05)
        check(up, "панель работает (трей не мешает запуску)")

        if not HAVE_GI or not os.environ.get("DBUS_SESSION_BUS_ADDRESS"):
            print("SKIP: gi или сессионная шина недоступны — D-Bus-проверки пропущены")
        else:
            dbus_checks(p, env)
    finally:
        if p.poll() is None:
            try:
                os.killpg(os.getpgid(p.pid), signal.SIGKILL)
            except Exception:
                pass
        try:
            p.wait(timeout=5)
        except Exception:
            pass

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def dbus_checks(panel, env):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    name = f"org.kde.StatusNotifierItem-{panel.pid}-1"

    # --- имя на шине (Python: Gio.bus_own_name)
    owner = ""
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        try:
            reply = bus.call_sync(
                "org.freedesktop.DBus", "/org/freedesktop/DBus",
                "org.freedesktop.DBus", "GetNameOwner",
                GLib.Variant("(s)", (name,)), None,
                Gio.DBusCallFlags.NONE, 2000, None)
            owner = reply.unpack()[0]
            if owner:
                break
        except Exception:
            pass
        time.sleep(0.2)
    check(bool(owner), f"имя {name} на шине (владелец: {owner or 'нет'})")
    if not owner:
        return

    # --- регистрация у watcher'а (org.kde — Plasma на этой машине)
    registered = False
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline and not registered:
        try:
            reply = bus.call_sync(
                "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                "org.freedesktop.DBus.Properties", "Get",
                GLib.Variant("(ss)", ("org.kde.StatusNotifierWatcher",
                                      "RegisteredStatusNotifierItems")),
                None, Gio.DBusCallFlags.NONE, 2000, None)
            items = reply.unpack()[0]
            # записи watcher'а вида «org.kde.StatusNotifierItem-{pid}-1/StatusNotifierItem»
            registered = any(name in str(it) for it in items)
        except Exception:
            pass
        if not registered:
            time.sleep(0.3)
    check(registered, "значок зарегистрирован у watcher'а")

    # --- свойства SNI
    try:
        reply = bus.call_sync(
            name, "/StatusNotifierItem", "org.freedesktop.DBus.Properties", "GetAll",
            GLib.Variant("(s)", ("org.kde.StatusNotifierItem",)), None,
            Gio.DBusCallFlags.NONE, 5000, None)
        props = {k: pval(v) for k, v in reply.unpack()[0].items()}
    except Exception as e:
        check(False, f"GetAll свойств SNI: {e}")
        return
    check(props.get("Category") == "ApplicationStatus", f"Category: {props.get('Category')!r}")
    check(props.get("Id") == "basalt-manager", f"Id: {props.get('Id')!r}")
    check(props.get("Title") == "Basalt Manager", f"Title: {props.get('Title')!r}")
    check(props.get("Status") == "Active", f"Status: {props.get('Status')!r}")
    check(props.get("IconName") == "" and props.get("IconThemePath") == "",
          "IconName/IconThemePath пустые (иконка — IconPixmap)")
    check(props.get("ItemIsMenu") is False, f"ItemIsMenu=False: {props.get('ItemIsMenu')!r}")
    check(props.get("Menu") == "/MenuBar", f"Menu: {props.get('Menu')!r}")
    pix = props.get("IconPixmap") or []
    check(len(pix) == 2 and pix[0][0] == 24 and pix[0][1] == 24
          and len(bytes(pix[0][2])) == 24 * 24 * 4
          and pix[1][0] == 48 and pix[1][1] == 48
          and len(bytes(pix[1][2])) == 48 * 48 * 4,
          f"IconPixmap 24×24 и 48×48: {[(p[0], p[1], len(bytes(p[2]))) for p in pix]}")
    # порядок байт A,R,G,B (сетевой): угол — прозрачный; центр (12,12) —
    # ember (238,99,42) с альфой 255 → (255,238,99,42)
    d = bytes(pix[0][2])
    check(d[3] == 0, "угол иконки — прозрачный (A=0)")
    off = (12 * 24 + 12) * 4
    check(d[off:off + 4] == bytes([255, 238, 99, 42]),
          f"центральный пиксель ARGB: {list(d[off:off + 4])}")

    # --- меню: GetLayout (плоское, 7 пунктов)
    try:
        reply = bus.call_sync(
            name, "/MenuBar", "com.canonical.dbusmenu", "GetLayout",
            GLib.Variant("(iias)", (0, 1, [])), None,
            Gio.DBusCallFlags.NONE, 5000, None)
        revision, (root_id, root_props, children) = reply.unpack()
    except Exception as e:
        check(False, f"GetLayout: {e}")
        return
    check(root_id == 0 and dict(root_props) == {}, f"корень раскладки: id 0, пустые свойства ({root_id})")
    check(len(children) == 7, f"7 пунктов меню: {len(children)}")
    items = {}
    for iid, props_i, _kids in children:
        items[iid] = {k: pval(v) for k, v in dict(props_i).items()}
    check(items.get(1, {}).get("label") == "Basalt Manager"
          and items.get(1, {}).get("enabled") is False,
          f"пункт 1 — заголовок (выключен): {items.get(1)}")
    check(items.get(2, {}).get("type") == "separator"
          and items.get(4, {}).get("type") == "separator"
          and items.get(6, {}).get("type") == "separator",
          "разделители 2/4/6")
    check(items.get(3, {}).get("label") == "Открыть панель",
          f"пункт 3: {items.get(3, {}).get('label')!r}")
    check(items.get(5, {}).get("label") == "Сервер Basalt: не запущен"
          and items.get(5, {}).get("enabled") is False,
          f"пункт 5 — статус (выключен): {items.get(5)}")
    check(items.get(7, {}).get("label") == "Выход", f"пункт 7: {items.get(7, {}).get('label')!r}")

    # --- GetProperty / GetGroupProperties / AboutToShow
    try:
        reply = bus.call_sync(
            name, "/MenuBar", "com.canonical.dbusmenu", "GetProperty",
            GLib.Variant("(is)", (5, "label")), None,
            Gio.DBusCallFlags.NONE, 5000, None)
        check(pval(reply.unpack()[0]) == "Сервер Basalt: не запущен",
              f"GetProperty(5, label): {pval(reply.unpack()[0])!r}")
        # PyGObject не принимает массивы внутри кортежа-конструктора —
        # собираем (ias) через new_tuple
        reply = bus.call_sync(
            name, "/MenuBar", "com.canonical.dbusmenu", "GetGroupProperties",
            GLib.Variant.new_tuple(GLib.Variant("ai", [7, 1, 3]),
                                   GLib.Variant("as", [])),
            None, Gio.DBusCallFlags.NONE, 5000, None)
        entries = reply.unpack()[0]
        check([iid for iid, _ in entries] == [7, 1, 3],
              f"GetGroupProperties — порядок ids клиента: {[iid for iid, _ in entries]}")
        reply = bus.call_sync(
            name, "/MenuBar", "com.canonical.dbusmenu", "AboutToShow",
            GLib.Variant("(i)", (0,)), None,
            Gio.DBusCallFlags.NONE, 5000, None)
        check(reply.unpack()[0] is False, "AboutToShow=False (меню статично)")
    except Exception as e:
        check(False, f"методы меню: {e}")

    # --- «Выход»: Event clicked id=7 → SIGTERM себе → код 143
    try:
        # 'u' — обычный int (не Variant); data — variant с 'i' 0, как у хостов
        bus.call_sync(
            name, "/MenuBar", "com.canonical.dbusmenu", "Event",
            GLib.Variant("(isvu)", (7, "clicked", GLib.Variant("i", 0), 0)),
            None, Gio.DBusCallFlags.NONE, 5000, None)
    except Exception as e:
        check(False, f"Event(7, clicked): {e}")
        return
    rc = None
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        rc = panel.poll()
        if rc is not None:
            break
        time.sleep(0.1)
    check(rc == 143, f"«Выход» из трея — код 143 (128+SIGTERM), получен: {rc}")


if __name__ == "__main__":
    sys.exit(main())
