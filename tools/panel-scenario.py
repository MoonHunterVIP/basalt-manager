#!/usr/bin/env python3
"""Интерактивная проверка веб-интерфейса панели настоящими кликами мыши.

Инструмент поднимает geckodriver (Firefox headless) и проигрывает сценарий из
JSON-файла: шаги — настоящие события указателя (W3C Actions), а не js-вызовы
`.click()`: кнопка проверяется так же, как её проверяет человек мышкой.

    python3 tools/panel-scenario.py --url http://127.0.0.1:8137/ \
            --scenario /tmp/opencode/scen.json --out-dir /tmp/opencode/shots

Формат сценария: список шагов, каждый шаг — объект с полем "do":
  {"do":"open","url":"…"}                       — перейти по адресу
  {"do":"click","sel":"#id"}                    — навести мышь и кликнуть по центру
  {"do":"clickxy","x":N,"y":N}                  — кликнуть по координатам окна
  {"do":"wheel","sel":"#id","dy":200}           — колесо мыши над элементом
  {"do":"js","code":"…","as":"имя"}             — выражение; результат печатается
  {"do":"jsrun","code":"…"}                     — выражение без вывода
  {"do":"wait","ms":N}                          — пауза
  {"do":"shot","name":"step1"}                  — скриншот в out-dir
  {"do":"expect","code":"…"}                    — как js, но false/exception = провал

Все селекторы ищутся через document.querySelector; перед кликом элемент
докручивается в зону видимости.
"""

import argparse
import base64
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

DRIVER = "http://127.0.0.1:4446"


def req(path, method="GET", body=None, timeout=90):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(DRIVER + path, data=data,
                               headers={"Content-Type": "application/json"}, method=method)
    try:
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            return json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        # geckodriver пишет настоящую причину (stale/intercepted/…) в тело 4xx/5xx —
        # без него остаются бесполезные «HTTP Error 400: Bad Request»
        detail = ""
        try:
            j = json.loads(e.read().decode())
            v = j.get("value") or {}
            detail = "%s: %s" % (v.get("error"), v.get("message"))
        except Exception:  # noqa: BLE001
            pass
        raise RuntimeError("HTTP %s %s %s" % (e.code, path, detail or "нет тела ошибки")) from None


def val(resp):
    v = resp.get("value")
    if isinstance(v, dict) and ("error" in v or "errorStatusCode" in v):
        raise RuntimeError("%s: %s" % (v.get("error"), v.get("message")))
    return v


def wait_driver(tried=40):
    last = None
    for _ in range(tried):
        try:
            req("/status", timeout=3)
            return
        except Exception as e:  # noqa: BLE001
            last = e
            time.sleep(0.3)
    raise SystemExit("geckodriver не отвечает: %s" % last)


class Session:
    def __init__(self, w, h):
        sess = val(req("/session", "POST", {"capabilities": {"alwaysMatch": {
            "browserName": "firefox",
            "moz:firefoxOptions": {"args": ["-headless", "--width", str(w), "--height", str(h)]},
        }}}))
        self.sid = sess["sessionId"]

    def d(self, path, method="GET", body=None):
        return req("/session/" + self.sid + path, method, body)

    def js(self, code):
        return val(self.d("/execute/sync", "POST",
                          {"script": "return (function(){%s})();" % code, "args": []}))

    def js_async(self, code):
        """Асинхронный скрипт: код — тело функции драйвера, колбэк — последний аргумент."""
        return val(self.d("/execute/async", "POST", {"script": code, "args": []}))

    def using(self, sel):
        """Селектор: css по умолчанию, 'xpath=…' — xpath (клик по тексту кнопки)."""
        if sel.startswith("xpath="):
            return {"using": "xpath", "value": sel[6:]}
        return {"using": "css selector", "value": sel}

    def rect(self, sel):
        el = val(self.d("/element", "POST", self.using(sel)))
        # W3C-идентификатор элемента — не хардкодим: берём единственный ключ ответа
        key = next(k for k in el if k.startswith("element-"))
        r = val(self.d("/element/%s/rect" % el[key]))
        return el, r

    def _find_js(self, sel):
        if sel.startswith("xpath="):
            return ("document.evaluate('%s',document,null,XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,null)"
                    ".snapshotItem(0)" % sel[6:].replace("'", "\\'"))
        return "document.querySelector('%s')" % sel.replace("'", "\\'")

    def _reveal_js(self, sel):
        # behavior:'instant' обязателен: в CSS панели scroll-behavior:smooth,
        # и координаты, снятые в середине анимации, устаревают к моменту клика.
        # шапка панели sticky (z-index:20) — «прокрутить к центру» ставит кнопку
        # ровно под шапку, и клик приземляется в header: после прокрутки
        # разворачиваем элемент из-под любой залипающей полосы
        return ("var e=%s; if(!e)return null;"
                "e.scrollIntoView({block:'center',behavior:'instant'});"
                "var r=e.getBoundingClientRect();var y=r.top;"
                "document.querySelectorAll('header,aside,.set-nav-wrap').forEach(function(s){"
                "var c=getComputedStyle(s);if(c.position!=='sticky'&&c.position!=='fixed')return;"
                "var q=s.getBoundingClientRect();"
                "if(q.height>0&&q.top<=y&&q.bottom>=y&&r.left<q.right&&r.right>q.left)"
                "y=Math.min(y,q.bottom+8);});"
                "if(y!==r.top)window.scrollBy(0,r.top-y);"
                "r=e.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2];"
                % self._find_js(sel))

    def _hit_js(self, sel, x, y):
        """попадёт ли указатель в цель — иначе кликаем вслепую"""
        return ("var p=document.elementFromPoint(%s,%s);var e=%s;"
                "return !!e && !!p && (p===e||e.contains(p)||p.contains(e));"
                % (int(x), int(y), self._find_js(sel)))

    def scroll_into(self, sel):
        self.js(self._reveal_js(sel))
        time.sleep(0.3)

    def click(self, sel):
        # W3C click элемента: драйвер сам докручивает и проверяет, что клик
        # реально приземлился в элемент (перехват чужой подложкой = ошибка).
        # панель перерисовывает строки по опросу — ссылка может устареть
        # между поиском и кликом, поэтому поиск+клик повторяем до трёх раз
        last = None
        for _ in range(3):
            try:
                el = val(self.d("/element", "POST", self.using(sel)))
                key = next(k for k in el if k.startswith("element-"))
                self.d("/element/%s/click" % el[key], "POST", {})
                return
            except (RuntimeError, urllib.error.HTTPError) as e:
                last = e
                time.sleep(0.4)
        # собственный отступ от sticky-шапки W3C-клик не учитывает — второй
        # заход настоящим указателем по координатам, снятым после прокрутки
        last = self._pointer_click(sel, last)
        raise last

    def _pointer_click(self, sel, err):
        """указатель по центру элемента; курсор ставим только если точка
        действительно принадлежит цели — иначе прогон «кликает вслепую» и
        шаги валятся каскадом без внятной ошибки"""
        for _ in range(3):
            xy = self.js(self._reveal_js(sel))
            if not xy:
                break
            time.sleep(0.25)
            if self.js(self._hit_js(sel, xy[0], xy[1])):
                self.pointer([("move", xy[0], xy[1]),
                              ("down", xy[0], xy[1]), ("up", xy[0], xy[1])])
                return err
            time.sleep(0.3)
        raise RuntimeError("не удалось подвести указатель к элементу %s (%s)"
                           % (sel, getattr(err, "args", "") and err or "не найден"))

    def clickptr(self, sel):
        # нативный <select> geckodriver кликом элемента не открывает — нужен
        # настоящий указатель: move/down/up по центру (фокус и раскрывают список).
        # прокрутку и замер делаем одним JS-вызовом: между тиками опроса панель
        # перерисовывается, и координаты, снятые в двух разных запросах, устаревают
        self._pointer_click(sel, RuntimeError("элемент не найден: %s" % sel))

    def clickxy(self, x, y):
        self.pointer([("move", x, y), ("down", x, y), ("up", x, y)])

    def pointer(self, steps):
        acts = [{"type": "pointer", "id": "m", "parameters": {"pointerType": "mouse"}, "actions": []}]
        a = acts[0]["actions"]
        for s in steps:
            if s[0] == "move":
                a.append({"type": "pointerMove", "duration": 80, "x": int(s[1]), "y": int(s[2])})
            elif s[0] in ("down", "up"):
                a.append({"type": "pointerDown" if s[0] == "down" else "pointerUp", "button": 0})
            a.append({"type": "pause", "duration": 40})
        self.d("/actions", "POST", {"actions": acts})

    def wheel(self, sel, dy):
        self.scroll_into(sel)
        _, r = self.rect(sel)
        x, y = int(r["x"] + r["width"] / 2.0), int(r["y"] + r["height"] / 2.0)
        self.d("/actions", "POST", {"actions": [{
            "type": "wheel", "id": "w",
            "actions": [{"type": "scroll", "x": x, "y": y, "deltaX": 0, "deltaY": dy, "duration": 200},
                        {"type": "pause", "duration": 50}]},
            {"type": "pointer", "id": "m", "parameters": {"pointerType": "mouse"},
             "actions": [{"type": "pointerMove", "duration": 1, "x": x, "y": y}]}]})

    def shot(self, path):
        png = base64.b64decode(val(self.d("/screenshot")))
        with open(path, "wb") as fh:
            fh.write(png)


def panel_engine_url(url):
    """Порт движка, к которому панель шлёт /v1/load и /v1/unload."""
    base = url.rsplit("/api", 1)[0].rstrip("/")
    if not base.endswith("/"):
        base += "/"
    with urllib.request.urlopen(base + "api/state", timeout=5) as resp:
        st = json.loads(resp.read().decode())
    return ((st.get("server") or {}).get("url")) or ""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", default="http://127.0.0.1:8137/")
    ap.add_argument("--scenario", required=True)
    ap.add_argument("--out-dir", default="/tmp/opencode/shots")
    ap.add_argument("--size", default="1500,950")
    ap.add_argument("--allow-live-engine", action="store_true",
                    help="не останавливать прогон, если панель указывает на живой движок")
    args = ap.parse_args()

    # страховка от дорогого промаха: стендовый прогон не должен уметь
    # остановить или перегрузить живой сервер на 8080
    try:
        eng = panel_engine_url(args.url)
    except Exception as e:  # noqa: BLE001
        eng = "?" + str(e)
    if eng.startswith("http://127.0.0.1:8080") and not args.allow_live_engine:
        raise SystemExit("панель управляет движком на 8080 (живой сервер) — прогон запрещён. "
                         "переведите стенд на свой порт (net_port в settings.json)")
    print("движок стенда:", eng)

    os.makedirs(args.out_dir, exist_ok=True)
    proc = subprocess.Popen(["geckodriver", "--port", "4446", "--log", "error"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    failed = 0
    try:
        wait_driver()
        w, h = (int(x) for x in args.size.split(","))
        s = Session(w, h)
        s.js("return true;")
        steps = json.load(open(args.scenario))
        for n, st in enumerate(steps, 1):
            kind = st.get("do")
            try:
                if kind == "open":
                    s.d("/url", "POST", {"url": st["url"]})
                    time.sleep(st.get("sleep", 2.0))
                elif kind == "resize":
                    # W3C: размер окна задаёт драйвер, window.resizeTo в geckodriver игнорируется
                    s.d("/window/rect", "POST", {"width": st["w"], "height": st["h"]})
                    time.sleep(st.get("sleep", 0.4))
                elif kind == "click":
                    s.click(st["sel"])
                    time.sleep(st.get("sleep", 0.4))
                elif kind == "clickptr":
                    s.clickptr(st["sel"])
                    time.sleep(st.get("sleep", 0.4))
                elif kind == "clickxy":
                    s.clickxy(st["x"], st["y"])
                    time.sleep(st.get("sleep", 0.4))
                elif kind == "wheel":
                    s.wheel(st["sel"], st.get("dy", 150))
                    time.sleep(st.get("sleep", 0.4))
                elif kind == "wait":
                    time.sleep(st["ms"] / 1000.0)
                elif kind in ("js", "expect"):
                    out = s.js(st["code"])
                    tag = "expect" if kind == "expect" else "js"
                    print("%-3d %-7s %s" % (n, tag, json.dumps(out, ensure_ascii=False)[:400]))
                    if kind == "expect" and not out:
                        failed += 1
                        print("    ^^ ПРОВАЛ ожидания: %s" % st.get("why", ""))
                elif kind in ("jsa", "expecta"):
                    out = s.js_async(st["code"])
                    tag = "expecta" if kind == "expecta" else "jsa"
                    print("%-3d %-7s %s" % (n, tag, json.dumps(out, ensure_ascii=False)[:400]))
                    if kind == "expecta" and not out:
                        failed += 1
                        print("    ^^ ПРОВАЛ ожидания: %s" % st.get("why", ""))
                elif kind == "jsrun":
                    s.js(st["code"])
                elif kind == "scrollInto":
                    s.scroll_into(st["sel"])
                    time.sleep(st.get("sleep", 0.3))
                elif kind == "shot":
                    p = os.path.join(args.out_dir, st["name"] + ".png")
                    s.shot(p)
                    print("%-3d %-7s %s" % (n, "shot", p))
                else:
                    raise RuntimeError("неизвестный шаг: %r" % kind)
            except Exception as e:  # noqa: BLE001
                failed += 1
                print("%-3d %-7s ШАГ №%d (%s): %s" % (n, "ERROR", n, kind, e))
        # ошибки интерфейса (#js-error) — отдельная строка итога
        jserr = s.js("var e=document.getElementById('js-error');return e?e.textContent.trim():'';")
        print("js-error:", jserr or "нет")
        if jserr:
            failed += 1
    finally:
        proc.terminate()
        proc.wait(timeout=5)
    print("ИТОГ:", "провалов %d" % failed if failed else "все шаги прошли")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
