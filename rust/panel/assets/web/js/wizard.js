/* ==========================================================================
   Мастер первого запуска: знакомство → движок → модель → папка → запуск.

   Мастер не «проигрывает установку» и не хранит свой собственный компьютер:
   всё, что он показывает, приходит из снимка панели (`/api/state`) и метрик
   (`/api/metrics`), а всё, что он делает, — настоящие команды панели:

     POST /api/update-check, /api/update   — релизы и установка движка;
     POST /api/download                    — скачивание выбранной модели;
     POST /api/paths {models_dir}          — папка моделей;
     POST /api/launch                      — параметры и запуск модели;
     POST /api/shortcut, /api/install-manager, /api/fork-check, /api/fork-skip.

   Поэтому и прогресс только настоящий: у панели есть байты и фаза операции,
   интерфейс их показывает и молчит, когда операции нет. Локальных сборок
   движка мастер не предлагает — панель умеет брать релиз с GitHub.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state, CATALOG, getPack } = B;

  function t(key) { return B.t.apply(null, arguments); }

  /* Шаги мастера. Подпись — функция stepLabel(), а не поле STEPS: модуль
     поднимается раньше словаря, и только вызов t() видит сверка перевода
     (tools/i18n-scan.py).
     «Папка и режим» идёт ПЕРЕД «Моделью»: иначе «Скачать модель» на шаге
     модели начинает закачку в старую папку, а новая выбирается только после —
     файл ляжет не туда, куда человек указал через шаг. */
  const STEPS = [
    { id: 'intro' },
    { id: 'engine' },
    { id: 'storage' },
    { id: 'model' },
    { id: 'run' },
  ];
  function stepLabel(id) {
    return ({
      intro: t('Знакомство'),
      engine: t('Движок'),
      model: t('Модель'),
      storage: t('Папка и режим'),
      run: t('Запуск'),
    })[id] || '';
  }
  const KV_ORDER = ['fp16', 'f32', 'int8', 'fp8', 'nvfp4', 'k8v4', 'k8v5'];

  const wz = B.wizard = {
    open: false, step: 0, maxStep: 0, busy: false,
    engine: { decision: null },
    model: { family: null, file: null, ctx: 0, vram: 'res', kv: 'nvfp4', vision: true, showAll: false },
    dir: '',
    /* права на шаги: шаг 4 не откроется, пока не выбран путь */
    dirSaved: false,
  };

  /* ---------- общее о машине ---------- */
  function hw() { return state.hw || {}; }
  function gpu() { return hw().gpu || {}; }
  function memGiB() {
    return { vram: B.gib(gpu().mem_total || 0), ram: B.gib((hw().ram || {}).total || 0) };
  }
  /* Сколько памяти доступно модели в выбранном режиме: те же формулы резерва,
     что считает пульт (см. launch.js), — два разных расчёта однажды сошлись бы
     разными числами на одном экране. */
  function usableGiB(mode) {
    const m = memGiB();
    if (!m.vram) return null;
    const vramFree = m.vram - B.launch.reserveGiB(mode);
    const ramFree = m.ram ? m.ram - B.launch.ramReserveGiB(mode) : 0;
    return vramFree + ramFree;
  }
  /* Резерв в гигабайтах — тем же способом, что и в пульта, чтобы карточка
     режима и пульт не рисовали два разных числа. */
  function reserve(mode) {
    return { vram: B.launch.reserveGiB(mode), ram: B.launch.ramReserveGiB(mode) };
  }
  function visionOk() {
    const inst = state.installed.find(m => m.file === wz.model.file);
    if (inst && inst.visionOk != null) return !!inst.visionOk;
    return B.visionSupported ? B.visionSupported(getPack(wz.model.file)) : false;
  }
  function installedModel() { return state.installed.find(m => m.file === wz.model.file) || null; }
  /* Форматы KV, которые принимает это семейство: список даёт панель
     (advice.kv_options). Движок отвергает чужие значения при старте, поэтому
     предлагать их нельзя; когда ответа ещё нет — показываем все форматы. */
  function kvOptions() {
    const a = B.adviceFor(getPack(wz.model.file)) || {};
    const list = (a.kv_options || []).filter(k => KV_ORDER.includes(k));
    return list.length ? list : KV_ORDER;
  }
  /* Понимание изображений: точный ответ у панели есть только для установленной
     модели (заголовок файла). Для нескачанного пака это предположение по
     описанию — так и говорим, а не утверждаем. */
  function visionHint() {
    const inst = installedModel();
    if (!visionOk()) return t('Этот пак собран без vision-кодировщика — переключатель недоступен.');
    if (inst && inst.visionOk != null) return t('Кодировщик изображений включится только когда вы пришлёте картинку.');
    return t('Судя по описанию пака, кодировщик изображений в нём есть; точный ответ даст заголовок файла после скачивания.');
  }
  function downloadOf(file) { return state.downloads.find(d => d.file === file) || null; }
  /* Движок «есть» — о нём говорит панель: версия на диске или процесс,
     который уже держит модель. */
  function engineReady() { return !!(state.engine.version || state.server.running); }
  function engineWord() {
    const fork = state.fork || {};
    const ver = state.engine.version || (state.metrics && state.metrics.engine && state.metrics.engine.engine);
    if (!ver) return null;
    return (fork.fork_name || 'Basalt') + ' ' + ver;
  }
  /* Мастер считают пройденным не по кнопке: если панель уже знает движок и
     модель в конфиге запуска, показывать мастер заново незачем. */
  function isApplied() { return engineReady() && !!((state.snap || {}).launch || {}).file; }
  Object.defineProperty(wz, 'applied', { get: isApplied, enumerable: true });

  /* Мастер уже открывали в этой сессии — шаг и выбор помнятся, и кнопка
     в настройках должна продолжать, а не начинать заново: человек закрыл
     мастер, чтобы вернуться к нему позже. Сброс — только самый первый вход. */
  wz.touched = false;

  /* ---------- ответ мастера под шагами ----------
     Обычные тосты мастер перекрывает, поэтому ответ живёт внутри него. */
  let noteTimer = null;
  function note(kind, title, sub) {
    const box = $('#wz-note');
    if (!box) { B.toast(title, sub, kind); return; }
    const icons = { ok: 'i-check', info: 'i-info', warn: 'i-warn', err: 'i-warn' };
    box.className = 'wz-note is-' + kind;
    $('#wz-note-ic').setAttribute('href', '#' + (icons[kind] || 'i-check'));
    $('#wz-note-title').textContent = title;
    const subEl = $('#wz-note-sub');
    subEl.textContent = sub || '';
    subEl.hidden = !sub;
    box.hidden = false;
    clearTimeout(noteTimer);
    noteTimer = setTimeout(() => { box.hidden = true; }, 8000);
  }
  function hideNote() {
    const box = $('#wz-note');
    if (box) box.hidden = true;
    clearTimeout(noteTimer);
  }

  function check(kind, text) {
    return '<li' + (kind === 'warn' ? ' class="warn"' : '') + '><svg class="ic"><use href="#' +
      (kind === 'warn' ? 'i-warn' : 'i-check') + '"/></svg><span>' + B.esc(text) + '</span></li>';
  }
  function gpuCard() {
    const g = gpu(), m = memGiB(), fork = state.fork || {}, c = hw().cpu || {};
    return '<div class="gpu-card"><span class="gpu-ico"><svg class="ic"><use href="#i-gpu"/></svg></span>' +
      '<div class="gpu-meta"><strong>' + B.esc(g.name ? B.shortGpu(g.name) : t('видеокарта не найдена')) +
      (fork.cc ? '<span class="badge neutral">sm_' + String(fork.cc).replace('.', '') + '</span>' : '') + '</strong>' +
      '<span>' + (g.mem_total ? B.fmtGiB(g.mem_total, 0) + ' VRAM · ' : '') +
      (hw().ram ? B.fmtGiB(hw().ram.total, 0) + ' ' + t('ОЗУ') + ' · ' : '') +
      B.esc(c.model || '') + (c.cores ? ' · ' + t('{0} ядер', c.cores) : '') + '</span></div></div>';
  }
  function langPills() {
    const box = $('#wz-langs');
    if (!box) return;
    box.innerHTML = B.LANGS.map(l => '<button type="button" class="lang-pill' +
      (l.code === state.lang ? ' is-on' : '') + '" data-lang="' + l.code + '" aria-pressed="' +
      (l.code === state.lang) + '">' + l.code.toUpperCase() + '</button>').join('');
  }

  /* ---------- маленькая графика приветствия ---------- */
  function hex(cx, cy, r, cls) {
    const pts = [];
    for (let k = 0; k < 6; k++) {
      const a = Math.PI / 180 * (60 * k - 90);
      pts.push((cx + r * Math.cos(a)).toFixed(1) + ',' + (cy + r * Math.sin(a)).toFixed(1));
    }
    return '<polygon class="wz-art-hex' + (cls ? ' ' + cls : '') + '" points="' + pts.join(' ') + '"/>';
  }
  function artSvg() {
    const R = 30, DX = 52, DY = 30;
    const spots = [
      [180, 140, 'hot'], [180 - DX, 140 - DY, 'warm'], [180 + DX, 140 - DY, ''],
      [180 - DX, 140 + DY, ''], [180 + DX, 140 + DY, 'warm'], [180, 140 - 2 * DY, ''],
      [180, 140 + 2 * DY, 'warm'], [180 - 2 * DX, 140, 'warm'], [180 + 2 * DX, 140, ''],
      [180 - DX - DX, 140 - DY * 3, ''], [180 + DX + DX, 140 + DY * 3, '']
    ];
    let svg = '<svg viewBox="0 0 360 300" role="img" aria-label="' + B.esc(t('Карта экспертов модели')) + '">';
    spots.forEach(s => { svg += hex(s[0], s[1], R, s[2]); });
    svg += '<path class="wz-art-line" d="M128 110 L180 140 L232 110 M128 170 L180 140 L232 170 M128 110 L128 170 M232 110 L232 170"/>';
    [[180, 140], [128, 110], [232, 170], [128, 170], [76, 140], [284, 140]].forEach(p => {
      svg += '<circle class="wz-art-dot" cx="' + p[0] + '" cy="' + p[1] + '" r="' + (p[0] === 180 && p[1] === 140 ? 4.5 : 2.8) + '"/>';
    });
    return svg + '</svg>';
  }

  /* ---------- шаг 1: знакомство ---------- */
  function stepIntro() {
    const m = memGiB(), g = gpu();
    const fits = CATALOG.filter(p => B.fitInfo(p).level === 'vram' || B.fitInfo(p).level === 'split').length;
    return '<div class="wz-intro"><div>' +
      '<h2 class="wz-h1" tabindex="-1">' + B.esc(t('Basalt у вас дома')) + '</h2>' +
      '<p class="wz-lead">' + B.esc(t('Мастер за пару минут поставит движок, подберёт модель под вашу видеокарту и покажет, сколько памяти это займёт. Всё можно поменять потом — ничего не потеряется.')) + '</p>' +
      '<div class="wz-benefits">' +
      benefit('i-gpu', t('Подбор под ваше железо'), g.mem_total
        ? t('Каталог отмечает паки, которые помещаются в {0} видеопамяти и {1} ОЗУ этого компьютера.',
          B.fmtGiB(g.mem_total, 0), B.fmtGiB((hw().ram || {}).total || 0, 0))
        : t('Менеджер читает память машины сам: если видеокарты нет, он не обещает «влезает».')) +
      benefit('i-shield', t('Проверка и откат'), t('Релиз движка проверяется по хешу, а скачанные версии остаются на диске — откат в один клик.')) +
      benefit('i-api', t('Сразу готовый API'), t('После запуска модель доступна по OpenAI-совместимому адресу — от Aider до своего скрипта.')) +
      '</div>' +
      '<div class="wz-actions">' +
      '<button class="btn primary" type="button" id="wz-start">' + B.esc(t('Начать настройку')) +
      '<svg class="ic"><use href="#i-arrow-right"/></svg></button>' +
      '</div>' +
      (engineReady() || state.installed.length
        ? '<p class="wz-installed-note">' + B.esc(
          t('Часть уже настроена: движок {0}, моделей установлено {1}.',
            engineWord() || t('работает'), B.fmtInt(state.installed.length)) + ' ' +
          t('Язык и тема применяются сразу и хранятся в настройках панели.')) + '</p>' : '') +
      '</div><div class="wz-art">' + artSvg() + '</div></div>';
  }
  function benefit(icon, title, text) {
    return '<div class="wz-benefit"><span class="wz-benefit-ico"><svg class="ic"><use href="#' + icon + '"/></svg></span>' +
      '<div><strong>' + B.esc(title) + '</strong><span>' + B.esc(text) + '</span></div></div>';
  }

  /* ---------- шаг 2: движок ---------- */
  function stepEngine() {
    const upd = state.update || {}, fork = state.fork || {};
    return '<div class="wz-two"><div>' +
      '<h2 class="wz-h1" tabindex="-1">' + B.esc(engineReady() ? t('Движок на этом компьютере') : t('Нужен движок Basalt')) + '</h2>' +
      '<p class="wz-lead">' + B.esc(engineReady()
        ? t('Менеджер — только интерфейс. Модели запускает движок «basalt»; он уже установлен, можно оставить как есть.')
        : t('Менеджер — только интерфейс. Модели запускает движок «basalt». Мы не нашли его на этом компьютере — установим сейчас?')) + '</p>' +
      (fork.ok === false && !fork.notice_skipped
        ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(B.forkNotice(fork) || t('Сверка с релизами под эту видеокарту не пройдена.')) +
        '</div></div><div class="wz-skip-row"><span class="hint">' + B.esc(t('Расхождение не мешает выбрать модель, но запуск движок запретит.')) + '</span>' +
        '<button class="link-btn subtle" type="button" id="wz-fork-recheck">' + B.esc(t('Проверить снова')) + '</button>' +
        '<button class="link-btn subtle" type="button" id="wz-fork-skip">' + B.esc(t('Скрыть предупреждение')) + '</button></div>'
        : '') +
      '<div id="wz-engine-box">' + engineBox() + '</div>' +
      (upd.error && !upd.active
        ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Список релизов не получен: {0}', upd.error)) + '</div></div>'
        : '') +
      '</div><aside class="wz-panel"><h3>' + B.esc(t('Ваш компьютер')) + '</h3>' + gpuCard() +
      '<ul class="check-list">' + checks() + '</ul>' +
      '<p class="hint">' + B.esc(t('Менеджер не скачивает ничего, кроме самого движка: каталог моделей и настройки остаются на месте.')) + '</p>' +
      '</aside></div>';
  }
  function checks() {
    const g = gpu(), hwNow = hw(), fork = state.fork || {}, disk = hwNow.disk || {};
    const out = [];
    out.push(check(g.name ? 'ok' : 'warn', g.name
      ? t('Видеокарта определена: {0}', B.shortGpu(g.name))
      : t('Видеокарта не найдена — движок сможет работать только на процессоре.')));
    out.push(check(fork.cc ? 'ok' : 'warn', fork.cc
      ? t('Набор инструкций sm_{0} — менеджер подберёт релиз под него', String(fork.cc).replace('.', ''))
      : t('Набор инструкций неизвестен — релиз подберёт панель по своим правилам.')));
    if (fork.message) out.push(check(fork.ok === false ? 'warn' : 'ok', B.forkNotice(fork)));
    out.push(check(disk.free != null ? 'ok' : 'warn', disk.free != null
      ? t('Свободно {0} на {1} — движку нужно около 100 МБ', B.fmtGB(disk.free, 0), disk.mount || t('диске'))
      : t('Свободное место на диске неизвестно.')));
    if (hwNow.ram) out.push(check('ok', t('ОЗУ: {0}', B.fmtGiB(hwNow.ram.total, 0))));
    return out.join('');
  }
  function engineBox() {
    const upd = state.update || {};
    const word = engineWord();
    if (engineReady() && !upd.active) {
      return '<div class="wz-callout"><svg class="ic"><use href="#i-check"/></svg><div>' +
        t('Движок {0} установлен', word) + '. ' +
        B.esc(t('Файлы лежат в')) + ' <code>' + B.esc(state.engineDir || '—') + '</code> — ' +
        B.esc(t('их видно в «Настройках» → «Движок».')) + '</div></div>' +
        (upd.available && upd.latest
          ? '<div class="wz-actions"><button class="btn subtle" type="button" id="wz-eng-dl">' +
          '<svg class="ic"><use href="#i-download"/></svg>' + B.esc(t('Обновить до {0}', upd.latest)) + '</button></div>'
          : '');
    }
    if (upd.active) return engineProgress();
    if (wz.engine.decision === 'skip') {
      return '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Движок не установлен: модель можно выбрать и скачать, но запуск станет доступен после установки. Установить можно в «Настройках» → «Движок».')) +
        '</div></div><div class="wz-actions">' +
        (upd.latest
          ? '<button class="btn primary small" type="button" id="wz-eng-dl">' + B.esc(t('Все-таки скачать {0}', upd.latest)) + '</button>'
          : '<button class="btn primary small" type="button" id="wz-eng-check">' + B.esc(t('Узнать про релизы')) + '</button>') +
        '</div>';
    }
    if (!upd.latest) {
      return '<div class="wz-callout"><svg class="ic"><use href="#i-info"/></svg><div>' +
        B.esc(t('Менеджер ещё не спрашивал релизы этой ветки на GitHub. Без списка он не знает, какой движок ставить.')) + '</div></div>' +
        '<div class="wz-actions"><button class="btn primary" type="button" id="wz-eng-check">' +
        B.esc(upd.checking ? t('Спрашиваем релизы…') : t('Проверить релизы')) + '</button></div>';
    }
    const asset = upd.asset || {};
    return '<div class="offer-card"><div class="offer-top"><div>' +
      '<div class="offer-name">' + B.esc((state.fork || {}).fork_name || 'Basalt') + ' ' + B.esc(upd.latest) + '</div>' +
      '<div class="offer-sub">' + B.esc(t('Релиз с GitHub · проверка хеша после загрузки · версия останется на диске для отката')) + '</div>' +
      '</div><div class="offer-size">' + B.esc(asset.size ? B.fmtBytes(asset.size) : t('размер неизвестен')) + '</div></div>' +
      '<div class="wz-actions">' +
      '<button class="btn primary" type="button" id="wz-eng-dl"><svg class="ic"><use href="#i-download"/></svg>' +
      B.esc(t('Скачать и установить')) + '</button></div>' +
      '<div class="wz-download-note"><svg class="ic"><use href="#i-info"/></svg><span>' +
      B.esc(t('Менеджер проверит архив перед заменой файлов; если хеш не совпадёт, установка не начнётся.')) + '</span></div>' +
      '<div class="wz-skip-row"><span class="hint">' + B.esc(t('Не хотите скачивать сейчас — можно продолжить без движка.')) + '</span>' +
      '<button class="link-btn subtle" type="button" id="wz-eng-skip">' + B.esc(t('Пропустить этот шаг')) + '</button></div>';
  }
  function engineProgress() {
    const upd = state.update || {};
    const phase = phaseRu(upd.phase);
    const bytes = upd.total ? ' · ' + B.fmtBytes(upd.got) + ' / ' + B.fmtBytes(upd.total) : '';
    return '<div class="wz-progress"><div class="wz-progress-top"><span>' + B.esc(phase + bytes) + '</span>' +
      '<span class="mono">' + (upd.total ? Math.round(100 * (upd.got || 0) / upd.total) + '%' : '') + '</span></div>' +
      '<div class="bar"><i style="width:' + (upd.total ? Math.round(100 * (upd.got || 0) / upd.total) : 3) + '%"></i></div>' +
      '<div class="wz-progress-meta"><span>' + B.esc((upd.asset && upd.asset.name) || '') + '</span>' +
      '<span>' + B.esc(t('Загрузка не блокирует интерфейс — окно можно свернуть')) + '</span></div></div>';
  }
  function phaseRu(phase) {
    return ({
      download: t('скачивание архива'), extract: t('распаковка'),
      swap: t('замена движка'), env: t('обновление окружения'),
    })[phase] || t('операция');
  }

  /* ---------- шаг 3: модель ---------- */
  function familyPacks(base) {
    const order = { vram: 0, split: 1, unknown: 2, spill: 3 };
    return CATALOG.filter(p => p.base === base)
      .sort((a, b) => (order[B.fitInfo(a).level] - order[B.fitInfo(b).level]) || (b.bytes || 0) - (a.bytes || 0));
  }
  /* Семейство и пак по умолчанию: берём то, что реально помещается в память
     этой машины, а не первую строку каталога. */
  function pickDefaultModel() {
    if (wz.model.file && getPack(wz.model.file)) return;
    const usable = usableGiB(wz.model.vram) || Infinity;
    const best = CATALOG.slice().sort((a, b) => {
      const la = B.fitInfo(a).level, lb = B.fitInfo(b).level;
      const rank = x => (x === 'vram' ? 0 : x === 'split' ? 1 : x === 'unknown' ? 2 : 3);
      if (rank(la) !== rank(lb)) return rank(la) - rank(lb);
      return (b.memBytes || 0) - (a.memBytes || 0);
    })[0];
    if (!best) return;
    wz.model.family = best.base;
    const packs = familyPacks(best.base);
    const fit = packs.find(p => B.gb(p.memBytes) <= usable) || packs[0];
    wz.model.file = (fit || best).file;
    clampCtx();
  }
  function clampCtx() {
    const choices = B.ctxChoices(getPack(wz.model.file));
    if (!choices.length) return;
    if (!choices.includes(wz.model.ctx)) {
      const rec = Math.min(131072, B.ctxMax(getPack(wz.model.file)) || choices[choices.length - 1]);
      wz.model.ctx = choices.reduce((a, c) => (Math.abs(c - rec) < Math.abs(a - rec) ? c : a), choices[0]);
    }
    const kvs = kvOptions();
    if (!kvs.includes(wz.model.kv)) wz.model.kv = kvs.includes('nvfp4') ? 'nvfp4' : kvs[0];
  }
  function stepModel() {
    const families = B.familyList().sort((a, b) => a.name.localeCompare(b.name, 'ru'));
    if (!families.length) {
      return '<div><h2 class="wz-h1" tabindex="-1">' + B.esc(t('Какую модель запустим')) + '</h2>' +
        '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Каталог пуст: панель не получила список паков. Проверьте connection с GitHub в «Настройках» → «Модели» и попробуйте снова.')) +
        '</div></div></div>';
    }
    const packs = familyPacks(wz.model.family);
    const shown = wz.model.showAll ? packs : packs.slice(0, 6);
    const pack = getPack(wz.model.file);
    return '<div class="wz-two"><div>' +
      '<h2 class="wz-h1" tabindex="-1">' + B.esc(t('Какую модель запустим')) + '</h2>' +
      '<p class="wz-lead">' + B.esc(B.familyDesc(wz.model.family) || t('Выберите семейство и версию.')) + '</p>' +
      '<div class="wz-model-top">' +
      '<div class="wz-field"><label for="wz-fam">' + B.esc(t('Семейство')) + '</label><div class="select-wrap"><select id="wz-fam">' +
      families.map(f => '<option value="' + B.esc(f.base) + '"' + (f.base === wz.model.family ? ' selected' : '') + '>' +
        B.esc(f.name) + ' · ' + B.plural(f.count, '{0} версия', '{0} версии', '{0} версий') + '</option>').join('') +
      '</select><svg class="ic"><use href="#i-chevron"/></svg></div></div>' +
      /* Варианты контекста даёт панель: это значения, которые движок точно
         примет на этом железе, и они ограничены лимитом самой модели. */
      '<div class="wz-field"><label for="wz-ctx">' + B.esc(t('Контекст')) + '</label><div class="select-wrap"><select id="wz-ctx">' +
      B.ctxChoices(pack).map(c => '<option value="' + c + '"' + (c === wz.model.ctx ? ' selected' : '') + '>' +
        B.ctxLabel(c) + ' ' + B.esc(t('токенов')) + '</option>').join('') +
      '</select><svg class="ic"><use href="#i-chevron"/></svg></div></div></div>' +
      (B.ctxUnknown(pack)
        ? '<p class="hint">' + B.esc(t('Лимит контекста этого пака неизвестен — показаны все шаги движка.')) + '</p>' : '') +
      '<div class="wz-version-grid" id="wz-ver-grid">' + shown.map(verCard).join('') + '</div>' +
      (packs.length > 6 && !wz.model.showAll
        ? '<button class="link-btn" type="button" id="wz-ver-more">' + B.esc(t('Показать все {0} версий {1}',
          B.fmtInt(packs.length), (packs[0] || {}).familyRu || '')) + '</button>'
        : (wz.model.showAll ? '<button class="link-btn" type="button" id="wz-ver-less">' + B.esc(t('Свернуть список версий')) + '</button>' : '')) +
      '<details class="wz-details"><summary>' + B.esc(t('Чем отличаются версии одного семейства')) + '</summary><p>' +
      B.esc(t('Одна и та же модель лежит в нескольких размерах: чем больше байт на вес, тем ближе к оригиналу качество и тем больше памяти нужно. Компактные паки берут, когда память тесная, большие — когда важно качество и есть место в ОЗУ.')) +
      '</p></details>' +
      '</div><aside class="wz-panel accent" id="wz-mem">' + memPanel() + '</aside></div>';
  }
  function verCard(p) {
    const f = B.fitInfo(p), on = p.file === wz.model.file;
    return '<button class="ver-card' + (on ? ' is-on' : '') + '" type="button" role="radio" aria-checked="' + on + '" data-file="' + B.esc(p.file) + '">' +
      '<span class="ver-radio" aria-hidden="true"></span><span class="ver-body">' +
      '<span class="ver-name">' + B.esc(String(p.file).replace(/\.basalt$/i, '')) + '</span>' +
      '<span class="ver-size">' + B.esc(p.human) + ' ' + B.esc(t('на диске')) + ' · ' + B.esc(p.memTotal || B.fmtGiB(p.memBytes)) + ' ' + B.esc(t('памяти')) + '</span>' +
      '<span class="ver-badges"><span class="fit-badge ' + f.cls + '">' + B.esc(f.label) + '</span>' +
      (B.isInstalled(p.file) ? '<span class="pill ok"><i class="dot"></i> ' + B.esc(t('на диске')) + '</span>' : '') +
      B.kindBadge(p) + '</span>' +
      '<span class="ver-note">' + B.esc(p.desc || '') + '</span></span></button>';
  }
  /* Память при запуске: вес модели берём у каталога, KV-кэш считает панель
     (байты на токен для этого пака и формата). Нет данных — без оценки. */
  function memPanel() {
    const pack = getPack(wz.model.file) || {};
    const kv = B.kvGB(wz.model.ctx, wz.model.kv, pack);
    const modelGiB = B.gib(pack.memBytes || 0);
    const kvGiB = kv == null ? null : kv;
    const total = modelGiB + (kvGiB || 0);
    const m = memGiB(), usable = usableGiB(wz.model.vram);
    const fit = B.fitInfo(pack);
    const budget = Math.max(1, m.vram + m.ram);
    const wModel = (modelGiB / budget * 100).toFixed(1);
    const wCtx = kvGiB ? Math.max(1.5, kvGiB / budget * 100).toFixed(1) : 0;
    return '<div class="mem-panel-title">' + B.esc(t('Память при запуске')) + '</div>' +
      '<div class="mem-eq">' +
      '<span class="mem-part"><span>' + B.esc(t('Модель')) + '</span><b>' + modelGiB.toFixed(1) + '</b></span>' +
      '<span class="mem-op">+</span>' +
      '<span class="mem-part"><span>' + B.esc(t('KV-кэш')) + ' · ' + B.esc(wz.model.kv) + '</span><b>' +
      (kvGiB == null ? '—' : kvGiB.toFixed(1)) + '</b></span>' +
      '<span class="mem-op">=</span>' +
      '<span class="mem-total"><span>' + B.esc(t('Всего')) + '</span><b>' + total.toFixed(1) + ' ' + B.esc(t('ГБ')) + '</b></span>' +
      '</div>' +
      '<div class="mem-bar" aria-hidden="true"><i class="m-model" style="width:' + wModel + '%"></i>' +
      (wCtx ? '<i class="m-ctx" style="width:' + wCtx + '%;flex:none"></i>' : '') + '</div>' +
      '<div class="mem-legend"><span><i class="m-model"></i>' + B.esc(t('веса и эксперты')) + '</span>' +
      '<span><i class="m-ctx"></i>' + B.esc(t('KV-кэш')) + '</span>' +
      '<span>' + B.esc(t('в машине')) + ': ' + (m.vram ? B.fmtGiB(gpu().mem_total, 0) + ' + ' : '') +
      B.fmtGiB((hw().ram || {}).total || 0, 0) + '</span></div>' +
      '<div class="alert ' + (fit.level === 'spill' || fit.level === 'unknown' ? 'warn' : 'info') + '">' +
      '<svg class="ic"><use href="#' + (fit.level === 'spill' || fit.level === 'unknown' ? 'i-warn' : 'i-info') + '"/></svg><div>' +
      B.esc(fit.label) + (pack.memNote ? ' · ' + B.esc(pack.memNote) : '') + '</div></div>' +
      (kv == null ? '<p class="hint">' + B.esc(t('Сколько займёт KV-кэш, панель ещё не посчитала — оценка появится, когда будут данные этого пака.')) + '</p>' : '') +
      (usable != null ? '<p class="hint">' + B.esc(t('Доступно модели в режиме «{0}»: {1} ГБ — остальное менеджер просит оставить системе.',
        wz.model.vram === 'res' ? t('Оставить запас для работы') : t('Полная производительность'), usable.toFixed(1))) + '</p>' : '') +
      dlNote();
  }
  function dlNote() {
    const d = downloadOf(wz.model.file);
    if (!d) return '';
    if (d.status === 'running' || d.status === 'queued' || d.status === 'paused') {
      const p = d.percent != null ? Math.round(d.percent)
        : (d.total ? Math.round(100 * d.doneBytes / d.total) : 0);
      return '<div class="wz-progress"><div class="wz-progress-top"><span>' +
        B.esc(t('скачивание модели')) + ' · ' + B.fmtBytes(d.doneBytes) + ' / ' + B.fmtBytes(d.total) + '</span>' +
        '<span class="mono">' + p + '%</span></div><div class="bar"><i style="width:' + p + '%"></i></div>' +
        '<div class="wz-progress-meta"><span>' + B.esc(d.speed ? B.fmtMBps(d.speed) : '') + '</span>' +
        '<span>' + B.esc(t('Прогресс считает менеджер — этих чисел нет, пока качания нет.')) + '</span></div></div>';
    }
    if (d.status === 'error') {
      return '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Скачивание не удалось: {0}', d.error || t('менеджер не назвал причину'))) + '</div></div>';
    }
    return '';
  }

  /* ---------- шаг 4: папка и режим ---------- */
  function stepStorage() {
    const pack = getPack(wz.model.file) || {};
    const disk = hw().disk || {};
    /* Место на диске и размер архива — величины десятичные (их так показывает
       файловая система и Hugging Face), поэтому gb/fmtGB, а не gib/fmtGiB. */
    const need = B.gb(pack.bytes || 0);
    const free = disk.free != null ? B.gb(disk.free) : null;
    return '<div>' +
      '<h2 class="wz-h1" tabindex="-1">' + B.esc(t('Куда положить модель и сколько памяти отдать')) + '</h2>' +
      '<p class="wz-lead">' + B.esc(t('Папку можно выбрать любую: менеджер создаст её при необходимости и будет помнить. Позже вместе с уже скачанными моделями её можно перенести в «Настройках» → «Хранилище».')) + '</p>' +
      '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg>' +
      '<div class="field" style="flex:1"><label for="wz-dir">' + B.esc(t('Папка моделей')) + '</label>' +
      '<input class="input mono" id="wz-dir" value="' + B.esc(wz.dir || state.modelsDir) + '" autocomplete="off" spellcheck="false"></div>' +
      '<button class="btn subtle small" type="button" id="wz-dir-save">' + B.esc(t('Записать путь')) + '</button>' +
      (!state.modelsDir || (wz.dir || state.modelsDir) === state.modelsDir
        ? ''
        : '<button class="link-btn subtle" type="button" id="wz-dir-default">' + B.esc(t('Вернуть путь по умолчанию')) + '</button>') +
      '<span class="hint" id="wz-dir-note">' + B.esc([
        disk.mount ? t('Диск {0} · свободно {1}', disk.mount, free == null ? '—' : B.fmtGB(disk.free, 0))
          : t('Свободное место на этом диске панель не показывает.'),
        state.modelsDir ? t('по умолчанию: {0}', state.modelsDir) : '',
      ].filter(Boolean).join(' · ')) + '</span></div>' +
      (free != null && need && free < need
        ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('На диске свободно {0}, а выбранному паку нужно {1} ГБ плюс место под распаковку. Возьмите версию компактнее или другую папку — запуск с нехваткой места прервётся.',
          B.fmtGB(disk.free, 0), need.toFixed(1))) + '</div></div>' : '') +
      (state.installed.length
        ? '<p class="hint">' + B.esc(t('Модели уже есть: путь меняет только настройку. Чтобы старые файлы переехали в новую папку, воспользуйтесь «Настройки» → «Хранилище».')) + '</p>'
        : '') +
      '<div class="section-head" style="margin-top:20px"><div><h3 class="wz-sec-title">' + B.esc(t('Режим работы')) + '</h3>' +
      '<p class="hint">' + B.esc(t('Режим решает, сколько памяти остаётся системе и сколько достаётся модели.')) + '</p></div></div>' +
      '<div class="profile-grid" id="wz-profile" role="radiogroup" aria-label="' + B.esc(t('Режим работы')) + '">' +
      profileCard('res', t('Оставить запас для работы'),
        t('Часть ядер остаётся системе: браузер, IDE и созвон не дёргаются.'), 'res') +
      profileCard('full', t('Полная производительность'),
        t('Все ядра и вся память отданы модели. Для других задач ресурсов не останется.'), 'full') +
      '</div>' +
      '<div class="option-rows" style="margin-top:16px">' +
      '<div class="option-row"><span class="option-label"><svg class="ic"><use href="#i-layers"/></svg> ' + B.esc(t('KV-кэш')) + '</span>' +
      '<div class="seg mini" id="wz-kv" role="radiogroup" aria-label="' + B.esc(t('Формат KV-кэша')) + '">' +
      kvOptions().map(k => '<button type="button" role="radio" aria-checked="' + (wz.model.kv === k) + '"' +
        (wz.model.kv === k ? ' class="is-on"' : '') + ' data-k="' + k + '">' + k + '</button>').join('') +
      '</div><span class="hint" id="wz-kv-hint">' + B.esc(B.kvHint(wz.model.kv)) + '</span></div>' +
      '<div class="option-row"><span class="option-label"><svg class="ic"><use href="#i-eye"/></svg> ' + B.esc(t('Понимание изображений')) + '</span>' +
      '<button class="switch" type="button" role="switch" aria-checked="' + (wz.model.vision && visionOk()) + '"' +
      (visionOk() ? '' : ' disabled title="' + B.esc(t('В этом паке нет vision-кодировщика')) + '"') +
      ' id="wz-vision" aria-label="' + B.esc(t('Понимание изображений')) + '"><span class="switch-thumb"></span></button>' +
      '<span class="hint">' + B.esc(visionHint()) + '</span></div>' +
      '</div></div>';
  }
  function profileCard(id, title, text, mode) {
    const on = wz.model.vram === id;
    const m = memGiB(), r = reserve(mode);
    const rows = [];
    if (m.vram) rows.push([t('видеопамять'), Math.round((m.vram - r.vram) / m.vram * 100), (m.vram - r.vram).toFixed(0) + ' ' + t('ГБ')]);
    if (m.ram) rows.push([t('ОЗУ'), Math.round((m.ram - r.ram) / m.ram * 100), (m.ram - r.ram).toFixed(0) + ' ' + t('ГБ')]);
    return '<button class="profile-card' + (on ? ' is-on' : '') + '" type="button" role="radio" aria-checked="' + on + '" data-profile="' + id + '">' +
      '<span class="profile-top"><span class="ver-radio" aria-hidden="true"></span><strong>' + B.esc(title) + '</strong></span>' +
      '<small>' + B.esc(text + (m.vram ? ' · ' + t('резерв {0} видеопамяти и {1} ОЗУ', B.fmtGiB(r.vram * B.GIB, 0), B.fmtGiB(r.ram * B.GIB, 0)) : '')) + '</small>' +
      '<span class="profile-diagram">' + rows.map(row =>
        '<span class="pd-row"><span>' + B.esc(row[0]) + '</span><span class="pd-bar"><i style="width:' + row[1] + '%"></i></span><b>' + B.esc(row[2]) + '</b></span>').join('') +
      '</span></button>';
  }

  /* ---------- шаг 5: запуск ---------- */
  function runStatus() {
    const st = state.stats || {};
    if (state.loading || (B.launch && B.launch.busy)) return { kind: 'running', title: t('Модель загружается'), sub: st.state ? String(st.state) : t('движок читает веса') };
    if (state.running) {
      const tok = st.tok_s != null ? Math.round(st.tok_s) : null;
      return { kind: 'done', title: t('Сервер отвечает'), sub: t('токенов в секунду сейчас: {0}', tok == null ? '—' : B.fmtInt(tok)) };
    }
    return { kind: 'idle', title: t('Модель ещё не запущена'), sub: t('запуск поднимает сервер и загружает веса в память — это единственный шаг мастера, который по-настоящему нагружает компьютер.') };
  }
  function stepRun() {
    const pack = getPack(wz.model.file) || {};
    const word = engineWord();
    const inst = installedModel();
    const m = memGiB();
    return '<div>' +
      '<h2 class="wz-h1" tabindex="-1">' + B.esc(t('Осталось запустить')) + '</h2>' +
      '<p class="wz-lead">' + B.esc(t('Запуск поднимает сервер движка и загружает выбранную модель. Скорость мастер берёт у движка — никаких замеров «для вида».')) + '</p>' +
      '<ul class="check-list">' +
      check(engineReady() ? 'ok' : 'warn', engineReady()
        ? t('Движок {0} установлен', word) : t('Движок не установлен — запуск станет доступен после установки')) +
      check(inst ? 'ok' : 'warn', (pack.file || '—').replace(/\.basalt$/i, '') + ' · ' + (pack.human || '—') + ' ' + t('на диске')) +
      check(B.fitInfo(pack).level !== 'spill' ? 'ok' : 'warn', t('Память: {0}', B.fitInfo(pack).label)) +
      check('ok', t('Папка: {0}', wz.dir || '—')) +
      check('ok', t('Контекст {0} · KV {1} · {2}', B.ctxLabel(wz.model.ctx), wz.model.kv,
        visionOk() ? (wz.model.vision ? t('vision включён') : t('vision выключен')) : t('без vision-кодировщика'))) +
      check(m.vram ? 'ok' : 'warn', t('Режим: {0}', wz.model.vram === 'res' ? t('Оставить запас для работы') : t('Полная производительность'))) +
      '</ul>' +
      '<div class="calib-card" id="wz-run-card">' + runCardInner() + '</div>' +
      (!engineReady()
        ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Без движка модель не запустится. Можно завершить мастер: папка и параметры сохранятся, а установку движка откроет «Настройки» → «Движок».')) +
        '</div></div>'
        : !inst ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
        B.esc(t('Файл модели ещё не скачан — кнопка запуска включится после скачивания.')) + '</div></div>' : '') +
      '<div class="option-rows" style="margin-top:16px">' + shortcutRow() + installRow() + '</div>' +
      '</div>';
  }
  function shortcutRow() {
    return '<div class="option-row"><span class="option-label"><svg class="ic"><use href="#i-activity"/></svg> ' +
      B.esc(t('Значок в системе')) + '</span>' +
      '<button class="switch" type="button" role="switch" aria-checked="' + !!state.shortcut + '" id="wz-shortcut"' +
      ' aria-label="' + B.esc(t('Значок в системе')) + '"><span class="switch-thumb"></span></button>' +
      '<span class="hint">' + B.esc(t('Менеджер создаст ярлык и сможет запускаться вместе с системой; он же держит значок в трее.')) + '</span></div>';
  }
  function installRow() {
    const m = state.manager || {};
    /* Копию в папке пользователя предлагают, когда панель запущена не оттуда:
       из AppImage или из папки проекта. Windows ставится установщиком, а
       установленная копия уже на своём месте. */
    if (m.mode !== 'appimage' && m.mode !== 'source') return '';
    return '<div class="option-row"><span class="option-label"><svg class="ic"><use href="#i-shield"/></svg> ' +
      B.esc(t('Установить менеджер')) + '</span>' +
      '<button class="btn subtle small" type="button" id="wz-install-mgr">' + B.esc(t('Установить копию')) + '</button>' +
      '<span class="hint">' + B.esc(t('Менеджер поставит обычную копию в папку пользователя: её видно в меню приложений, состояние общее с AppImage.')) + '</span></div>';
  }

  /* ---------- подвал и готовность шагов ---------- */
  function stepReady(i) {
    if (i === 1) return engineReady() || !!wz.engine.decision;
    if (i === 2) return !!wz.dir;
    if (i === 3) return !!wz.model.file;
    return true;
  }
  function footNote() {
    const notes = [
      t('Язык и тема сохраняются сразу'),
      engineReady() ? t('Движок: {0}', engineWord()) : t('Шаг можно пропустить и вернуться к нему позже'),
      t('Папку моделей менеджер умеет переносить без потери файлов'),
      t('Модель можно поменять в любой момент во вкладке «Модели»'),
      state.running ? t('Модель работает — осталось завершить') : t('Запустить можно и после мастера'),
    ];
    return notes[wz.step] || '';
  }
  function renderFoot() {
    const last = wz.step === STEPS.length - 1;
    const ready = stepReady(wz.step);
    let nextLabel = t('Далее'), nextIcon = 'i-arrow-right';
    if (last) nextLabel = t('Завершить мастер');
    else if (wz.step === 3 && !B.isInstalled(wz.model.file)) nextLabel = t('Скачать модель');
    const canGo = wz.step === 0 || stepReady(wz.step - 1);
    /* На первом шаге главная кнопка — «Начать настройку» внутри шага, поэтому
       «Далее» в подвале нарочно второстепенная: две одинаковые главные кнопки
       на одном экране спорят друг с другом. */
    const nextClass = wz.step === 0 ? 'btn subtle' : 'btn primary';
    $('#wz-foot').innerHTML = '<span class="foot-note">' + B.esc(t('Шаг {0} из {1} · {2}',
      B.fmtInt(wz.step + 1), B.fmtInt(STEPS.length), footNote())) + '</span>' +
      '<span class="foot-actions">' +
      (wz.step > 0 ? '<button class="btn subtle" type="button" id="wz-back"><svg class="ic"><use href="#i-arrow-left"/></svg>' + B.esc(t('Назад')) + '</button>' : '') +
      (wz.step === 0 ? '<button class="btn subtle" type="button" id="wz-skip-all">' + B.esc(t('Пропустить мастер')) + '</button>' : '') +
      '<button class="' + nextClass + '" type="button" id="wz-next"' + (ready && canGo ? '' : ' disabled title="' + B.esc(t('Сначала выполните шаг')) + '"') + '>' +
      B.esc(nextLabel) + '<svg class="ic"><use href="#' + nextIcon + '"/></svg></button></span>';
  }
  function renderSteps() {
    $('#wz-steps').innerHTML = STEPS.map((s, i) =>
      '<button class="wz-step' + (i === wz.step ? ' is-active' : '') + (i < wz.step ? ' is-done' : '') + '" type="button" data-step="' + i + '"' +
      (i === wz.step ? ' aria-current="step"' : '') + (i <= wz.maxStep ? '' : ' disabled') + '>' +
      '<span class="wz-step-num">' + (i < wz.step ? '<svg class="ic"><use href="#i-check"/></svg>' : (i + 1)) + '</span>' +
      '<span>' + B.esc(stepLabel(s.id)) + '</span></button>' +
      (i < STEPS.length - 1 ? '<span class="wz-step-line" aria-hidden="true"></span>' : '')).join('');
  }
  const RENDER = { intro: stepIntro, engine: stepEngine, model: stepModel, storage: stepStorage, run: stepRun };

  function render() {
    renderSteps();
    const id = STEPS[wz.step].id;
    $('#wz-body').innerHTML = RENDER[id]();
    renderFoot();
    $('#wz-body').scrollTop = 0;
    bind();
    const h = $('#wz-body .wz-h1');
    if (h) h.focus();
  }

  /* ---------- обработчики шага ---------- */
  function bind() {
    const id = STEPS[wz.step].id;
    if (id === 'intro') bindIntro();
    if (id === 'engine') bindEngine();
    if (id === 'model') bindModel();
    if (id === 'storage') bindStorage();
    if (id === 'run') bindRun();
    bindFoot();
  }

  let footBound = false;
  function bindFoot() {
    if (footBound) return;
    footBound = true;
    $('#wz-foot').addEventListener('click', e => {
      const btn = e.target.closest('button');
      if (!btn || btn.disabled) return;
      if (btn.id === 'wz-back') go(wz.step - 1);
      else if (btn.id === 'wz-next') next();
      else if (btn.id === 'wz-skip-all') tryClose();
    });
  }
  function next() {
    if (!stepReady(wz.step)) return;
    if (wz.step === STEPS.length - 1) { finish(); return; }
    if (wz.step === 2) {
      // путь мог измениться в поле после сохранения — сначала записываем его
      const input = $('#wz-dir'), typed = input ? input.value.trim() : '';
      if (typed && typed !== wz.dir) { saveDir(true); return; }
      if (!wz.dirSaved) { saveDir(true); return; }
    }
    if (wz.step === 3 && !B.isInstalled(wz.model.file)) { downloadModel(); return; }
    go(wz.step + 1);
  }

  function bindIntro() {
    $('#wz-start').addEventListener('click', () => go(1));
  }
  /* Пилюли языка живут в шапке мастера, а не в теле шага: переключение языка
     доступно на любом шаге и ведёт тот же маршрут, что селект в «Настройках»
     (язык пишет панель, страница перезагружается уже со словарём). */
  function bindLangs() {
    $('#wz-langs').addEventListener('click', e => {
      const p = e.target.closest('[data-lang]');
      if (!p || p.dataset.lang === state.lang) return;
      B.setLang(p.dataset.lang);
    });
  }

  function bindEngine() {
    const dl = $('#wz-eng-dl');
    if (dl) dl.addEventListener('click', downloadEngine);
    const check_ = $('#wz-eng-check');
    if (check_) check_.addEventListener('click', () => checkReleases());
    const skip = $('#wz-eng-skip');
    if (skip) skip.addEventListener('click', () => {
      wz.engine.decision = 'skip';
      render();
      note('warn', t('Шаг пропущен'), t('Движок можно поставить в «Настройках» → «Движок».'));
    });
    const recheck = $('#wz-fork-recheck');
    if (recheck) recheck.addEventListener('click', () => {
      B.act('/api/fork-check', {}).then(() => { render(); note('info', t('Сверка выполнена'), t('результат — в списке проверок справа.')); },
        () => note('err', t('Сверка не выполнена'), t('панель не ответила')));
    });
    const fs = $('#wz-fork-skip');
    if (fs) fs.addEventListener('click', () => {
      B.act('/api/fork-skip', {}).then(() => render(), () => note('err', t('Не получилось')));
    });
  }
  /* Релизы спрашиваем один раз за шаг: у панели свой кеш на 6 часов, повторный
     запрос с force нужен только если список не пришёл. */
  function checkReleases(force) {
    if (wz.busy) return Promise.resolve();
    wz.busy = true;
    renderStepPart();
    return B.act('/api/update-check', { force: !!force })
      .then(() => { wz.busy = false; render(); },
        e => { wz.busy = false; render(); note('err', t('Релизы не получены'), e.message); });
  }
  function downloadEngine() {
    if (wz.busy) return;
    wz.busy = true;
    B.act('/api/update', {}).then(() => {
      note('info', t('Скачивание началось'), t('Полоса показывает байты, которые уже пришли.'));
      renderStepPart();
    }, e => { wz.busy = false; note('err', t('Установка не началась'), e.message); });
  }

  function bindModel() {
    pickDefaultModel();
    const fam = $('#wz-fam');
    if (fam) fam.addEventListener('change', e => {
      /* render() пересоздаёт шаг целиком — если этого не учесть, клавиатурный
         выбор (стрелки в списке) терял фокус на каждом нажатии */
      const hadFocus = document.activeElement === fam;
      wz.model.family = e.target.value;
      const packs = familyPacks(e.target.value);
      const cur = packs.find(p => p.file === wz.model.file);
      wz.model.file = cur ? cur.file : (packs[0] ? packs[0].file : null);
      clampCtx();
      wz.model.showAll = false;
      render();
      if (hadFocus) { const f = $('#wz-fam'); if (f) f.focus(); }
    });
    const ctx = $('#wz-ctx');
    if (ctx) ctx.addEventListener('change', e => {
      wz.model.ctx = Number(e.target.value);
      $('#wz-mem').innerHTML = memPanel();
      renderFoot();
    });
    const grid = $('#wz-ver-grid');
    if (grid) grid.addEventListener('click', e => {
      const card = e.target.closest('[data-file]');
      if (!card) return;
      wz.model.file = card.dataset.file;
      clampCtx();
      $$('#wz-ver-grid .ver-card').forEach(c => {
        const on = c === card;
        c.classList.toggle('is-on', on);
        c.setAttribute('aria-checked', String(on));
      });
      $('#wz-mem').innerHTML = memPanel();
      renderFoot();
    });
    const more = $('#wz-ver-more'), less = $('#wz-ver-less');
    if (more) more.addEventListener('click', () => { wz.model.showAll = true; render(); });
    if (less) less.addEventListener('click', () => { wz.model.showAll = false; render(); });
  }
  function downloadModel() {
    if (wz.busy || !wz.model.file) return;
    const d = downloadOf(wz.model.file);
    if (d && (d.status === 'running' || d.status === 'queued')) {
      note('info', t('Модель уже качается'), t('Прогресс — под карточкой памяти.'));
      return;
    }
    wz.busy = true;
    B.act('/api/download', { file: wz.model.file }).then(() => {
      wz.busy = false;
      note('info', t('Скачивание началось'), t('Шаг откроется дальше, когда файл появится на диске.'));
      renderStepPart();
    }, e => { wz.busy = false; note('err', t('Скачивание не началось'), e.message); });
  }

  function bindStorage() {
    const save = $('#wz-dir-save');
    if (save) save.addEventListener('click', () => saveDir(false));
    const back = $('#wz-dir-default');
    if (back) back.addEventListener('click', () => {
      wz.dir = '';
      render();
      note('info', t('Показан путь по умолчанию'), state.modelsDir);
    });
    const input = $('#wz-dir');
    if (input) input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); saveDir(false); } });
    const prof = $('#wz-profile');
    if (prof) prof.addEventListener('click', e => {
      const card = e.target.closest('[data-profile]');
      if (!card) return;
      wz.model.vram = card.dataset.profile;
      $$('#wz-profile .profile-card').forEach(c => {
        const on = c === card;
        c.classList.toggle('is-on', on);
        c.setAttribute('aria-checked', String(on));
      });
      render();
    });
    const kv = $('#wz-kv');
    if (kv) kv.addEventListener('click', e => {
      const b = e.target.closest('[data-k]');
      if (!b) return;
      wz.model.kv = b.dataset.k;
      $$('#wz-kv [role="radio"]').forEach(x => {
        const on = x === b;
        x.classList.toggle('is-on', on);
        x.setAttribute('aria-checked', String(on));
      });
      $('#wz-kv-hint').textContent = B.kvHint(wz.model.kv);
      $('#wz-mem').innerHTML = memPanel();
    });
    const vision = $('#wz-vision');
    if (vision) vision.addEventListener('click', () => {
      if (!visionOk()) return;
      wz.model.vision = !wz.model.vision;
      vision.setAttribute('aria-checked', String(wz.model.vision));
    });
  }
  /* Путь пишем сразу: панель должна успеть создать папку до скачивания модели. */
  function saveDir(thenNext) {
    const input = $('#wz-dir');
    const dir = input ? input.value.trim() : '';
    if (!dir) {
      if (input) input.focus();
      note('err', t('Нужен путь'), t('Укажите папку, где будут лежать модели.'));
      return;
    }
    wz.dir = dir;
    wz.busy = true;
    B.act('/api/paths', { models_dir: dir }).then(res => {
      wz.busy = false;
      wz.dirSaved = true;
      note('ok', t('Папка сохранена'), (res && res.message) || dir);
      renderFoot();
      if (thenNext) go(wz.step + 1);
    }, e => {
      wz.busy = false;
      note('err', t('Путь не записан'), e.message);
    });
  }

  function bindRun() {
    const go_ = $('#wz-run-go');
    if (go_) go_.addEventListener('click', launchFromWizard);
    const again = $('#wz-run-again');
    if (again) again.addEventListener('click', launchFromWizard);
    const sw = $('#wz-shortcut');
    if (sw) sw.addEventListener('click', () => {
      const on = !state.shortcut;
      sw.setAttribute('aria-checked', String(on));
      B.act('/api/shortcut', { remove: !on }).then(() => {
        note('ok', on ? t('Ярлык создан') : t('Ярлык убран'));
      }, () => sw.setAttribute('aria-checked', String(!on)));
    });
    const ins = $('#wz-install-mgr');
    if (ins) ins.addEventListener('click', () => {
      B.openModal({
        eyebrow: t('Менеджер'), title: t('Установить копию менеджера?'), wide: true,
        body: '<p>' + t('Копия ляжет в папку пользователя и будет видна в меню приложений. Настройки и модели останутся общие.') + '</p>' +
          '<ul class="plan-list"><li><svg class="ic"><use href="#i-check"/></svg><span>' +
          t('Модель и сервер при этом не останавливаются.') + '</span></li></ul>',
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          {
            label: t('Установить'), className: 'primary', icon: 'i-check', onClick: () => {
              B.setModalBusy(true);
              B.act('/api/install-manager', { autostart: true }).then(res => {
                B.setModalBusy(false);   // окно переходит к итогу: кнопки должны кликабельно работать
                B.setModalBody('<p>' + B.esc((res && res.message) || t('Копия установлена.')) + '</p>');
                B.setModalActions([{ label: t('Понятно'), className: 'primary', onClick: () => B.closeModal() }]);
              }, () => B.closeModal());
            }
          }
        ]
      });
    });
  }
  /* Пульт и мастер пишут одни и те же параметры и одним маршрутом, но мастер
     не прогоняет свой выбор через контролы пульта: они при синхронизации
     переставили бы контекст на «свой». Резерв и потоки берём из формул пульта,
     чтобы POST и карточки режимов показывали одно и то же. */
  function launchFromWizard() {
    if (!engineReady() || !installedModel()) return;
    const m = installedModel();
    B.launch.post({
      file: wz.model.file,
      alias: m.alias || 'basalt',
      max_context: wz.model.ctx,
      kv: wz.model.kv,
      vram_reserve_mib: Math.round(B.launch.reserveGiB(wz.model.vram) * 1024),
      ram_reserve_mib: Math.round(B.launch.ramReserveGiB(wz.model.vram) * 1024),
      pool_workers: B.launch.poolWorkers(wz.model.vram),
      vision: !!(wz.model.vision && visionOk()),
    }).then(() => renderStepPart(), e => note('err', t('Запуск не получился'), e.message));
  }

  /* ---------- ход операций внутри мастера ----------
     Полный render() каждую секунду сбросил бы фокус и ввод в поле пути,
     поэтому перерисовываем только тот кусок, где идёт работа. */
  let lastSig = '';
  function stepSig() {
    const id = STEPS[wz.step].id;
    const upd = state.update || {};
    const st = state.stats || {};
    if (id === 'engine') return [upd.active, upd.done, upd.error, upd.latest, upd.checking, engineWord(), state.fork && state.fork.ok].join('|');
    if (id === 'model') {
      const d = downloadOf(wz.model.file) || {};
      return [B.isInstalled(wz.model.file), d.status, Math.round((d.percent || 0) / 5), CATALOG.length].join('|');
    }
    if (id === 'run') return [state.running, state.loading, st.state, st.tok_s == null ? null : Math.round(st.tok_s), state.shortcut, installedModel() ? 1 : 0, B.launch.busy].join('|');
    return id;
  }
  function renderStepPart() {
    const id = STEPS[wz.step].id;
    if (id === 'engine') {
      const box = $('#wz-engine-box');
      if (box) box.innerHTML = engineBox();
      bindEngine();
      renderFoot();
    } else if (id === 'model') {
      const box = $('#wz-mem');
      if (box) box.innerHTML = memPanel();
      const list = $('#wz-ver-grid');
      if (list) {
        const packs = familyPacks(wz.model.family);
        list.innerHTML = (wz.model.showAll ? packs : packs.slice(0, 6)).map(verCard).join('');
      }
      renderFoot();
    } else if (id === 'run') {
      const card = $('#wz-run-card');
      if (card) card.outerHTML = '<div class="calib-card" id="wz-run-card">' + runCardInner() + '</div>';
      bindRun();
      renderFoot();
    }
  }
  function runCardInner() {
    const st = runStatus();
    return '<div class="calib-main"><span class="calib-ico"><svg class="ic"><use href="#' +
      /* «▶» читался как «уже играет»; это статус сервера, а не кнопка:
         не запущен — значок сервера, загрузка — пульс, готово — галочка */
      (st.kind === 'done' ? 'i-check' : st.kind === 'running' ? 'i-activity' : 'i-server') + '"/></svg></span>' +
      '<div><strong>' + B.esc(st.title) + '</strong><span id="wz-run-note">' + B.esc(st.sub) + '</span></div></div>' +
      '<div class="calib-actions">' +
      (st.kind === 'idle'
        ? '<button class="btn primary small" type="button" id="wz-run-go"' +
        (engineReady() && installedModel() ? '' : ' disabled') + '>' + B.esc(t('Запустить модель')) + '</button>'
        : st.kind === 'running'
          ? '<span class="pill warn-soft"><i class="dot"></i> ' + B.esc(t('загрузка')) + '</span>'
          : '<button class="btn subtle small" type="button" id="wz-run-again">' + B.esc(t('Перезапустить')) + '</button>') +
      '</div>';
  }
  /* Один раз на событие: снимок приходит каждую секунду, и без «уже видели»
     мастер повторял бы одно и то же сообщение десятками. */
  let seen = {};
  function wizardTick() {
    if (!wz.open) return;
    const id = STEPS[wz.step].id, upd = state.update || {};
    if (id === 'engine') {
      if (upd.done && seen.updDone !== (upd.message || '1')) {
        seen.updDone = upd.message || '1';
        wz.busy = false;
        note('ok', t('Движок установлен'), upd.message || engineWord());
      }
      if (upd.error && seen.updErr !== upd.error) {
        seen.updErr = upd.error;
        wz.busy = false;
        note('err', t('Движок не установлен'), upd.error);
      }
    }
    if (id === 'model') {
      const d = downloadOf(wz.model.file);
      if (d && d.status === 'done' && seen.dlDone !== d.file) {
        seen.dlDone = d.file;
        note('ok', t('Модель на диске'), t('Теперь можно продолжить настройку.'));
      }
      if (d && d.status === 'error' && seen.dlErr !== (d.error || d.file)) {
        seen.dlErr = d.error || d.file;
        note('err', t('Скачивание не удалось'), d.error || t('менеджер не назвал причину'));
      }
    }
    if (id === 'run') {
      if (state.running && seen.running !== 'yes') { seen.running = 'yes'; note('ok', t('Модель отвечает'), t('Скорость видно в пульте и на карте экспертов.')); }
      if (!state.running && !state.loading && seen.running === 'yes') { seen.running = 'no'; }
    }
    const sig = stepSig();
    if (sig !== lastSig) { lastSig = sig; renderStepPart(); }
  }

  /* ---------- применение результата ---------- */
  function finish() {
    const wasRunning = state.running || state.loading;
    close();
    B.refresh();
    B.setView('main');
    B.toast(t('Мастер завершён'), wasRunning
      ? t('Модель отвечает по адресу {0}', state.net.urlLocal || t('адрес посмотрите в разделе «API»'))
      : t('Настройки сохранены — запуск доступен в пульте.'), 'ok');
  }

  /* ---------- открытие / закрытие ---------- */
  function focusables() {
    return $$('#wizard .wizard-card a[href], #wizard .wizard-card button:not([disabled]), #wizard .wizard-card input:not([disabled]), #wizard .wizard-card select:not([disabled]), #wizard .wizard-card textarea, #wizard .wizard-card [tabindex]:not([tabindex="-1"])')
      .filter(el => el.offsetParent !== null || el === document.activeElement);
  }
  function trapFocus(e) {
    const list = focusables();
    if (!list.length) return;
    const first = list[0], last = list[list.length - 1];
    if (e.shiftKey && (document.activeElement === first || !document.querySelector('#wizard').contains(document.activeElement))) {
      e.preventDefault(); last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault(); first.focus();
    }
  }

  function open(opts) {
    opts = opts || {};
    // явный вход — всегда кнопка «Мастер настройки» (или ссылка в тексте),
    // поэтому мастер открывается и после применения: шаг, движок и модель
    // помнятся, пользователь видит настройки и может пройти заново
    if (opts.reset) {
      wz.step = 0; wz.maxStep = 0;
      wz.engine = { decision: null };
      wz.model = { family: null, file: null, ctx: 131072, vram: 'res', kv: 'nvfp4', vision: true, showAll: false };
      wz.dir = state.modelsDir || '';
      wz.dirSaved = false;
      seen = {}; lastSig = '';
    }
    if (!wz.dir) wz.dir = state.modelsDir || '';
    if (!wz.model.file) { pickDefaultModel(); if (!wz.model.ctx) wz.model.ctx = 131072; clampCtx(); }
    hideNote();
    wz.open = true;
    wz.touched = true;
    $('#wizard').hidden = false;
    wz.prevFocus = document.activeElement;
    render();
    B.syncScrollLock();
    // релизы нужны на втором шаге; просим их заранее, чтобы карточка не пугала пустотой
    if (!engineReady() && !state.update.latest && !state.update.checking) checkReleases(false);
  }
  function close() {
    wz.open = false;
    hideNote();
    $('#wizard').hidden = true;
    B.syncScrollLock();
    const prev = wz.prevFocus;
    if (prev && document.contains(prev)) prev.focus();
  }
  function tryClose() {
    if (!wz.open) return;
    B.openModal({
      eyebrow: t('Мастер настройки'), title: t('Закончить позже?'),
      body: '<p>' + t('Мастер запомнит, на каком шаге вы остановились, и продолжит с того же места. Движок и модель при этом не установлены — запуск модели будет недоступен.') + '</p>' +
        '<div class="folder-row"><svg class="ic"><use href="#i-info"/></svg><code>' +
        B.esc(t('настройки: мастер не завершён · шаг {0} из {1}', B.fmtInt(wz.step + 1), B.fmtInt(STEPS.length))) + '</code></div>',
      actions: [
        { label: t('Вернуться к мастеру'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Закрыть мастер'), className: 'primary', onClick: () => {
            B.closeModal();
            close();
            B.toast(t('Мастер закрыт'), t('Движок и модель не настроены. Мастер продолжит с шага {0} — кнопка «Мастер настройки» в разделе «Настройки».', B.fmtInt(wz.step + 1)), 'warn');
          }
        }
      ]
    });
  }

  function go(i) {
    if (i < 0 || i >= STEPS.length) return;
    if (i !== wz.step) hideNote();   // ответ относится к прошлому шагу — на новом он только мешает
    if (i === 3) pickDefaultModel();
    wz.step = i;
    wz.maxStep = Math.max(wz.maxStep, i);
    lastSig = '';
    render();
  }

  /* Явный вход — кнопка «Мастер настройки» или ссылка в тексте.
     Первый вход за сеанс — с начала; дальше мастер продолжает с запомненного
     шага, ровно как обещает диалог «Закончить позже?» и тост в настройках. */
  wz.openWizard = function (opts) {
    opts = opts || {};
    if (opts.reset === undefined)
      opts.reset = !wz.touched;
    open(opts);
  };
  wz.closeWizard = close;
  /* Возврат в мастер после перезагрузки страницы (смена языка): открываем с
     сохранённым шагом — «память о шаге» та же, что у кнопки «Мастер настройки». */
  wz.resumeWizard = function (step, maxStep) {
    if (wz.open) return;
    open({ reset: false });
    wz.maxStep = Math.max(wz.maxStep, maxStep || 0);
    if (step > 0 && step < STEPS.length) go(step);
  };
  wz.go = go;
  wz.tryClose = tryClose;
  wz.trapFocus = trapFocus;
  wz.isOpen = () => wz.open;
  wz.isApplied = isApplied;
  /* Первый запуск: панель уже рассказала, что движка и моделей нет. */
  wz.autoOpen = function () {
    if (wz.open) return false;
    if (isApplied() || state.engine.version || state.installed.length) return false;
    open({ reset: true });
    return true;
  };

  B.initWizard = function () {
    langPills();
    bindLangs();
    $('#wz-steps').addEventListener('click', e => {
      const btn = e.target.closest('[data-step]');
      if (btn && !btn.disabled) go(Number(btn.dataset.step));
    });
    $('#wz-later').addEventListener('click', tryClose);
    /* крестик в шапке — тот же путь, что «Закончить позже»: мастер помнит шаг,
       а спрос «Закончить позже?» предохраняет от случайного закрытия */
    $('#wz-x').addEventListener('click', tryClose);
    $('#wz-note-close').addEventListener('click', hideNote);
    $('#wizard').addEventListener('mousedown', e => { if (e.target === $('#wizard')) tryClose(); });
    B.onShown(wizardTick);
  };
})();
