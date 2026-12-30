/* ==========================================================================
   Basalt Manager 2.0 — ядро интерфейса.

   Здесь живёт всё, что не относится к одному разделу: языки, обмен с панелью,
   модель представления и адаптер снимка, каталог и помощники по пакам,
   уведомления, модальные окна, навигация, тема, клавиатура и доступность.

   Порядок загрузки задаёт app.html, точку входа — app.js.
   ========================================================================== */
(function () {
  'use strict';

  const B = window.Basalt = window.Basalt || {};
  const $ = (sel, root) => (root || document).querySelector(sel);
  const $$ = (sel, root) => Array.from((root || document).querySelectorAll(sel));
  B.$ = $; B.$$ = $$;

  /* ==========================================================================
     Языки

     Ключом перевода служит сам русский текст: он же и есть значение по
     умолчанию, отдельного словаря «ru» нет. Если файл перевода не пришёл,
     интерфейс остаётся русским, а не покрывается ключами вида «catalog_title».

     Подстановки идут по номерам ({0}, {1}), а не склейкой кусочков: порядок
     слов в китайском или турецком не совпадает с русским, и фраза из кусочков
     на любом языке выглядит машинной.
     ====================================================================== */
  const i18n = B.i18n = { lang: 'ru', dict: Object.create(null) };

  function t(key) {
    let s = i18n.dict[key] != null ? i18n.dict[key] : String(key);
    for (let i = 1; i < arguments.length; i++) {
      const v = arguments[i];
      if (v && typeof v === 'object') {
        /* Именованные подстановки ({ram}, {cells}) — для фраз, где переводу
           нужно менять части местами. Порядок аргументов при этом свободный,
           и переводчик не обязан помнить, каким по счёту шёл параметр. */
        Object.keys(v).forEach(k => { s = s.split('{' + k + '}').join(v[k]); });
      } else {
        s = s.split('{' + (i - 1) + '}').join(v);
      }
    }
    return s;
  }

  /* Формы множественного числа задаются по-русски (одна/несколько/много), а
     выбираются по правилу ЯЗЫКА ПЕРЕВОДА: у английского и китайского своя
     категория «other», и для неё верна русская форма «много» («files»,
     «文件»). Словарь перевода поэтому хранит все три формы. */
  let plurals = null;
  function plural(n, one, few, many) {
    if (!plurals) plurals = new Intl.PluralRules(i18n.lang, { type: 'cardinal' });
    const c = plurals.select(Math.abs(Math.trunc(Number(n) || 0)));
    return t(c === 'one' ? one : c === 'few' || c === 'two' ? few : many, fmtInt(n));
  }

  /* Языки интерфейса — тот же набор и порядок, что в settings.UI_LANGS.
     Название каждого языка написано на нём самом: «Русский» в любом языке
     выглядит одинаково, и переводить его не нужно (i18n-local). */
  B.LANGS = [
    { code: 'ru', name: 'Русский' },  // i18n-local
    { code: 'en', name: 'English' },
    { code: 'es', name: 'Español' },
    { code: 'it', name: 'Italiano' },
    { code: 'ko', name: '한국어' },
    { code: 'tr', name: 'Türkçe' },
    { code: 'zh', name: '中文' },
  ];

  /* Смена языка. Язык живёт в настройках панели, а не в браузере: его читают
     ещё и трей, и вопросы удаления, и TUI. Тот же механизм, что в 1.x:
     `?lang=` на корневом адресе запоминается сервером и страница приходит с
     нужным словарём. Менять язык на лету нельзя — слишком много текста уже
     отрисовано, и частичная подмена оставила бы «полупереведённый» экран. */
  function setLang(code) {
    if (code === i18n.lang) return;
    saveResumeState();
    location.href = '/?lang=' + encodeURIComponent(code);
  }

  /* Переход с `/?lang=` перезагружает страницу целиком, и интерфейс вернулся
     бы на главную: посреди мастера — закрыть мастер, посреди настроек —
     потерять вкладку. Перед уходом запоминаем «где стояли», boot() читает это
     состояние один раз и тут же стирает ключ (ключ живой только между
     перезагрузками, а не между запусками панели). */
  function saveResumeState() {
    const wiz = B.wizard && B.wizard.isOpen && B.wizard.isOpen()
      ? { step: B.wizard.step, maxStep: B.wizard.maxStep } : null;
    const snap = {
      view: state.view,
      setPanel: state.view === 'settings' && B.settings && B.settings.currentPanel ? B.settings.currentPanel() : null,
      modelTab: state.view === 'models' ? state.modelTab : null,
      wizard: wiz,
      scroll: window.scrollY || document.documentElement.scrollTop || 0,
    };
    try { localStorage.setItem('basalt.ui-resume', JSON.stringify(snap)); } catch (e) { /* приватный режим — просто потеряем позицию */ }
  }

  function loadLang(code) {
    i18n.lang = code;
    plurals = null;
    document.documentElement.lang = code;
    if (code === 'ru') return Promise.resolve();
    return get('/i18n/' + code + '.json').then(dict => {
      if (dict && typeof dict === 'object') i18n.dict = dict;
    }, e => {
      console.warn('[i18n] словарь %s не загрузился (%s) — интерфейс остаётся русским', code, e.message);
    });
  }

  /* ---------------- Перевод подписей самой разметки ----------------
     Часть текста живёт прямо в app.html: его не рисует ни один модуль, и
     выносить каждую подпись в JS означало бы разнести разметку по модулям.
     Поэтому словарь применяется к самому документу: меняются узлы текста и
     служебные атрибуты, но только когда строка совпала с ключом целиком.
     Частичных совпадений не делаем — текст, собранный модулем на ходу,
     подменять нельзя, там переводом уже занимается модуль.

     Внутри svg, script, style и template ничего не меняем: в svg лежат
     служебные описания иконок, а template модули копируют в DOM уже после
     переводчика (свой текст они переводят сами). */
  const I18N_ATTRS = ['title', 'placeholder', 'aria-label'];
  const I18N_SKIP = ['script', 'style', 'svg', 'template', 'noscript'];
  /* Ключ в разметке мог быть написан через перенос строки и отступ — ключи
     словаря нормализованы так же (см. tools/i18n-scan.py). */
  const i18nKey = s => (s || '').replace(/\s+/g, ' ').trim();

  B.localizeStatic = function () {
    const dict = i18n.dict;
    if (i18n.lang === 'ru' || !dict || !Object.keys(dict).length) return 0;
    let done = 0;
    /* Абзацы со склейкой внутри (фраза разорвана <code> или <b> на куски)
       переводит элемент целиком: по частям порядок слов теряется. Ключом
       служит его собственный innerHTML, поэтому разметку не приходиться
       дублировать в атрибуте, а перевод сохраняет теги. Такие абзацы помечены
       в разметке атрибутом data-t — он же говорит сканеру перевода, что это
       один ключ (см. tools/i18n-scan.py). */
    for (const el of $$('[data-t]')) {
      const val = dict[i18nKey(el.innerHTML)];
      if (val != null && String(val) !== el.innerHTML) { el.innerHTML = String(val); done++; }
    }
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT, {
      acceptNode(el) {
        const tag = (el.tagName || '').toLowerCase();
        if (I18N_SKIP.indexOf(tag) >= 0 || el.hasAttribute('data-t')) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      },
    });
    for (let el = walker.nextNode(); el; el = walker.nextNode()) {
      for (const node of Array.prototype.slice.call(el.childNodes)) {
        if (node.nodeType !== Node.TEXT_NODE) continue;
        const val = dict[i18nKey(node.nodeValue)];
        if (val != null && String(val) !== node.nodeValue) { node.nodeValue = String(val); done++; }
      }
      for (const attr of I18N_ATTRS) {
        const raw = el.getAttribute(attr);
        if (raw == null) continue;
        const val = dict[i18nKey(raw)];
        if (val != null && String(val) !== raw) { el.setAttribute(attr, String(val)); done++; }
      }
    }
    return done;
  };

  /* ==========================================================================
     Обмен с панелью

     Один источник правды — снимок `GET /api/state`, который панель держит
     свежим (её фоновый поток пересобирает снимок после любого POST). Интерфейс
     ничего не хранит «про запас» и не догадывается о результате действия:
     POST только вызывает действие, следующий снимок приносит новое состояние.
     Ждать ответа POST ради отрисовки нельзя — «Запустить сервер» отвечает
     мгновенно, а «Скачать модель» идёт минуты.
     ====================================================================== */
  function get(path) {
    return fetch(path, { headers: { Accept: 'application/json' }, credentials: 'same-origin' }).then(r => {
      if (!r.ok) throw new Error(t('Панель ответила {0}', r.status));
      return (r.headers.get('Content-Type') || '').indexOf('json') >= 0 ? r.json() : r.text();
    }, () => { throw new Error(t('Панель не отвечает')); });
  }

  /* POST действия. `ok: false` превращается в исключение с текстом панели,
     чтобы вызывающему не приходилось каждый раз проверять одно и то же. */
  function post(path, body) {
    return fetch(path, {
      method: 'POST', credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify(body || {}),
    }).then(r => r.json().catch(() => null), () => { throw new Error(t('Панель не отвечает')); })
      .then(data => {
        if (!data) throw new Error(t('Панель вернула непонятный ответ'));
        if (data.ok === false) throw new Error(data.message || t('Панель отклонила запрос'));
        return data;
      });
  }

  /* Действие, которое обязано что-то сказать пользователю при сбое связи.
     Успех чаще видно по изменившемуся снимку, поэтому текст успеха оставляет
     себе вызывающий. `opts.quiet` — вызывающий сам объяснит причину своими
     словами (иначе на сбое запуска в стеке вставало два одинаковых тоста). */
  function act(path, body, opts) {
    touch();
    return post(path, body).catch(e => {
      if (!(opts && opts.quiet)) toast(t('Действие не выполнено'), e.message || String(e), 'err');
      throw e;
    }).then(r => { poll(); return r; });
  }

  B.get = get; B.post = post; B.act = act;
  B.t = t; B.plural = plural; B.setLang = setLang; B.loadLang = loadLang;

  /* ==========================================================================
     Модель представления и адаптер снимка

     Снимок панели — плоский JSON подсистем (server, engine, launch, models,
     net, hw, …). Модули читают `state`, и адаптер ниже — единственное место,
     где эти два мира встречаются: поле снимка здесь получает имя, под которым
     его ждёт интерфейс. Правило одно: чего нет в снимке, интерфейс не выдумывает.
     ====================================================================== */
  const state = B.state = {
    /* --- только клиент: что открыто, что набрано в фильтре --- */
    view: 'main',
    modelTab: 'catalog',
    theme: document.documentElement.dataset.theme === 'light' ? 'light' : 'dark',
    lang: 'ru',
    winClose: 'tray',
    mapPaused: false,
    catalog: { query: '', family: 'all', kind: 'all', sort: 'fit', open: new Set(), shut: new Set(), muBusy: false, muChecked: false },
    /* Подбор рекомендаций: 'pc' — для этого компьютера, 'custom' — для другой
       конфигурации, которую пользователь задаёт сам. */
    recCfg: { mode: 'pc', vram: 16, ram: 64 },
    wizard: null,

    /* --- пульт запуска: выбранное (current) и сохранённое (saved) --- */
    /* Пульт: `current` — что показано в контролах, `saved` — что записано в
       конфиге движка. До первой правки пользователя пульт зеркалит конфиг
       (см. applySnapshot): иначе плашка «параметры изменены» горела бы всегда,
       а запуск шёл бы не с теми настройками, что лежат в файле. */
    current: { model: '', ctx: 0, vram: 'full', kv: 'nvfp4', vision: false },
    saved: { model: '', ctx: 0, vram: 'full', kv: 'nvfp4', vision: false, reserveMib: 0 },
    touched: { launch: false },
    running: false, loading: false, loadedFile: null, pendingFile: null,

    /* --- всё ниже заполняет адаптер --- */
    installed: [],
    downloads: [],
    diskFreeGB: 0,
    freeSpaceNote: '',
    modelsDir: '', engineDir: '', stateDir: '',
    /* Сеть: `pub/port/keyOn` — что применено сейчас (читаем из снимка),
       `saved` — то же самое для сравнения с правками в контролах, `key` —
       значение ключа, если пользователь его запрашивал (`GET /api/key`). */
    net: {
      pub: false, port: 8080, keyOn: false, key: '', auto: true,
      saved: { pub: false, port: 8080, keyOn: false },
      restartNeeded: false, urlLocal: '', urlLan: '', lanIp: '',
    },
    clients: [],
    engine: { version: null, latest: null, available: false, auto: false, archives: [] },
    manager: {
      version: '', latest: null, available: false, auto: false, mode: '', notes: '',
      canApply: false, checking: false, active: false, error: null, done: false,
      message: null, checked: 0, got: 0, total: 0, note: '', notify: null,
    },
    snap: null,          // последний снимок целиком: разделам удобно читать редкие поля напрямую
    panelOk: false,      // последний ответ /api/state пришёл (иначе данные устарели)
    /* Подсистемы снимка, которые раздел «Настройки» читает как есть: ход
       обновления движка, операции с архивами версий и переноса, окно программы. */
    hw: null, pc: null, fork: null, update: {}, versions: { store: [], op: {} },
    moves: {}, window: {}, shortcut: false,
    log: '', isWindows: false, appimage: false,
    advice: null, adviceByModel: {},
    stats: null,         // срез движка для пульта и карты (пока движок отвечает)
    metrics: null,       // целый срез /metrics: карта экспертов, слоты, история железа
    metricsAt: 0,        // когда метрики пришли в последний раз
    server: { running: false, ready: false, pid: null, url: '', launcher: '' },
  };

  B.isInstalled = file => state.installed.some(x => x.file === file);

  /* ---------------- сайдбар: этот ПК и версии ----------------
     Панель знает и операционную систему (её показывает трей и вопросы
     удаления), и форк движка под эту видеокарту — строку CC показываем только
     когда форк определён, иначе ряд пустой и сбивает с толку. */
  function renderSide() {
    const pc = state.pc || {}, hw = state.hw || {}, fork = state.fork || {};
    const set = (id, text) => { const el = document.getElementById(id); if (el) el.textContent = text; };
    set('sp-os', pc.os || '—');
    set('sp-kern', pc.kernel || '—');
    set('sp-cpu', (hw.cpu || {}).model ? shortCpu(hw.cpu.model) : '—');
    set('sp-ram', hw.ram && hw.ram.total ? fmtGiB(hw.ram.total, 0) : '—');
    set('sp-gpu', (hw.gpu || {}).name ? shortGpu(hw.gpu.name) : B.t('видеокарта не найдена'));
    document.getElementById('sp-cc-row').hidden = !fork.cc;
    set('sp-cc', fork.cc ? 'sm_' + String(fork.cc).replace('.', '') + (fork.fork_name ? ' · ' + fork.fork_name : '') : '');
    const disk = hw.disk || {};
    set('sp-disk', [disk.mount, disk.fs].filter(Boolean).join(' · ') || '—');
    set('foot-mgr-ver', 'Basalt Manager ' + (state.manager.version || ''));
    // версия движка лучше всего знает он сам: установленная на диске и та, что
    // сейчас держит модель, могут различаться до следующего перезапуска
    const run = (state.metrics && state.metrics.engine && state.metrics.engine.engine) || null;
    const ver = state.engine.version || run;
    set('foot-engine-ver', B.t('движок {0}', ver || '—') + (run && state.engine.version && run !== state.engine.version ? ' · ' + B.t('в работе {0}', run) : ''));
    /* Раздел «О программе» и подвал: те же версии, что сайдбар, — два
       источника одних и тех же чисел однажды обязательно разойдутся. */
    set('about-mgr-ver', state.manager.version || '—');
    set('about-engine', ver ? ver + (fork.fork_name ? ' · ' + fork.fork_name : '') + (fork.cc ? ' · sm_' + String(fork.cc).replace('.', '') : '') : '—');
    set('foot-ver', state.manager.version || 'Basalt Manager');
  }
  B.renderSide = renderSide;

  /* Имя процессора в тесной колонке: «AMD Ryzen 9 9900X 12-Core Processor»
     не влезает, а маркетинговое «12-Core Processor» ничего не добавляет. */
  function shortCpu(model) {
    return String(model).replace(/\s+\d+-Core\s+Processor$/i, '').replace(/^(AMD|Intel)\s+/i, '').trim();
  }
  function shortGpu(name) {
    return String(name).replace(/^NVIDIA\s+(GeForce\s+)?/i, '').trim();
  }
  B.shortCpu = shortCpu; B.shortGpu = shortGpu;
  /* Целая ли модель: панель сама решает, можно ли файл запускать (прерванную
     закачку запускать нечем), и говорит почему. */
  B.installable = file => {
    const m = state.installed.find(x => x.file === file);
    return !!m && m.ok !== false;
  };

  /* -------- адаптер: снимок /api/state → state -------- */
  const GB = 1e9, GIB = 1024 * 1024 * 1024;

  /* Запись закачки: панель отдаёт счётчики байт, интерфейс работает с
     «скачано/всего/скорость» и состоянием одним словом. */
  function downloadRow(r) {
    const status = r.done ? 'done' : r.cancelled ? 'cancelled' : r.paused ? 'paused'
      : r.error ? 'error' : r.active ? 'running' : 'queued';
    return {
      file: r.file, doneBytes: r.got || 0, total: r.total || 0, speed: r.rate || 0,
      percent: r.percent, status, error: r.error || null, queued: !!r.queued,
      finished: r.finished || 0,
    };
  }

  function truthy(v) { return v === true || v === 'dynamic' || (typeof v === 'string' && v !== '' && v.toLowerCase() !== 'off'); }

  B.applySnapshot = function (s) {
    if (!s || s.error) return;
    state.snap = s;
    state.lang = s.ui_lang || 'ru';

    /* --- сервер и движок: «работает» значит «отвечает», а не «есть процесс» --- */
    const srv = s.server || {}, eng = s.engine || {};
    state.server = { running: !!srv.running, ready: !!srv.ready, pid: srv.pid == null ? null : srv.pid, url: srv.url || '', launcher: srv.launcher || '' };
    state.running = !!srv.running && !!srv.ready;
    state.loading = !!srv.running && eng.ok === true && eng.state === 'loading';
    const held = (s.models && s.models.installed || []).find(m => m.running);
    state.loadedFile = held ? held.name : null;
    /* Модель, которую ждут: движок называет алиас, интерфейс оперирует именами
       файлов — связывает их список установленных моделей. */
    state.pendingFile = state.loading
      ? ((s.models && s.models.installed || []).find(m => m.alias === eng.model) || {}).name || state.loadedFile
      : null;

    /* --- модели --- */
    setCatalog((s.models && s.models.catalog) || []);
    state.installed = (s.models.installed || []).map(m => ({
      file: m.name, name: m.name, alias: m.alias, size: m.size, human: m.human,
      running: !!m.running, ok: m.ok, reason: m.reason, canDl: m.can_dl, percent: m.percent,
      ctx: m.ctx, kv: m.kv, vision: m.vision, visionOk: m.vision_ok,
    }));
    state.downloads = (s.models.dl || []).map(downloadRow);

    /* --- пульт: сохранённые параметры запуска --- */
    const l = s.launch || {};
    const hw = s.hw || {};
    const cores = (hw.cpu || {}).cores || 0;
    const pw = l.pool_workers || 0;
    const saved = state.installed.find(m => m.file === l.file) || {};
    state.saved = {
      model: state.running && state.loadedFile ? state.loadedFile : (l.file || ''),
      ctx: l.ctx || 0,
      // режим размещения тот же, что в 1.x: все ядра — «вся память», часть
      // ядер отдана системе — «оставить место другим»
      vram: (pw > 0 && cores > 0) ? (pw >= cores ? 'full' : 'res') : (l.reserve_mib > 0 ? 'res' : 'full'),
      kv: l.kv || 'nvfp4',
      vision: l.vision != null ? truthy(l.vision) : truthy(saved.vision),
    };
    state.saved.reserveMib = l.reserve_mib || 0;
    if (state.touched.launch) {
      // выбор пользователя мог устареть: файл удалили или закачку прервали
      if (!B.isInstalled(state.current.model)) {
        state.current.model = state.saved.model || (state.installed[0] || {}).file || '';
      }
    } else {
      state.current = { model: state.saved.model, ctx: state.saved.ctx,
        vram: state.saved.vram, kv: state.saved.kv, vision: state.saved.vision };
    }
    state.advice = l.advice || null;
    state.adviceByModel = l.advice_by_model || {};

    /* --- сеть и клиенты ---
       Здесь то, что записано в настройках панели и что уже применил движок.
       Контролы раздела «API» (не сохранённые правки) живёт у своего модуля. */
    const n = s.net || {};
    state.net.pub = n.mode === 'lan';
    state.net.port = n.port || 8080;
    state.net.keyOn = !!n.key_on;
    state.net.auto = s.client_auto !== false;
    state.net.saved = { pub: state.net.pub, port: state.net.port, keyOn: state.net.keyOn };
    state.net.restartNeeded = !!n.restart_needed;
    state.net.urlLocal = n.url_local || '';
    state.net.urlLan = n.url_lan || '';
    state.net.lanIp = n.lan_ip || '';
    /* Карточка клиента: id, имя, куда пишется конфиг и есть ли в файле наш
       блок. «записан» определяет панель, глядя в сам конфиг, а не по памяти. */
    state.clients = Array.isArray(s.clients) ? s.clients.slice() : [];

    /* --- железо, пути, версии --- */
    state.hw = s.hw || null;
    state.pc = s.pc || null;
    state.fork = s.fork || null;
    state.modelsDir = s.models_dir || '';
    state.engineDir = s.engine_dir || '';
    state.stateDir = s.state_dir || '';
    /* Хвост журнала сервера: панель отдаёт последние ~6 КБ server.log — ровно
       как в 1.x, ничего не досочиняем. */
    state.log = s.log || '';
    state.diskFreeGB = Math.max(0, Math.round(((hw.disk || {}).free || 0) / GB));
    state.freeSpaceNote = hw.disk && hw.disk.free != null
      ? t('свободно {0} ГБ', String(state.diskFreeGB)) : '';
    state.moves = s.moves || {};
    state.update = s.update || {};
    state.versions = s.versions || { store: [], op: {} };
    state.window = s.window || {};
    state.shortcut = !!s.shortcut;
    state.winClose = state.window.close === 'quit' ? 'quit' : 'tray';
    state.isWindows = !!s.is_windows;
    state.appimage = !!s.appimage;

    const upd = state.update;
    state.engine.version = s.engine_version || upd.installed_tag || null;
    state.engine.latest = upd.latest || null;
    state.engine.available = !!upd.available;
    state.engine.auto = !!upd.auto_check;
    state.engine.archives = (state.versions.store || []).map(v => v.tag);

    const mu = s.manager_update || {};
    state.manager = {
      version: mu.version || s.manager_version || '', latest: mu.latest || null,
      available: !!mu.available, auto: !!mu.auto_check, mode: mu.mode || '',
      notes: mu.notes || '', asset: mu.asset || null, file: mu.file || '',
      /* «применить» можно, только когда файл уже скачан и менеджер установлен
         как копия в системе (панель знает это сама, см. manager::snapshot) */
      canApply: !!mu.can_apply, checking: !!mu.checking, active: !!mu.active,
      error: mu.error || null, done: !!mu.done, message: mu.message || null,
      checked: mu.checked || 0, got: mu.got || 0, total: mu.total || 0,
      note: mu.note || '', noteArgs: mu.note_args || {}, notify: mu.notify || null,
    };

    /* --- графики: только пока движок отвечает, иначе рисовать нечего --- */
    state.stats = eng.ok === true ? eng : null;
  };

  /* Ключ доступа к API панель отдаёт только по прямому запросу (в снимке его
     нет намеренно). Нужен для поля «ключ» и для кнопок «Скопировать конфиг». */
  B.loadKey = function () {
    return get('/api/key').then(r => { state.net.key = (r && r.key) || ''; }, () => { state.net.key = ''; });
  };

  /* -------- опрос снимка -------- */
  let pollTimer = null, offline = false;

  function poll() {
    return get('/api/state').then(s => {
      if (offline) { offline = false; resumeNotice(); }
      state.panelOk = true;
      B.applySnapshot(s);
      B.render();
    }, () => {
      state.panelOk = false;
      /* Панель закрыли или она перезапускается: одно уведомление, не очередь. */
      if (!offline) { offline = true; panelOffline(); }
    });
  }

  /* Частота 1 Гц — как таймер пульта в 1.2: графики движка приходят тем же
     потоком, а лишний опрос только греет процессор. Неактивную вкладку не
     трогаем вовсе, на возврате подтягиваем сразу. */
  B.watch = function () {
    if (pollTimer) clearInterval(pollTimer);
    pollTimer = setInterval(() => { if (!document.hidden) { poll(); pollMetrics(); } }, 1000);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) { poll(); pollMetrics(); } });
    return poll();
  };
  /* Сразу после действия: пользователю нечего ждать следующую секунду. */
  B.refresh = poll;

  /* ---------------- Метрики движка ----------------
     Карта экспертов, слоты запросов и история железа — сотни чисел на каждую
     перерисовку, поэтому в снимок состояния они не входят: панель отдаёт их
     отдельным маршрутом /api/metrics, и мы спрашиваем их с той же частотой.
     Подписчики ниже нужны, чтобы модули перерисовывались ровно тогда, когда
     приходят новые числа, а не по своему отдельному таймеру. */
  const metricsSubs = [];
  B.onMetrics = function (fn) { metricsSubs.push(fn); };
  /* Есть ли свежие метрики: движок мог закрыться между снимками, и тогда
     карте нечего рисовать — она честно говорит об этом сама. */
  B.metricsFresh = function (maxAge) {
    return !!state.metrics && state.metrics.ok !== false &&
      (Date.now() - (state.metricsAt || 0)) <= (maxAge || 3000) * 1000;
  };
  let metricsBusy = false;
  function pollMetrics() {
    if (metricsBusy || offline || document.hidden) return;
    metricsBusy = true;
    get('/api/metrics').then(m => {
      state.metrics = m || null;
      state.metricsAt = Date.now();
    }, () => { state.metrics = null; }).then(() => {
      metricsBusy = false;
      // подписчики не должны ронять опрос: ошибка одного модуля не видна другим
      metricsSubs.forEach(fn => {
        try { fn(state.metrics); } catch (e) { console.error('[metrics] модуль', e); }
      });
    });
  }

  /* Действие началось: даём снимку перерисоваться как можно скорее. */
  let touchTimer = null;
  function touch() {
    if (touchTimer) clearTimeout(touchTimer);
    touchTimer = setTimeout(() => { touchTimer = null; poll(); }, 350);
  }
  B.touch = touch;

  let offlineToast = null;
  function panelOffline() {
    if (offlineToast && offlineToast.isConnected) return;
    offlineToast = toast(t('Панель не отвечает'), t('Менеджер закрыт или перезапускается — данные перестали обновляться.'),
      'err', { persistent: true, actions: [{ label: t('Повторить'), className: 'subtle', onClick: () => location.reload() }] });
  }
  function resumeNotice() {
    if (offlineToast && offlineToast.isConnected) {
      offlineToast.classList.add('is-leaving');
      setTimeout(() => offlineToast.remove(), 190);
    }
    offlineToast = null;
    toast(t('Связь с панелью восстановлена'), '', 'ok');
  }

  /* ==========================================================================
     Каталог и модели

     Каталог отдаёт панель (`models.catalog`): он зависит от языка и от паков,
     добавленных пользователем. Ограничение контекста и авторы приходят оттуда
     же — их знает справочник архитектур на сервере (`spec.rs`), поэтому в
     интерфейсе нет ни одного лимита «на глаз».
     ====================================================================== */
  const CATALOG = B.CATALOG = [];
  const PACKS = B.PACKS = new Map();
  let catalogSig = '';

  /* Запись каталога приходит с серверными именами полей; интерфейс 1.x и 2.0
     читает плоские. Нормализация — здесь, чтобы модули не разбирались в двух
     вариантах одного поля. */
  function normalizePack(row) {
    const mem = row.mem || {};
    return Object.assign({}, row, {
      familyRu: row.family_ru || row.familyRu || row.base,
      memTotal: mem.total || row.memTotal || '',
      memNote: mem.note || row.memNote || '',
      memBytes: row.mem_bytes != null ? row.mem_bytes : (row.memBytes || 0),
    });
  }

  function setCatalog(rows) {
    /* Пересобирать каталог каждый снимок — значит перерисовывать весь список
       на каждом тике; сравниваем состав и обновляем только если он изменился.
       Массив и Map не заменяем, а наполняем: модули получили их в начало
       работы одной ссылкой. */
    const sig = rows.map(r => r.file + '' + r.bytes).join(',');
    if (sig === catalogSig) return;
    catalogSig = sig;
    const list = rows.map(normalizePack);
    CATALOG.length = 0;
    Array.prototype.push.apply(CATALOG, list);
    PACKS.clear();
    list.forEach(p => PACKS.set(p.file, p));
  }
  B.setCatalog = setCatalog;

  const getPack = B.getPack = file => PACKS.get(file) || null;
  const DENSE_RE = /плотн/i;
  B.isDense = pack => !!(pack && (DENSE_RE.test(pack.desc || '') || DENSE_RE.test(pack.memNote || '')));

  /* Подход пака под ЭТОТ компьютер: решение по реальной памяти машины, а не по
     жёстким 12/64 ГБ. Если видеопамяти нет вовсе — значок не ставим.
     Пороги сравниваем в байтах: у «12-гиговой» карты mem_total — это 12,9·10⁹,
     и десятичное сравнение гигабайт дарило бы «влезает» на границе. */
  B.fitInfo = function (pack) {
    const mem = gb(pack ? pack.memBytes : 0);
    const file = gb(pack ? pack.bytes : 0);
    const hw = state.hw || {};
    const vramB = (hw.gpu || {}).mem_total || 0;
    const ramB = (hw.ram || {}).total || 0;
    const memB = pack ? pack.memBytes : 0;
    if (!vramB) return { level: 'unknown', cls: 'neutral', label: t('память машины неизвестна'), mem, file };
    if (memB <= vramB) return { level: 'vram', cls: 'ok', label: t('целиком в видеопамяти'), mem, file };
    if (memB <= vramB + ramB) return { level: 'split', cls: 'info', label: t('влезает в видеопамять и ОЗУ'), mem, file };
    return { level: 'spill', cls: 'warn', label: t('часть экспертов останется на SSD — генерация медленнее'), mem, file };
  };

  /* Сообщение сверки с видеокартой и предупреждения о драйвере. Сервер присылает
     не текст, а шаблон фразы и его аргументы (`fork.message`, `fork.warnings`,
     `fork.args`): словарь переводит фразу целиком, а модель карты, форк и пути
     остаются данными — на любом языке. */
  B.forkNotice = function (f) {
    if (!f) return '';
    const args = f.args || {};
    const parts = [];
    if (f.message) parts.push(B.t(f.message, args));
    (f.warnings || []).forEach(w => { if (w) parts.push(B.t(w, args)); });
    return parts.join(' ');
  };

  /* Максимальный контекст пака — из справочника архитектур на сервере. Его нет
     у паков, добавленных пользователем: выдумывать лимит нельзя, поэтому
     показываем все шаги движка и помечаем лимит как неизвестный. */
  B.ctxMax = function (pack) { return pack && pack.ctx != null ? pack.ctx : null; };
  B.ctxUnknown = pack => B.ctxMax(pack) == null;

  /* Шаги контекста берём у панели (`advice.options`) — это те значения,
     которые движок точно принимает для этого железа. */
  function adviceFor(pack) {
    return (pack && state.adviceByModel && state.adviceByModel[pack.file]) ||
      (state.adviceByModel && state.adviceByModel[state.current.model]) || state.advice || {};
  }
  B.adviceFor = adviceFor;
  B.ctxChoices = function (pack) {
    const a = adviceFor(pack);
    const options = (a.options || []).slice();
    if (!options.length) return [8192, 32768, 65536, 131072];
    const max = a.model_max != null ? a.model_max : B.ctxMax(pack);
    if (max == null) return options;
    const list = options.filter(c => c <= max);
    return list.length ? list : [options[options.length - 1]];
  };

  /* Сколько ГБ займёт KV-кэш. Считает панель: она знает байты на токен для
     этого пака и формата. Нет данных — возвращаем null, и показываем строку без
     оценки, а не с выдуманной. */
  function kvGB(ctx, kv, pack) {
    const a = adviceFor(pack);
    const bpt = (a.kv_bpt_map || {})[kv] != null ? a.kv_bpt_map[kv] : a.kv_bpt;
    if (bpt == null || !ctx) return null;
    return bpt * Number(ctx) / 1073741824;
  }

  /* Авторы: кто выложил пак (владелец репозитория Hugging Face) и кто сделал
     саму модель. Оба поля считает сервер. */
  B.packAuthors = function (pack) {
    if (!pack) return null;
    return { repo: pack.author || null, model: pack.upstream || null };
  };

  B.kindBadge = function (pack) {
    return '<span class="badge neutral">' + esc(pack.kind === 'unc' ? t('Без цензуры') : t('Оригинал')) + '</span>';
  };
  B.familyList = function () {
    const seen = new Map();
    for (const p of CATALOG) {
      if (!seen.has(p.base)) seen.set(p.base, { base: p.base, name: p.familyRu, count: 0, minMem: Infinity, minBytes: Infinity });
      const g = seen.get(p.base);
      g.count++;
      g.minMem = Math.min(g.minMem, gb(p.memBytes));
      g.minBytes = Math.min(g.minBytes, gb(p.bytes));
    }
    return Array.from(seen.values());
  };
  /* Краткое описание семейства для карточки и мастера. Нужен и для паков,
     добавленных пользователем: для них подставляем название семьи.
     Функция, а не карта-константа: словарь поднимается позже загрузки модулей,
     и только вызов t() заметен инструменту сверки (tools/i18n-scan.py). */
  B.familyDesc = function (base) {
    const d = {
      qwen4: t('Qwen4 35B (MoE): от 6 до 24 ГБ видеопамяти, STQ, NVFP4, MXFP8 и версии без цензуры.'),
      'qwen38-fn': t('Qwen3.8 Flash-Next: 22 пака — от лёгких 1-битных до Q8_0 для больших ОЗУ.'),
      deepseek41: t('DeepSeek V4.1 Flash: тяжёлые MoE-паки, которым нужно 118+ ГБ памяти.'),
      gemma4: t('Gemma 4: компактные MoE и плотные модели, у части есть зрение.'),
      hy4: t('Hy4 flash: один большой MoE-пак для 128+ ГБ памяти.'),
      inkling2: t('Inkling 2 Mini: компактная MoE-модель, помещается в 12 ГБ VRAM.'),
      mistral5: t('Mistral 5 Nano: лёгкий пак для небольших ПК.'),
      museglimmer: t('Muse Glimmer 1.5: плотные модели Meta для текста, картинок и видео.'),
      qwen36: t('Qwen3.6 35B: один универсальный MoE-пак в NVFP4.'),
      'qwen38-27b': t('Qwen3.8 27B: плотная модель, обычная и без цензуры.'),
      ernie55: t('ERNIE 5.5 Flash: большой MoE-пак, 143.8 ГБ памяти.'),
    };
    return d[base] || '';
  };

  /* Подсказка про формат KV-кэша: одна на пульт и мастер. Опять функция с t():
     подпись должна попасть и в словарь, и в сверку перевода. */
  B.kvHint = function (kv) {
    const d = {
      fp16: t('fp16 — самый точный KV-кэш, но занимает вдвое больше памяти'),
      f32: t('f32 — максимальная точность; используйте только на ПК с большим запасом ОЗУ'),
      int8: t('int8 — почти вдвое меньше fp16, небольшие потери на длинном контексте'),
      fp8: t('fp8 — экономия памяти без заметного влияния на качество'),
      nvfp4: t('nvfp4 — KV-кэш в 4 бита: экономит VRAM, качество почти как fp16'),
      k8v4: t('k8v4 — ключи в 8 бит, значения в 4 бита: хороший баланс для MoE'),
      k8v5: t('k8v5 — ключи в 8 бит, значения в 5 бит: точнее k8v4 при умеренной памяти'),
    };
    return d[kv] || t('Формат KV-кэша влияет на память и скорость');
  };

  /* ==========================================================================
     Числа и строки
     ====================================================================== */
  function esc(s) {
    return String(s == null ? '' : s)
      .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
  }
  function fmtInt(n) {
    return Math.round(Number(n) || 0).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ' ');
  }
  /* Короткая запись больших чисел: 262 144 → «262K», 96 220 767 → «96M».
     Десятая доля нужна, только пока число двузначное: «1,5K», а не «1,53K». */
  function fmtK(n) {
    n = Math.round(Number(n) || 0);
    const abs = Math.abs(n);
    const scale = abs >= 1e9 ? [1e9, 'G'] : abs >= 1e6 ? [1e6, 'M'] : abs >= 1e3 ? [1e3, 'K'] : null;
    if (!scale) return String(n);
    const v = n / scale[0];
    return (abs >= scale[0] * 10 ? String(Math.round(v)) : v.toFixed(1).replace(/\.0$/, '')) + scale[1];
  }
  function gb(bytes) { return (Number(bytes) || 0) / GB; }
  /* Память показываем в двоичных гигабайтах: ровно так же её считают Windows,
     «nvidia-smi» и сам движок, поэтому 12 ГБ видеопамяти — это 12, а не 13.
     Файлы и диск — в десятичных (fmtGB/fmtBytes). Русское «ГБ» для них одно, а
     для английского это разные слова (GiB и GB), поэтому у десятичного формата
     единица внутри ключа: так словарь не может подставить не ту. */
  function gib(bytes, digits) { return (Number(bytes) || 0) / GIB; }
  function fmtGiB(bytes, digits) { return gib(bytes).toFixed(digits == null ? 1 : digits) + ' ' + t('ГБ'); }
  function fmtGB(bytes, digits) { return t('{0} ГБ', gb(bytes).toFixed(digits == null ? 1 : digits)); }
  function fmtMBps(bps) {
    const mb = (Number(bps) || 0) / 1e6;
    return (mb >= 100 ? mb.toFixed(0) : mb.toFixed(1)) + ' ' + t('МБ/с');
  }
  /* Размер файла в единицах, как их показывают GitHub и файловые менеджеры:
     деление на 1000, а не на 1024 (память при этом — в gib/fmtGiB). */
  function fmtBytes(n) {
    n = Number(n) || 0;
    const round = v => v >= 100 ? String(Math.round(v)) : (Math.round(v * 10) / 10).toFixed(1);
    if (n >= 1e9) return t('{0} ГБ', round(n / 1e9));
    if (n >= 1e6) return round(n / 1e6) + ' ' + t('МБ');
    if (n >= 1e3) return round(n / 1e3) + ' ' + t('КБ');
    return Math.round(n) + ' ' + t('Б');
  }
  function ctxLabel(ctx) {
    if (ctx >= 1048576) return '1M';
    if (ctx >= 1024) return Math.round(ctx / 1024) + 'K';
    return String(ctx || 0);
  }
  function clamp(v, a, b) { return Math.min(b, Math.max(a, v)); }
  function sleep(ms) { return new Promise(res => setTimeout(res, ms)); }
  function nowTime(d) {
    d = d || new Date();
    return [d.getHours(), d.getMinutes(), d.getSeconds()].map(x => String(x).padStart(2, '0')).join(':');
  }
  async function copyText(text) {
    try {
      if (navigator.clipboard && window.isSecureContext) { await navigator.clipboard.writeText(text); return true; }
    } catch (e) { /* ниже — запасной путь */ }
    try {
      const ta = document.createElement('textarea');
      ta.value = text; ta.setAttribute('readonly', ''); ta.style.cssText = 'position:fixed;left:-100px;top:0;opacity:0';
      document.body.appendChild(ta); ta.select(); document.execCommand('copy'); document.body.removeChild(ta);
      return true;
    } catch (e2) { return false; }
  }
  B.esc = esc; B.fmtInt = fmtInt; B.fmtK = fmtK; B.gb = gb; B.gib = gib; B.fmtGB = fmtGB;
  B.GIB = GIB; B.GB = GB;
  B.fmtGiB = fmtGiB; B.fmtMBps = fmtMBps; B.fmtBytes = fmtBytes;
  B.ctxLabel = ctxLabel; B.kvGB = kvGB; B.clamp = clamp; B.sleep = sleep; B.nowTime = nowTime;
  B.copyText = copyText;

  /* ==========================================================================
     Уведомления
     ====================================================================== */
  const TOAST_ICON = { info: 'i-info', ok: 'i-check', warn: 'i-warn', err: 'i-warn' };

  /* ---------------- место под стопкой уведомлений ----------------
     Тосты закреплены в правом нижнем углу поверх страницы, и на «Моделях»
     стопка ложилась на кнопки строк загрузки (пауза / продолжить / удалить):
     строка в конце списка оказывалась недосягаемой для курсора. Поэтому под
     стопкой резервируется место — у <main> появляется нижний отступ, равный
     расстоянию от нижнего края экрана до верхнего края уведомлений. Под
     тосты уезжает футер страницы, а не кнопки. Если страница уже докручена
     до конца, резерв расходуется сразу: прокрутка уходит ниже на высоту
     стопки, и последняя строка всплывает над уведомлениями.
     Высота берётся по факту, а не «на глаз»: стопка бывает из одного тоста
     или из пяти, а в модальном окне она поднимается выше (правило
     `bottom: 104px` в app.css) — ResizeObserver пересчитывает всё сам. */
  const toastBox = $('#toasts');
  let toastReserve = 0;
  function syncToastReserve() {
    if (!toastBox) return;
    const box = toastBox.getBoundingClientRect();
    // резерв = расстояние от нижнего края экрана до ВЕРХНЕГО края стопки: это и
    // есть та полоса, куда ложатся уведомления вместе со своим отступом (20 px,
    // в модальном окне — 104 px); больше 60% экрана резерв не съедает
    let need = box.height > 0
      ? Math.min(Math.max(0, Math.round(window.innerHeight - box.top)),
        Math.round(window.innerHeight * 0.6))
      : 0;
    if (need === toastReserve) return;
    /* Кто уже читал конец страницы, тот не должен листать руками: проверяем это
       ДО того, как отступ изменится (иначе «конец» уже другой), а прокрутку
       отдаём в requestAnimationFrame — только там новый отступ попал в раскладку
       и у страницы появился запас внизу, до которого можно докрутить. */
    const se = document.scrollingElement || document.documentElement;
    const atBottom = se.scrollHeight - se.scrollTop - se.clientHeight <= 24;
    const grew = need - toastReserve;
    toastReserve = need;
    document.documentElement.style.setProperty('--toast-reserve', need + 'px');
    if (grew <= 0 || !atBottom) return;
    requestAnimationFrame(() => { se.scrollTop = se.scrollHeight; });
  }
  if (toastBox) {
    if (window.ResizeObserver) new ResizeObserver(syncToastReserve).observe(toastBox);
    window.addEventListener('resize', syncToastReserve);
  }

  function toast(title, text, kind, opts) {
    kind = kind || 'info'; opts = opts || {};
    const box = $('#toasts');
    if (!box) return null;
    const persistent = opts.persistent != null ? opts.persistent : kind === 'err';
    /* такой же тост уже висит — не плодим стек одинаковых ошибок
       (повторный клик «Выбрать» при той же причине показывал два-три дубля) */
    const tkey = kind + '\u0000' + title + '\u0000' + (text || '');
    const dup = Array.prototype.find.call(box.children, n =>
      !n.classList.contains('is-leaving') && n.dataset.tkey === tkey);
    if (dup) {
      dup.classList.remove('is-bump');
      void dup.offsetWidth;              // перезапуск анимации-подсветки
      dup.classList.add('is-bump');
      return dup;
    }
    const node = document.createElement('div');
    node.className = 'toast ' + kind;
    node.dataset.tkey = tkey;
    node.setAttribute('role', kind === 'err' || kind === 'warn' ? 'alert' : 'status');
    const actions = (opts.actions || []).map((a, i) =>
      '<button class="btn ' + (a.className || 'subtle') + ' small" type="button" data-toast-action="' + i + '">' + esc(a.label) + '</button>').join('');
    node.innerHTML =
      '<span class="toast-ico"><svg class="ic"><use href="#' + (TOAST_ICON[kind] || 'i-info') + '"/></svg></span>' +
      '<div class="toast-text"><b>' + esc(title) + '</b>' + (text ? esc(text) : '') +
      (actions ? '<span class="toast-actions">' + actions + '</span>' : '') + '</div>' +
      '<button class="toast-close" type="button" aria-label="' + esc(t('Закрыть уведомление')) + '"><svg class="ic"><use href="#i-x"/></svg></button>';
    (opts.actions || []).forEach((a, i) => {
      const btn = $('[data-toast-action="' + i + '"]', node);
      if (btn) btn.addEventListener('click', () => { dismiss(); if (a.onClick) a.onClick(); });
    });
    let timer = null;
    const dismiss = () => {
      if (!node.isConnected) return;
      if (timer) clearTimeout(timer);
      node.classList.add('is-leaving');
      setTimeout(() => node.remove(), 190);
    };
    $('.toast-close', node).addEventListener('click', dismiss);
    const arm = () => {
      if (persistent) return;
      timer = setTimeout(dismiss, kind === 'warn' ? 7000 : 4800);
    };
    box.appendChild(node);
    syncToastReserve();          // место под стопку готовим сразу, не дожидаясь RO
    arm();
    if (!persistent) {
      node.addEventListener('mouseenter', () => clearTimeout(timer));
      node.addEventListener('mouseleave', arm);
      node.addEventListener('focusin', () => clearTimeout(timer));
      node.addEventListener('focusout', arm);
    }
    // не копим больше пяти уведомлений
    while (box.children.length > 5) box.firstElementChild.remove();
    return node;
  }
  B.toast = toast;

  /* ==========================================================================
     Модальные окна
     ====================================================================== */
  const modalRoot = $('#modal-root');
  const modalCard = $('.modal-card', modalRoot);
  const modal = B.modal = { open: false, busy: false, actions: [], prevFocus: null, onClose: null };

  function setModalActions(actions) {
    const box = $('#modal-actions');
    modal.actions = actions || [];
    box.innerHTML = modal.actions.map((a, i) =>
      '<button class="btn ' + (a.className || 'subtle') + '" type="button" data-action-index="' + i + '"' +
      (a.id ? ' id="' + esc(a.id) + '"' : '') + (a.disabled ? ' disabled' : '') +
      (a.title ? ' title="' + esc(a.title) + '"' : '') + '>' +
      (a.icon ? '<svg class="ic"><use href="#' + a.icon + '"/></svg>' : '') + esc(a.label) + '</button>'
    ).join('');
    box.hidden = modal.actions.length === 0;
    // запоминаем исходную выключенность кнопки, чтобы setModalBusy(false) её не «оживил»
    $$('button', box).forEach(b => {
      const a = modal.actions[Number(b.dataset.actionIndex)];
      b.dataset.wasDisabled = a && a.disabled ? '1' : '';
    });
  }
  B.setModalActions = setModalActions;
  /* Обновить только тело открытой модалки: прогресс переноса и монтажа
     приходит из снимка, пересобирать всю модалку каждый раз нельзя —
     пользователь теряет фокус и выделение. */
  B.setModalBody = function (html) {
    const body = $('#modal-body');
    if (body) body.innerHTML = html;
  };
  B.setModalBusy = function (busy) {
    modal.busy = !!busy;
    modalCard.classList.toggle('is-busy', modal.busy);
    $('#modal-close').disabled = modal.busy;
    $$('button', $('#modal-actions')).forEach(b => { b.disabled = modal.busy || b.dataset.wasDisabled === '1'; });
  };
  function syncScrollLock() {
    const wizOpen = !!(B.wizard && B.wizard.isOpen && B.wizard.isOpen());
    document.body.style.overflow = (modal.open || wizOpen) ? 'hidden' : '';
    /* Стопка уведомлений в модальном окне и мастере поднимается над панелью
       кнопок (правило `bottom: 104px` в app.css), поэтому резерв места под неё
       пересчитываем вместе с блокировкой прокрутки. */
    syncToastReserve();
  }
  B.syncScrollLock = syncScrollLock;
  /* Окно закрывает либо код дождившейся операции (closeModal — всегда),
     либо человек: он не может перебить идущее действие, для него есть
     tryCloseModal — он молчит, пока setModalBusy держит кнопки. Раньше
     guard сидел внутри closeModal, и каждое «Скачать и установить»
     намертво запирало окно: then-обработчик звал closeModal(), тот
     наталкивался на busy того же setModalBusy, ✕ и «Отмена» — тоже
     заперты. Одно окно зависло — панель стоит. */
  B.closeModal = function () {
    if (!modal.open) return;
    modal.open = false; modal.busy = false;
    modalRoot.hidden = true;
    modalCard.classList.remove('is-busy');
    $('#modal-close').disabled = false;
    const prev = modal.prevFocus; modal.prevFocus = null;
    syncScrollLock();
    if (prev && document.contains(prev) && typeof prev.focus === 'function') prev.focus();
    if (typeof modal.onClose === 'function') { const f = modal.onClose; modal.onClose = null; f(); }
  };
  function tryCloseModal() { if (!modal.busy) B.closeModal(); }

  /* Чекбокс-подтверждение в теле окна активирует кнопку: опасное действие
     недоступно, пока пользователь явно не согласился (data-confirm-for="<id кнопки>"). */
  function gateConfirmChecks(root) {
    $$('input[type=checkbox][data-confirm-for]', root).forEach(box => {
      const btn = document.getElementById(box.dataset.confirmFor);
      if (!btn) return;
      const sync = () => {
        btn.disabled = !box.checked;
        btn.dataset.wasDisabled = box.checked ? '' : '1';
      };
      box.addEventListener('change', sync);
      sync();
    });
  }
  B.gateConfirmChecks = gateConfirmChecks;

  B.openModal = function (opts) {
    if (modal.open) B.closeModal();
    opts = opts || {};
    if (!opts.keepFocus) modal.prevFocus = document.activeElement;
    modal.open = true; modal.busy = false; modal.onClose = opts.onClose || null;
    modalCard.classList.remove('is-busy');
    modalCard.classList.toggle('wide', !!opts.wide);
    $('#modal-eyebrow').textContent = opts.eyebrow || '';
    $('#modal-eyebrow').hidden = !opts.eyebrow;
    $('#modal-title').textContent = opts.title || '';
    const body = $('#modal-body');
    body.innerHTML = opts.body || '';
    $('#modal-close').disabled = false;
    setModalActions(opts.actions || []);
    gateConfirmChecks(body);
    modalRoot.hidden = false;
    syncScrollLock();
    requestAnimationFrame(() => {
      const auto = body.querySelector('[data-autofocus]') || modalCard;
      if (auto && auto.focus) auto.focus();
    });
  };
  $('#modal-close').addEventListener('click', () => B.closeModal());
  modalRoot.addEventListener('mousedown', e => { if (e.target === modalRoot) tryCloseModal(); });
  $('#modal-actions').addEventListener('click', e => {
    const btn = e.target.closest('[data-action-index]');
    if (!btn || btn.disabled || modal.busy) return;
    const a = modal.actions[Number(btn.dataset.actionIndex)];
    if (a && typeof a.onClick === 'function') a.onClick(btn);
  });

  /* ==========================================================================
     Фокус-трап и клавиатура
     ====================================================================== */
  const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), details > summary, [tabindex]:not([tabindex="-1"])';
  function getFocusable(container) {
    return $$(FOCUSABLE, container).filter(el => !el.hidden && el.offsetParent !== null && !el.closest('[hidden]'));
  }
  function trapFocus(container, e) {
    const list = getFocusable(container);
    if (!list.length) { e.preventDefault(); container.focus(); return; }
    const first = list[0], last = list[list.length - 1], active = document.activeElement;
    if (e.shiftKey && (active === first || active === container || !container.contains(active))) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && (active === last || !container.contains(active))) { e.preventDefault(); first.focus(); }
  }
  B.getFocusable = getFocusable;
  B.trapFocus = trapFocus;

  function syncRadioTabindex(group) {
    if (!group) return;
    const radios = $$('[role="radio"]', group).filter(r => !r.disabled && r.offsetParent !== null);
    if (!radios.length) return;
    let checked = radios.find(r => r.getAttribute('aria-checked') === 'true');
    if (!checked) checked = radios[0];
    radios.forEach(r => { r.tabIndex = r === checked ? 0 : -1; });
  }
  B.syncRadioTabindex = syncRadioTabindex;

  document.addEventListener('keydown', e => {
    if (e.key === 'Escape') {
      if (modal.open) { e.preventDefault(); tryCloseModal(); return; }
      if (B.wizard && B.wizard.isOpen && B.wizard.isOpen()) { e.preventDefault(); B.wizard.tryClose(); return; }
      const a = document.activeElement;
      if (a && a.matches && a.matches('input[type="search"]') && a.value) {
        a.value = ''; a.dispatchEvent(new Event('input', { bubbles: true })); e.preventDefault();
      }
      return;
    }
    if (e.key === 'Tab') {
      if (modal.open) { trapFocus(modalCard, e); return; }
      if (B.wizard && B.wizard.isOpen && B.wizard.isOpen()) { B.wizard.trapFocus(e); return; }
    }
    const tgt = e.target;
    if (!tgt || !tgt.closest) return;

    // Радиогруппы: стрелки, Home, End (как в Strata radioKeys)
    const radio = tgt.closest('[role="radio"]');
    if (radio && !e.altKey && !e.ctrlKey && !e.metaKey) {
      const keys = ['ArrowLeft', 'ArrowUp', 'ArrowRight', 'ArrowDown', 'Home', 'End'];
      if (keys.includes(e.key)) {
        const group = radio.closest('[role="radiogroup"]');
        const list = group ? $$('[role="radio"]', group).filter(r => !r.disabled && r.offsetParent !== null) : [];
        if (list.length > 1) {
          const i = list.indexOf(radio);
          let n = i;
          if (e.key === 'Home') n = 0;
          else if (e.key === 'End') n = list.length - 1;
          else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') n = (i + 1) % list.length;
          else n = (i - 1 + list.length) % list.length;
          e.preventDefault();
          list[n].focus(); list[n].click();
        }
        return;
      }
    }
    // Вкладки: стрелки, Home, End
    const tab = tgt.closest('[role="tab"]');
    if (tab && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const list = $$('[role="tab"]', tab.closest('[role="tablist"]')).filter(x => !x.disabled);
      if (list.length > 1) {
        const i = list.indexOf(tab);
        let n = i;
        if (e.key === 'Home') n = 0;
        else if (e.key === 'End') n = list.length - 1;
        else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') n = (i + 1) % list.length;
        else n = (i - 1 + list.length) % list.length;
        e.preventDefault();
        list[n].focus(); list[n].click();
      }
    }
  });

  /* ==========================================================================
     Разделы, перерисовка, тема
     ====================================================================== */
  const VIEW_META = B.VIEW_META = {
    main: { eyebrow: () => t('Пульт управления'), title: () => t('Главная'), sub: () => t('Запуск модели, живая карта экспертов и мониторинг компьютера') },
    models: { eyebrow: () => t('Библиотека'), title: () => t('Модели'), sub: () => {
      const n = CATALOG.length, fam = B.familyList().length;
      /* Число внутри формы: «63 паков · 12 семейств». Разные языки ставят
         число то до, то после слова, поэтому подстановки именованные. */
      return n ? t('Каталог: {packs} · {families} · загрузки и установленные модели',
        { packs: B.plural(n, '{0} пак', '{0} пака', '{0} паков'),
          families: B.plural(fam, '{0} семейство', '{0} семейства', '{0} семейств') })
        : t('Каталог паков, загрузки и установленные модели');
    } },
    api: { eyebrow: () => t('Подключение'), title: () => t('API'), sub: () => t('Сеть, ключ доступа и конфиги клиентских приложений') },
    log: { eyebrow: () => t('Диагностика'), title: () => t('Журнал'), sub: () => t('Вывод движка Basalt в реальном времени') },
    settings: { eyebrow: () => t('Конфигурация'), title: () => t('Настройки'), sub: () => t('Интерфейс, движок, хранилище моделей и обновления') },
  };
  function meta(fn, fallback) {
    return typeof fn === 'function' ? fn() : (fn || fallback || '');
  }

  B.viewListeners = [];
  B.onShown = function (fn) { if (typeof fn === 'function') B.viewListeners.push(fn); };
  B.setView = function (view) {
    if (!VIEW_META[view]) return;
    state.view = view;
    $$('.nav-item', $('#side-nav')).forEach(btn => {
      const on = btn.dataset.view === view;
      btn.classList.toggle('is-active', on);
      if (on) btn.setAttribute('aria-current', 'page'); else btn.removeAttribute('aria-current');
    });
    $$('.view').forEach(sec => { sec.hidden = sec.dataset.view !== view; });
    const m = VIEW_META[view];
    $('#page-eyebrow').textContent = meta(m.eyebrow);
    $('#page-title').textContent = meta(m.title);
    $('#page-sub').textContent = meta(m.sub);
    document.title = meta(m.title) + ' — Basalt Manager';
    render();
    B.viewListeners.slice().forEach(fn => { try { fn(view); } catch (e) { B.showError && B.showError(B.t('раздел'), e.message, e.stack); } });
  };

  /* Снимок приходит каждую секунду; если разделы перерисовывать синхронно
     каждый раз, длинный список каталога будет дёргаться на каждом кадре. */
  let renderQueued = false;
  /* Родной <select>: пока он в фокусе (открыт список или выбор стрелками),
     пересборка раздела убивает элемент — список сворачивается на середине
     прокрутки. Тик опроса в это время пропускаем и дорисовываем, когда
     выбор закончен. */
  function selectInUse() {
    const a = document.activeElement;
    return !!(a && a.tagName === 'SELECT');
  }
  function renderWhenSelectIdle() {
    const a = document.activeElement;
    if (!a) return;
    const flush = () => {
      a.removeEventListener('change', flush);
      a.removeEventListener('blur', flush);
      render();
    };
    a.addEventListener('change', flush);
    a.addEventListener('blur', flush);
  }
  function render() {
    if (renderQueued) return;
    renderQueued = true;
    requestAnimationFrame(() => {
      renderQueued = false;
      if (selectInUse()) { renderWhenSelectIdle(); return; }
      renderSide();
      B.viewListeners.slice().forEach(fn => {
        try { fn(state.view); } catch (e) { B.showError && B.showError(B.t('раздел'), e.message, e.stack); }
      });
    });
  }
  B.render = render;

  /* Опции родного select — без вреда для выбора: разметка опций не меняется,
     если строки равны; а пока select в руках пользователя, любые изменения
     откладываем до конца выбора. */
  B.setOptions = function (sel, html) {
    if (!sel) return;
    if (sel.innerHTML === html) return;
    if (document.activeElement === sel) {
      const flush = () => {
        sel.removeEventListener('change', flush);
        sel.removeEventListener('blur', flush);
        B.setOptions(sel, html);
      };
      sel.addEventListener('change', flush);
      sel.addEventListener('blur', flush);
      return;
    }
    sel.innerHTML = html;
  };

  $('#side-nav').addEventListener('click', e => {
    const btn = e.target.closest('.nav-item[data-view]');
    if (btn) B.setView(btn.dataset.view);
  });
  document.addEventListener('click', e => {
    const g = e.target.closest('[data-goto]');
    if (g) {
      B.setView(g.dataset.goto);
      // ссылки вида «Модели → Установленные» должны открывать сразу нужную вкладку
      if (g.dataset.gotoTab && B.models && B.models.selectTab) B.models.selectTab(g.dataset.gotoTab);
    }
  });

  /* Тема: выбор живёт в localStorage — это настройка конкретного браузера, а
     не компьютера: панель открыта и в браузере, и в нативном окне. */
  const THEME_KEY = 'basalt-theme';
  B.applyTheme = function (theme, opts) {
    opts = opts || {};
    if (theme !== 'light' && theme !== 'dark') theme = 'dark';
    state.theme = theme;
    document.documentElement.dataset.theme = theme;
    const light = theme === 'light';
    const use = $('#theme-ico use'); if (use) use.setAttribute('href', light ? '#i-sun' : '#i-moon');
    $('#theme-label').textContent = light ? t('Светлая тема') : t('Тёмная тема');
    $('#theme-toggle').setAttribute('aria-label', light ? t('Переключить на тёмную тему') : t('Переключить на светлую тему'));
    const sel = $('#theme-sel'); if (sel) sel.value = theme;
    if (opts.save !== false) { try { localStorage.setItem(THEME_KEY, theme); } catch (e) { /* приватный режим */ } }
    if (B.map && B.map.onThemeChanged) B.map.onThemeChanged();
  };
  B.savedTheme = function () {
    try { return localStorage.getItem(THEME_KEY); } catch (e) { return null; }
  };
  $('#theme-toggle').addEventListener('click', () => B.applyTheme(state.theme === 'dark' ? 'light' : 'dark'));

  /* Ссылки наружу (документация движка, репозиторий пака). */
  B.openExternal = function (url, label) {
    const w = window.open(url, '_blank', 'noopener');
    if (!w) toast(label || t('Внешняя ссылка'), url, 'info');
  };

  /* ==========================================================================
     Инициализация ядра
     ====================================================================== */
  B.initCore = function () {
    B.applyTheme(B.savedTheme() || state.theme, { save: false });
    const sel = $('#ui-lang-sel');
    if (sel) {
      sel.value = state.lang;
      sel.addEventListener('change', () => {
        const picked = sel.value;
        if (picked === state.lang) return;
        B.openModal({
          eyebrow: t('Язык интерфейса'), title: t('Перключить язык?'),
          body: '<p>' + esc(t('Язык сохранится в настройках панели и применится ко всему интерфейсу — тексту, подсказкам, меню трейя и вопросам удаления. Страница перезагрузится.')) + '</p>',
          actions: [
            { label: t('Отмена'), className: 'subtle', onClick: () => { sel.value = state.lang; B.closeModal(); } },
            { label: t('Перключить'), className: 'primary', onClick: () => { B.closeModal(); B.setLang(picked); } },
          ],
        });
      });
    }
    B.setView('main');
    // все радиогруппы получают «плавающий» tabindex
    $$('[role="radiogroup"]').forEach(syncRadioTabindex);
  };
})();
