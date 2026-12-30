/* ==========================================================================
   Пульт запуска, метрики движка и мониторинг компьютера.

   Числа на экране берутся из снимка панели: генерировать «правдоподобные»
   значения интерфейсу не за чем — движок отдаёт настоящие токены в секунду,
   историю за последнюю минуту и загрузку железа.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state, getPack, fmtInt, fmtGB, fmtMBps, kvGB, ctxLabel, clamp } = B;

  const launch = B.launch = {
    busy: false,
    history: { decode: [], prefill: [], cpu: [], gpu: [], vram: [], ram: [], disk: [] },
    best: { decode: 0, prefill: 0 },
  };

  function shortFile(file) { return String(file || '').replace(/\.basalt$/i, ''); }

  /* Понимает ли пак изображения. Порядок такой:
       1. пак скачан — решает заголовок файла (`vision_ok`), его читает панель:
          вызывающий код проверяет `visionOk` сам и блокирует переключатель;
       2. пака ещё нет на диске — флаг каталога `vision` (одинаков на семи
          языках, кладёт tools/gen-catalog.py);
       3. пака нет и в каталоге (добавлен кнопкой «Обновить модели») — остаётся
          имя: база, файл и репозиторий не переводятся.
     По описанию решать нельзя: переводится текст, а поддержка изображений —
     нет. Из-за этого в китайском интерфейсе у того же Qwen3.8-FN переключатель
     «зрения» гас: в китайском описании слова «vision» нет. */
  function visionSupported(pack) {
    if (!pack) return false;
    if (typeof pack.vision === 'boolean') return pack.vision;
    const hay = ((pack.repo || '') + ' ' + (pack.file || '') + ' ' +
      (pack.base || '') + ' ' + (pack.family || '')).toLowerCase();
    return /\bvl[-_]|vision|vlm|multimodal/.test(hay);
  }
  B.visionSupported = visionSupported;

  /* ---------- Параметры запуска ----------
     Резерв памяти и число потоков считаются по режиму «вся память» /
     «оставить место другим» — те же формулы, что в 1.2 и в Strata: VRAM
     full max(0.5 ГБ, 5%) / shared max(1 ГБ, 10%); ОЗУ full max(2 ГБ, 12.5%) /
     shared max(4 ГБ, 25%); потоки full — все ядра, shared — ядра минус
     max(2, 20%). Считаем здесь, а не на сервере: режим выбирает пользователь
     в пульта, и ему нужен ответ до отправки запроса. */
  const MIB = 1024 * 1024, GIB = 1024 * 1024 * 1024;
  function hwNow() { return state.hw || {}; }
  function reserveMib(mode) {
    const gib = ((hwNow().gpu || {}).mem_total || 0) / GIB;
    if (!gib) return 0;
    const mib = gib * 1024;
    return (mode || state.current.vram) === 'full' ? Math.max(512, Math.round(mib * 0.05)) : Math.max(1024, Math.round(mib * 0.10));
  }
  function ramReserveMib(mode) {
    const gib = ((hwNow().ram || {}).total || 0) / GIB;
    if (!gib) return 0;
    const mib = gib * 1024;
    return (mode || state.current.vram) === 'full' ? Math.max(2048, Math.round(mib * 0.125)) : Math.max(4096, Math.round(mib * 0.25));
  }
  function poolWorkers(mode) {
    const cores = (hwNow().cpu || {}).cores || 0;
    if (!cores) return 0;
    return (mode || state.current.vram) === 'full' ? cores : Math.max(1, cores - Math.max(2, Math.ceil(cores * 0.2)));
  }

  function launchParams() {
    const m = state.installed.find(x => x.file === state.current.model) || {};
    return {
      file: state.current.model,
      alias: m.alias || 'basalt',
      max_context: state.current.ctx,
      kv: state.current.kv,
      vram_reserve_mib: reserveMib(),
      ram_reserve_mib: ramReserveMib(),
      pool_workers: poolWorkers(),
      vision: !!state.current.vision,
    };
  }

  /* Эталон для плашки «параметры изменены» — сохранённые параметры самой
     модели: контекст, KV-кэш и видение приходят в строке библиотеки. Резерв
     памяти и потоки в конфиге общие на все модели, поэтому с ними сравниваем
     положение переключателя «вся память / оставить запас». */
  function baseline() {
    return state.installed.find(m => m.file === state.current.model) || {};
  }
  /* Видение в конфиге модели: null — не задавалось (движок решит сам),
     «off»/false — выключено, всё остальное (в том числе "dynamic") — включено. */
  function visionOn(m) {
    if (!m || m.vision == null) return !!state.saved.vision;
    return !(m.vision === false || String(m.vision).toLowerCase() === 'off');
  }
  function isDirty() {
    const m = baseline();
    if (!state.current.model) return false;
    if (state.current.model !== state.saved.model) return true;
    if (state.current.vram !== state.saved.vram) return true;
    if (m.ctx != null && state.current.ctx && state.current.ctx !== m.ctx) return true;
    if (m.kv && state.current.kv !== m.kv) return true;
    if (m.vision != null && !!state.current.vision !== visionOn(m)) return true;
    return false;
  }
  launch.isDirty = isDirty;
  launch.params = launchParams;
  /* Резерв памяти в гигабайтах — для карточек режима вне пульта (мастер).
     Формула одна: две разные формулы резерва обязательно разошлись бы
     числами на одном экране. */
  launch.reserveGiB = mode => reserveMib(mode) / 1024;
  launch.ramReserveGiB = mode => ramReserveMib(mode) / 1024;
  launch.poolWorkers = poolWorkers;

  /* ---------- Списки и подсказки пульта ---------- */
  function fillModelSelect() {
    const sel = $('#q-model');
    if (!sel) return;
    // в список — только целые файлы: прерванную закачку запускать нечем
    const files = state.installed.filter(m => m.ok !== false).map(m => m.file);
    if (!files.length) {
      B.setOptions(sel, '<option value="" disabled selected>' + B.esc(B.t('Модели не установлены — выберите пак в каталоге')) + '</option>');
      state.current.model = '';
      return;
    }
    if (!files.includes(state.current.model)) {
      state.current.model = (state.running && files.includes(state.loadedFile) ? state.loadedFile : files[0]);
    }
    /* B.setOptions не трогает список, пока пользователь в нём: иначе секундный
       опрос сворачивал раскрытый выпадающий список посреди прокрутки */
    B.setOptions(sel, files.map(file => {
      const p = getPack(file);
      const label = p ? (p.familyRu + ' · ' + p.human + ' · ' + shortFile(file)) : shortFile(file);
      return '<option value="' + B.esc(file) + '">' + B.esc(label) + '</option>';
    }).join(''));
    if (document.activeElement !== sel) sel.value = state.current.model;
  }

  /* Список контекстов зависит от модели: у пака, рассчитанного на 128K, не
     может быть «1M», поэтому такие варианты просто не показываются. Выбор
     держим свой для каждой модели: переключились обратно — вернулся и ваш
     контекст, а не тот, что был выбран для соседней модели. */
  const ctxByModel = new Map();
  function fillCtxSelect(pack, model) {
    const sel = $('#q-ctx');
    if (!sel) return;
    const choices = B.ctxChoices(pack);
    const advice = B.adviceFor(pack);
    const savedCtx = (state.installed.find(m => m.file === model) || {}).ctx;
    // порядок: сохранённый для этой модели → конфиг движка → совет под железо → максимум
    let want = ctxByModel.has(model) ? ctxByModel.get(model)
      : (savedCtx && choices.includes(savedCtx) ? savedCtx
        : (choices.indexOf(state.saved.ctx) >= 0 ? state.saved.ctx : null)
          ?? (advice.recommend != null ? advice.recommend : null)
          ?? (choices.length ? choices[choices.length - 1] : 0));
    if (!choices.includes(want)) {
      const notMore = choices.filter(c => c <= want);
      want = notMore.length ? notMore[notMore.length - 1] : (choices[0] || 0);
    }
    ctxByModel.set(model, want);
    state.current.ctx = want;

    const sig = choices.join(',');
    if (sel.dataset.sig !== sig) {
      sel.dataset.sig = sig;
      B.setOptions(sel, choices.map(c => '<option value="' + c + '">' + ctxLabel(c) + ' ' + B.esc(B.t('токенов')) + '</option>').join(''));
    }
    if (document.activeElement !== sel) sel.value = String(state.current.ctx);
  }

  function syncFields() {
    fillModelSelect();
    // пак берём после заполнения списка: без установленных моделей current.model
    // мог остаться от уже удалённого пака, а getPack показал бы данные «призрака»
    const hasModels = state.installed.length > 0;
    const pack = hasModels ? getPack(state.current.model) : null;
    if (document.activeElement !== $('#q-model')) $('#q-model').value = state.current.model;
    fillCtxSelect(pack, state.current.model);
    $('#launch-size').textContent = pack ? pack.human : '—';
    $('#q-model-note').textContent = !hasModels ? B.t('Откройте «Модели» и скачайте пак — он появится здесь автоматически')
      : pack ? (pack.familyRu + ' · ' + (pack.rec ? B.t('рекомендовано для этого ПК') + ' · ' : '') + pack.human + ' ' + B.t('на диске'))
        : B.t('Сначала установите модель');

    /* Подсказка контекста: оценка KV-кэша и потолок модели. Байты на токен
       знает панель; без них оценку не показываем — выдуманное число здесь
       хуже, чем пустое место. */
    const hints = [ctxLabel(state.current.ctx) + ' ' + B.t('контекста')];
    const kv = kvGB(state.current.ctx, state.current.kv, pack);
    if (kv != null) hints.push(B.t('KV-кэш ≈ {0}', (kv >= 10 ? kv.toFixed(0) : kv.toFixed(1)) + ' ' + B.t('ГБ')));
    const advice = B.adviceFor(pack);
    const max = advice.model_max != null ? advice.model_max : B.ctxMax(pack);
    if (max != null) hints.push(B.t('максимум контекста модели {0}', ctxLabel(max)));
    $('#ctx-hint').textContent = hints.join(' · ');

    /* Форматы KV принимает движок, и они зависят от семейства модели: показываем
       только те, что прошли проверку, — иначе выбранное значение улетит в
       ошибку при старте. */
    const kvList = (advice.kv_options && advice.kv_options.length ? advice.kv_options : ['fp16', 'f32', 'int8', 'fp8', 'nvfp4', 'k8v4', 'k8v5']);
    if (!kvList.includes(state.current.kv)) state.current.kv = kvList.includes(state.saved.kv) ? state.saved.kv : kvList[0];
    $('#kv-hint').textContent = B.kvHint(state.current.kv);

    /* Обе карточки описывают свой режим, хотя выбрана одна: числа берём из
       тех же формул, что и тело POST, — пользователь видит именно тот резерв,
       который получит модель. Полоса показывает, какая доля видеопамяти
       достаётся модели. */
    const totalGB = B.gib((hwNow().gpu || {}).mem_total || 0);
    ['full', 'res'].forEach(mode => {
      const vram = reserveMib(mode) / 1024, ram = ramReserveMib(mode) / 1024;
      $('#mode-' + mode + '-meter').style.width = totalGB
        ? Math.max(2, Math.round((totalGB - vram) / totalGB * 100)) + '%' : '0';
    });
    $('#mode-res-sub').textContent = totalGB
      ? B.t('Системе останется ≈ {ram} ГБ ОЗУ и {vram} ГБ видеопамяти · браузер и IDE не подтормаживают',
        { ram: (ramReserveMib('res') / 1024).toFixed(1), vram: (reserveMib('res') / 1024).toFixed(1) })
      : B.t('Память машины ещё не определена');
    $('#mode-full-sub').textContent = totalGB
      ? B.t('Модель получает все {vram} ГБ видеопамяти и все {cores} ядер · на другие задачи ресурсов не останется',
        { vram: totalGB.toFixed(1), cores: (hwNow().cpu || {}).cores || B.t('все') })
      : B.t('Максимум видеопамяти и все ядра — модели');

    /* Подсказка под переключателем режима памяти. Подстановки именованные:
       в разных языках «видеопамять» и «ОЗУ» идут в разном порядке. */
    $('#vram-hint').textContent = state.current.vram === 'res'
      ? B.t('Модель получит {vram} видеопамяти и {ram} ОЗУ — остальное остаётся системе и приложениям',
        { vram: (reserveMib() / 1024).toFixed(1) + ' ' + B.t('ГБ'),
          ram: (ramReserveMib() / 1024).toFixed(1) + ' ' + B.t('ГБ') })
      : B.t('Модель получает всю память — на другие задачи ресурсов не останется');

    const supported = visionSupported(pack);
    const visionOk = pack ? (state.installed.find(m => m.file === state.current.model) || {}).visionOk : null;
    const visionEnabled = !!state.current.vision && visionOk !== false && supported;
    if (pack && visionOk === false && state.current.vision) state.current.vision = false;
    $('#vision-hint').textContent = !pack ? B.t('Поддержка появится после установки модели')
      : visionOk === false ? B.t('Этот пак собран без vision-кодировщика — переключатель недоступен')
      : visionEnabled ? B.t('Модель понимает изображения — кодировщик включится при необходимости')
      : B.t('Кодировщик изображений выключен — экономия видеопамяти');

    $$('#vram-seg [role="radio"]').forEach(btn => {
      const on = btn.dataset.v === state.current.vram;
      btn.setAttribute('aria-checked', String(on));
      btn.classList.toggle('is-on', on);
    });
    $$('#kv-seg [role="radio"]').forEach(btn => {
      const on = btn.dataset.k === state.current.kv;
      btn.setAttribute('aria-checked', String(on));
      btn.classList.toggle('is-on', on);
    });
    $$('#kv-seg [role="radio"]').forEach(btn => { btn.hidden = !kvList.includes(btn.dataset.k); });
    const vis = $('#q-vision');
    vis.disabled = visionOk === false;
    vis.setAttribute('aria-checked', String(visionEnabled));
    vis.title = visionOk === false ? B.t('В этом паке нет vision-кодировщика') : '';

    const dirty = isDirty();
    // «Параметры изменены» при пустой библиотеке — шум: сравнивать не с чем
    $('#q-dirty').hidden = !dirty || state.loading || !hasModels;
    $('#q-load').hidden = !state.loading;
    $('#q-status').hidden = !!state.loading;
    $('#q-status').className = 'pill ' + (state.running ? 'ok' : 'warn');
    $('#q-status-text').textContent = state.running ? B.t('Сервер работает') : B.t('Сервер остановлен');
    const ld = state.stats && state.stats.load ? state.stats.load : null;
    $('#q-load-text').textContent = state.loading
      ? (ld && ld.percent != null ? B.t('Загрузка модели {0} %', ld.percent) : B.t('Загрузка модели…')) : '';
    const btn = $('#q-btn');
    /* Большая кнопка — единый пульт запуска: она делает ровно то, что на ней
       написано. Модель загружена и параметры не менялись — кнопка «Выгрузить
       модель» и жмёт выгрузку. Маленькая «Выгрузить» появляется рядом только
       тогда, когда большая занята другим («Применить и перезапустить»): иначе
       рядом вставало две кнопки про выгрузку, а большая делала запуск. */
    const canUnload = state.running && !!state.loadedFile && !dirty && hasModels;
    if (launch.busy || state.loading) {
      btn.disabled = true;
      btn.classList.remove('danger'); btn.classList.add('primary');
      btn.innerHTML = '<span class="spinner" aria-hidden="true"></span>' + B.esc(B.t('Запуск…'));
    } else {
      // запуск заблокирован, если форк движка не под эту видеокарту: решает сервер
      const canStart = !(state.fork && state.fork.ok === false && !state.fork.can_start);
      btn.disabled = !hasModels || (!canUnload && !canStart);
      btn.title = !canUnload && !canStart && state.fork ? B.forkNotice(state.fork) : '';
      btn.classList.toggle('danger', canUnload);
      btn.classList.toggle('primary', !canUnload);
      btn.innerHTML = !hasModels ? B.esc(B.t('Установить модель'))
        : canUnload ? '<svg class="ic"><use href="#i-stop"/></svg>' + B.esc(B.t('Выгрузить модель'))
        : !state.running ? '<svg class="ic"><use href="#i-play"/></svg>' + B.esc(B.t('Запустить модель'))
        : dirty ? '<svg class="ic"><use href="#i-restart"/></svg>' + B.esc(B.t('Применить и перезапустить'))
        : '<svg class="ic"><use href="#i-restart"/></svg>' + B.esc(B.t('Перезапустить'));
    }
    const smallUnload = $('#q-unload');
    smallUnload.hidden = launch.busy || !(state.running && state.loadedFile && dirty);
    $('#open-basalt').disabled = !state.running || state.loading;

    const side = $('#side-model');
    const loadedPack = getPack(state.running ? state.loadedFile : null);
    side.textContent = state.running && loadedPack
      ? loadedPack.familyRu + ' · ' + ctxLabel(state.saved.ctx)
      : state.loading ? B.t('Загрузка…') : B.t('модель выгружена');
    const top = $('#top-state');
    top.className = 'top-state';
    top.innerHTML = '<i class="dot ' + (state.running ? 'ok' : state.loading ? 'warn' : 'muted') + '"></i><span>' +
      B.esc(state.running ? B.t('Сервер работает') : state.loading ? B.t('Загрузка модели') : B.t('Сервер остановлен')) + '</span>';

    if (B.map && B.map.sync) B.map.sync();
  }
  launch.sync = syncFields;

  /* ---------- Сводки: библиотека, загрузки, состояние ---------- */
  function updateSummary() {
    const installedBytes = state.installed.reduce((s, x) => s + (x.size || 0), 0);
    const n = state.installed.length;
    const txt = B.plural(n, 'модель', 'модели', 'моделей');
    $('#stat-installed').textContent = fmtInt(n) + ' ' + txt;
    $('#stat-installed-size').textContent = '≈ ' + fmtGB(installedBytes, 1);
    $('#tab-installed-count').textContent = String(n);
    $('#nav-models-badge').textContent = String(n);
    $('#inst-count').textContent = String(n);
    const free = state.diskFreeGB;
    $('#storage-summary').textContent = fmtInt(n) + ' ' + txt + ' · ' + fmtGB(installedBytes, 1) +
      (free ? ' · ' + B.t('свободно {0} ГБ', free) : '') + ' · ' + state.modelsDir;
    const dlActive = state.downloads.filter(d => d.status === 'running' || d.status === 'paused');
    $('#dl-title').textContent = dlActive.length === 1 ? B.t('Скачивание модели') : B.t('Скачивание моделей');
    const speed = dlActive.filter(d => d.status === 'running').reduce((s, d) => s + d.speed, 0);
    $('#dl-total-speed').textContent = speed ? fmtMBps(speed) : B.t('пауза');
    /* Кнопка «свободно на диске» в шапке раздела «Модели» и память машины:
       их берём из снимка, иначе карточка вечно показывает чужой компьютер. */
    const chipFree = $('#stat-free');
    if (chipFree) {
      /* Место на диске — десятичные гигабайты, как их показывает файловая
         система, поэтому единица берётся из ключа с числом. */
      chipFree.textContent = B.t('{0} ГБ', free);
      const disk = (state.hw || {}).disk || {};
      $('#stat-free-sub').textContent = disk.mount ? disk.mount : B.t('папка моделей');
    }
    const g = (state.hw || {}).gpu || {}, r = (state.hw || {}).ram || {};
    const vramGB = Math.round(B.gib(g.mem_total || 0)), ramTotGB = Math.round(B.gib(r.total || 0));
    const chipMem = $('#stat-mem');
    if (chipMem) {
      chipMem.textContent = vramGB || ramTotGB ? vramGB + ' + ' + ramTotGB + ' ' + B.t('ГБ') : B.t('память машины неизвестна');
      $('#stat-mem-sub').textContent = g.name ? B.shortGpu(g.name) : '';
    }
    const pill = $('#hw-gpu-pill');
    if (pill) {
      // имя усекаем (NVIDIA GeForce → RTX), объём в двоичных ГБ, и следом CC:
      // по этим двум числам подбирается форк движка
      const fork = state.fork || {};
      pill.innerHTML = '<svg class="ic"><use href="#i-gpu"/></svg> ' +
        B.esc([g.name ? B.shortGpu(g.name) : '', vramGB ? vramGB + ' ' + B.t('ГБ') : '',
          fork.cc ? 'sm_' + String(fork.cc).replace('.', '') : '']
          .filter(Boolean).join(' · ') || B.t('видеокарта не определена'));
    }
  }
  launch.updateSummary = updateSummary;

  /* ---------- графики ---------- */
  function sparkPath(key, height) {
    const arr = launch.history[key] || [];
    if (arr.length < 2) return { line: '', area: '' };
    const min = Math.min.apply(null, arr), max = Math.max.apply(null, arr);
    const range = Math.max(0.0001, max - min);
    const pts = arr.map((v, i) => {
      const x = i / (arr.length - 1) * 120;
      const y = height - 3 - ((v - min) / range) * (height - 7);
      return x.toFixed(1) + ',' + y.toFixed(1);
    });
    return { line: pts.join(' '), area: 'M0,' + height + ' L' + pts.join(' L') + ' L120,' + height + ' Z' };
  }
  function drawSpark(key) {
    const line = $('[data-line="' + key + '"]') || $('[data-spark="' + key + '"]');
    if (!line) return;
    const height = Number(line.ownerSVGElement && line.ownerSVGElement.getAttribute('viewBox').split(' ')[3]) || 34;
    const p = sparkPath(key, height);
    line.setAttribute('points', p.line);
    const area = line.parentNode && line.parentNode.querySelector('[data-area="' + key + '"]');
    if (area) area.setAttribute('d', p.area);
  }
  function setHistory(key, arr) {
    launch.history[key] = arr.slice(-60);
    drawSpark(key);
  }
  function push(key, value) {
    const arr = launch.history[key];
    arr.push(value);
    if (arr.length > 60) arr.shift();
    drawSpark(key);
  }

  /* Насколько текущая скорость отличается от той, что была полминуты назад.
     Считаем по истории движка: две половины последнего окна по 30 секунд.
     Истории нет (или генерации нет) — плашки нет: выдумывать «прирост»
     нечего. */
  function setDelta(id, hist, running) {
    const el = $('#' + id);
    if (!el) return;
    const a = (Array.isArray(hist) ? hist : []).filter(x => x > 0);
    const half = Math.max(3, Math.floor(a.length / 2));
    const prev = a.slice(0, a.length - half), last = a.slice(a.length - half);
    const avg = arr => arr.reduce((s, x) => s + x, 0) / (arr.length || 1);
    const before = avg(prev), nowV = avg(last);
    const show = running && a.length >= 6 && before > 1;
    el.hidden = !show;
    if (!show) return;
    const pct = Math.round((nowV - before) / before * 100);
    if (pct === 0) { el.hidden = true; return; }
    el.textContent = (pct > 0 ? '+' : '−') + Math.abs(pct) + '%';
    el.classList.toggle('metric-up', pct > 0);
    el.classList.toggle('metric-down', pct < 0);
  }

  /* ---------- Значения на графиках по наведению ----------
     Курсор ищет ближайшую точку истории и показывает её вместе с тем, сколько
     секунд назад она была. Тот же расчёт высоты, что и у sparkPath, поэтому
     точка ложится ровно на линию графика. */
  function sparkPoint(key, xFrac) {
    const arr = launch.history[key] || [];
    if (arr.length < 2) return null;
    const idx = clamp(Math.round(xFrac * (arr.length - 1)), 0, arr.length - 1);
    const min = Math.min.apply(null, arr), max = Math.max.apply(null, arr);
    const range = Math.max(0.0001, max - min);
    const line = $('[data-line="' + key + '"]') || $('[data-spark="' + key + '"]');
    const height = Number(line && line.ownerSVGElement && line.ownerSVGElement.getAttribute('viewBox').split(' ')[3]) || 34;
    const y = (height - 3 - ((arr[idx] - min) / range) * (height - 7)) / height;
    return { idx: idx, n: arr.length, value: arr[idx], x: idx / (arr.length - 1), y: clamp(y, 0, 1) };
  }
  /* Метка времени точки на графике: форма с {0} — B.plural подставляет в неё
     счётчик, иначе на графике осталось бы просто «секунд назад». */
  function agoText(secs) {
    return secs <= 0 ? B.t('только что')
      : B.plural(secs, '{0} секунду назад', '{0} секунды назад', '{0} секунд назад');
  }
  /* Подпись и единица графика приходят из разметки русскими ключами
     (data-label / data-unit): переводим при чтении, иначе в чужом языке
     осталась бы кириллица. */
  function sparkLabel(wrap) {
    return wrap.dataset.label ? B.t(wrap.dataset.label) : B.t('График');
  }

  function showSpark(wrap, xFrac) {
    const pt = sparkPoint(wrap.dataset.chart, xFrac);
    if (!pt) return;
    const digits = Number(wrap.dataset.digits || 0);
    const label = sparkLabel(wrap);
    const value = (digits ? pt.value.toFixed(digits) : fmtInt(Math.round(pt.value))) +
      ' ' + (wrap.dataset.unit ? B.t(wrap.dataset.unit) : '');
    const left = (pt.x * 100).toFixed(2) + '%';
    wrap.dataset.idx = String(pt.idx);
    wrap.classList.add('is-hot');
    const cursor = $('.spark-cursor', wrap), dot = $('.spark-dot', wrap), tip = $('.spark-tip', wrap);
    if (cursor) { cursor.hidden = false; cursor.style.left = left; }
    if (dot) { dot.hidden = false; dot.style.left = left; dot.style.top = (pt.y * 100).toFixed(2) + '%'; }
    if (tip) {
      tip.hidden = false;
      tip.innerHTML = '<b>' + B.esc(value) + '</b><span>' + B.esc(agoText(pt.n - 1 - pt.idx)) + '</span>';
      tip.style.left = left;
      tip.classList.toggle('tip-right', pt.x < 0.2);
      tip.classList.toggle('tip-left', pt.x > 0.8);
    }
    wrap.setAttribute('aria-label', label + ': ' + value + ', ' + agoText(pt.n - 1 - pt.idx));
  }
  function hideSpark(wrap) {
    wrap.classList.remove('is-hot');
    $$('.spark-cursor, .spark-dot, .spark-tip', wrap).forEach(el => { el.hidden = true; });
  }
  function bindSparks() {
    $$('[data-chart]').forEach(wrap => {
      wrap.setAttribute('tabindex', '0');
      wrap.setAttribute('role', 'img');
      wrap.setAttribute('aria-label', sparkLabel(wrap) + ' — ' + B.t('значение по наведению, стрелки листают точки'));
      wrap.addEventListener('pointermove', e => {
        const r = wrap.getBoundingClientRect();
        if (r.width < 4) return;
        showSpark(wrap, clamp((e.clientX - r.left) / r.width, 0, 1));
      });
      wrap.addEventListener('pointerleave', () => hideSpark(wrap));
      wrap.addEventListener('blur', () => hideSpark(wrap));
      wrap.addEventListener('keydown', e => {
        if (e.key === 'Escape') { hideSpark(wrap); return; }
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
        e.preventDefault();
        const n = (launch.history[wrap.dataset.chart] || []).length;
        if (n < 2) return;
        const cur = wrap.dataset.idx == null ? n - 1 : Number(wrap.dataset.idx);
        showSpark(wrap, clamp(cur + (e.key === 'ArrowRight' ? 1 : -1), 0, n - 1) / (n - 1));
      });
    });
  }

  /* ---------- Один снимок → экран ----------
     Вызывается ядром после каждого снимка (1 Гц): отдельного таймера нет,
     и экран всегда показывает ровно то, что сказала панель. */
  function tick() {
    const st = state.stats || {};
    const hw = state.hw || {};
    const running = state.running && !state.loading;
    const pack = getPack(state.running ? state.loadedFile : state.current.model);
    /* Целый срез метрик: там слоты запросов, KV-кэш, температура и история
       GPU/диска. Просроченный срез (панель молчит) не используем вовсе. */
    const met = B.metricsFresh(6) ? state.metrics : null;
    const live = (met && met.live) || {};
    const ehw = (met && met.hardware) || {};
    const gpuMet = (ehw.gpus || [])[0] || {};

    /* Генерация, чтение промпта, GPU и диск: историю на 60 последних секунд
       даёт движок, поэтому график не «разгоняется» после перезагрузки
       страницы. Процессора в метриках нет — его копит интерфейс. */
    if (Array.isArray(st.history_tok_s)) setHistory('decode', st.history_tok_s);
    if (Array.isArray(st.history_prefill)) setHistory('prefill', st.history_prefill);
    const gpuHist = (met && met.history && (met.history.gpus || [])[0]) || null;
    const histGpu = gpuHist && Array.isArray(gpuHist.util) ? gpuHist.util : null;
    const histDisk = Array.isArray(ehw.disk_hist) ? ehw.disk_hist : null;
    const decode = running ? (st.tok_s || 0) : 0;
    const prefill = running ? (st.prefill_tok_s || 0) : 0;
    $('#mv-engen').textContent = fmtInt(decode);
    $('#mv-engread').textContent = fmtInt(prefill);
    launch.best.decode = Math.max(launch.best.decode, Math.round(decode));
    launch.best.prefill = Math.max(launch.best.prefill, Math.round(prefill));
    $('#foot-decode').textContent = B.t('лучший за сессию — {0} ток/с', fmtInt(launch.best.decode));
    $('#foot-prefill').textContent = B.t('лучший за сессию — {0} ток/с', fmtInt(launch.best.prefill));
    setDelta('delta-decode', st.history_tok_s, running);
    setDelta('delta-prefill', st.history_prefill, running);

    /* Эксперты. Значение — гигабайты (это ёмкость, а не нагрузка), подписью
       идут экспертные слоты: сколько живёт в VRAM и сколько обслуживается вне
       неё — из ОЗУ и с диска. Полосы дополняют друг друга до ста процентов. */
    const slotsTotal = st.expert_total || 0;
    const slots = st.expert_slots, outside = slots != null && slotsTotal ? Math.max(0, slotsTotal - slots) : null;
    const cachePct = slots != null && slotsTotal ? Math.round((slots / slotsTotal) * 100) : 0;
    const vramHas = st.expert_cache_gib != null, ramHas = st.ram_experts_gib != null;
    $('#mv-eexpv').textContent = vramHas ? st.expert_cache_gib + ' ' + B.t('ГБ') : '—';
    $('#unit-expv').textContent = B.t('в видеопамяти');
    $('#exp-vram-tag').textContent = cachePct + '%';
    $('#ebar-expv').style.width = cachePct + '%';
    $('#mc-eexpv').textContent = slots != null && slotsTotal
      ? B.t('экспертных слотов: {0} из {1}', fmtInt(slots), fmtInt(slotsTotal)) : '—';
    $('#mv-eexpr').textContent = ramHas ? st.ram_experts_gib + ' ' + B.t('ГБ') : '—';
    $('#unit-expr').textContent = B.t('вне видеопамяти');
    const outsidePct = outside == null ? 0 : 100 - cachePct;
    $('#exp-ram-tag').textContent = outsidePct + '%';
    $('#ebar-expr').style.width = outsidePct + '%';
    $('#mc-eexpr').textContent = outside != null && ramHas
      ? B.t('слотов вне VRAM: {0} из {1}', fmtInt(outside), fmtInt(slotsTotal))
      : ramHas ? B.t('эксперты вне видеопамяти') : B.t('все эксперты в VRAM');
    /* Четыре плитки: активные запросы, эксперты вне кэша, KV-кэш и фаза
       движка. Всё — из срезов live/expert; ни одной оценки «на глаз». */
    const slotsLive = live.slots || {}, kvLive = live.kv || {};
    $('#mv-active').textContent = slotsLive.total
      ? fmtInt(slotsLive.active || 0) + (slotsLive.queue_depth ? ' + ' + fmtInt(slotsLive.queue_depth) : '')
      : '—';
    $('#mv-ssd').textContent = outside == null ? '—' : fmtInt(outside);
    $('#mv-kv').textContent = kvLive.capacity_tokens
      ? B.fmtK(kvLive.used_tokens || 0) + ' / ' + B.fmtK(kvLive.capacity_tokens)
      : '—';
    $('#mv-phase').textContent = st.state ? (st.phase ? st.state + ' · ' + st.phase : st.state)
      : running ? B.t('простой') : B.t('модель выгружена');
    $('#queue-note-text').textContent = running
      ? (outside ? B.t('{0} экспертов читаются с SSD — генерация может быть медленнее', fmtInt(outside))
        : B.t('все эксперты в памяти — декодирование идёт с полной скоростью'))
      : B.t('модель не запущена — экспертные слоты свободны');

    /* Загрузка железа: процессор, память, видеокарта, диск. */
    const cpuPct = (hw.cpu || {}).pct != null ? hw.cpu.pct : 0;
    const ramTotal = (hw.ram || {}).total || 0, ramFree = (hw.ram || {}).free || 0;
    const ramTotalGB = B.gib(ramTotal), ramUsedGB = B.gib(ramTotal - ramFree);
    const gpu = hw.gpu || {};
    const gpuUtil = gpu.util != null ? gpu.util : 0;
    const vramTotalGB = B.gib(gpu.mem_total || 0), vramUsedGB = B.gib(gpu.mem_used || 0);
    const disk = hw.disk || {};
    const diskMBps = (disk.read_mb || 0) + (disk.write_mb || 0);
    push('cpu', cpuPct);
    if (histGpu) setHistory('gpu', histGpu); else push('gpu', gpuUtil);
    if (histDisk) setHistory('disk', histDisk); else push('disk', diskMBps);

    $('#hw-cpu').textContent = Math.round(cpuPct);
    $('#hw-cpu-detail').textContent = (hw.cpu || {}).cores ? B.t('{0} ядер', (hw.cpu || {}).cores) : '';
    $('#hw-cpu-model').textContent = (hw.cpu || {}).model || '';
    $('#hw-ram').textContent = ramUsedGB.toFixed(1);
    $('#hw-ram-total').textContent = B.t('из {0} ГБ', Math.round(ramTotalGB));
    const ramPct = ramTotalGB ? Math.round(ramUsedGB / ramTotalGB * 100) : 0;
    $('#hw-ram-detail').textContent = B.t('занято {0} %', ramPct);
    $('#hw-ram-bar').style.width = ramPct + '%';
    const ramParts = ehw.ram_parts || {};
    $('#hw-ram-sub').textContent = ramUsedGB.toFixed(1) + ' ' + B.t('ГБ занято') + ' · ' + (ramTotalGB - ramUsedGB).toFixed(1) + ' ' + B.t('ГБ свободно') +
      (ramParts.experts != null ? ' · ' + B.t('из них эксперты {0}', B.fmtGiB(ramParts.experts)) : '');
    // температура и потребление знает только движок (он держит NVML открытым);
    // без его среза честно показываем одну загрузку, ничего не придумывая
    $('#hw-gpu').textContent = Math.round(gpu.util != null ? gpu.util : (gpuMet.util || 0));
    $('#hw-gpu-detail').textContent = gpu.name ? B.shortGpu(gpu.name) : '';
    $('#hw-gpu-sub').textContent = [
      B.t('загрузка GPU'),
      gpuMet.power != null ? Math.round(gpuMet.power) + ' / ' + Math.round(gpuMet.power_limit || 0) + ' ' + B.t('Вт') : '',
      gpuMet.temp != null ? gpuMet.temp + ' °C' : '',
    ].filter(Boolean).join(' · ') + (gpuMet.throttle ? ' · ' + B.t('троттлинг: {0}', gpuMet.throttle) : '');
    $('#hw-vram').textContent = vramUsedGB.toFixed(1);
    $('#hw-vram-total').textContent = B.t('из {0} ГБ', Math.round(vramTotalGB));
    const vramPct = vramTotalGB ? Math.round((vramUsedGB / vramTotalGB) * 100) : 0;
    $('#hw-vram-bar').style.width = vramPct + '%';
    /* Разделённая видеопамять: движок знает, сколько в ней весов, экспертов
       и KV-кэша — это и есть ответ на вопрос «что заняло память». */
    const parts = gpuMet.vram_parts || {};
    $('#hw-vram-sub').textContent = vramUsedGB.toFixed(1) + ' ' + B.t('ГБ занято') + ' · ' + (vramTotalGB - vramUsedGB).toFixed(1) + ' ' + B.t('ГБ свободно') +
      (parts.experts != null
        ? ' · ' + B.t('веса {w} · эксперты {e} · KV-кэш {k}', {
          w: B.fmtGiB(parts.other || 0), e: B.fmtGiB(parts.experts), k: B.fmtGiB(parts.kv || 0)
        }) : '');
    $('#hw-disk').textContent = diskMBps >= 100 ? fmtInt(diskMBps) : diskMBps.toFixed(1);
    $('#hw-disk-detail').textContent = disk.mount ? (disk.fs ? disk.mount + ' · ' + disk.fs : disk.mount) : '';
    const dlSpeed = state.downloads.reduce((s, d) => s + (d.status === 'running' ? d.speed : 0), 0);
    $('#hw-disk-sub').textContent = dlSpeed ? B.t('качивание модели · {0}', fmtMBps(dlSpeed))
      : running ? B.t('чтение экспертов с SSD') : B.t('ожидание');

    $('#side-server').innerHTML = '<i class="dot ' + (state.running ? 'ok' : state.loading ? 'warn' : 'muted') + '"></i>' +
      B.esc(state.running ? B.t('работает') : state.loading ? B.t('загрузка') : B.t('остановлен'));
    $('#side-speed').textContent = running
      ? fmtInt(decode) + ' ' + B.t('ток/с') + ' · ' + B.plural(st.requests || 0, '{0} запрос', '{0} запроса', '{0} запросов')
      : B.t('нет активной модели');

    if (B.models && B.models.sync) B.models.sync();
    if (B.logs && B.logs.sync) B.logs.sync();
  }
  launch.tick = tick;

  /* ---------- Действия ---------- */
  /* Запуск с набором параметров. Отдельно от applyParams: мастер приносит
     свои значения, и их нельзя прогонять через контролы пульта — те при
     синхронизации выбрали бы контекст по своему вкусу (см. fillCtxSelect). */
  function postLaunch(p) {
    if (launch.busy || state.loading) return Promise.resolve();
    launch.busy = true;
    const started = state.server.running;
    B.toast(started ? B.t('Применяем параметры') : B.t('Запускаем модель'),
      (getPack(p.file) || { human: '' }).human + ' · ' + ctxLabel(p.max_context), 'info');
    // параметры пишем в конфиг движка, а затем просим перечитать их модели:
    // switch — горячая перезагрузка без остановки сервера, start — с нуля
    // (quiet: причину показываем одним тостом ниже, а не дважды)
    return B.act('/api/launch', p, { quiet: true })
      .then(() => B.act(started ? '/api/switch' : '/api/start', started ? p : {}, { quiet: true }))
      .then(r => { B.toast(B.t('Готово'), (r && r.message) || '', 'ok'); })
      .catch(e => {
        /* причину говорит панель (движок ответил отказом) — её и показываем;
           интерфейс ничего не додумываем и не срываем в неиспользуемый reject:
           иначе .then ниже не доходит до сброса busy, и все последующие клики
           «Выбрать» падали с «undefined is not an object» (баг 2.0, тост
           «Ошибка интерфейса» после «порт занят») */
        const msg = (e && e.message) || B.t('панель не ответила');
        B.toast(started ? B.t('Параметры не применены') : B.t('Запуск не получился'), msg, 'err');
      })
      .then(() => { launch.busy = false; syncFields(); });
  }
  launch.post = postLaunch;

  function applyParams() {
    if (!state.installed.length) {
      B.toast(B.t('Нет установленных моделей'), B.t('Сначала скачайте модель во вкладке «Модели».'), 'warn');
      B.setView('models');
      return Promise.reject(new Error(B.t('Нет установленных моделей')));
    }
    if (launch.busy || state.loading) return Promise.resolve();  // всегда Promise: вызовы вида apply().catch(...) не падают
    syncFields();
    return postLaunch(launchParams());
  }
  launch.apply = applyParams;

  function unload() {
    if (!state.running || state.loading || launch.busy) return;
    launch.busy = true;
    syncFields();
    // модель уходит из памяти первой, затем останавливается сервер движка
    B.act('/api/unload').catch(() => null)
      .then(() => B.act('/api/stop'))
      .then(r => { B.toast(B.t('Модель выгружена'), (r && r.message) || B.t('Память освобождена.'), 'info'); })
      .catch(() => null)
      .then(() => { launch.busy = false; syncFields(); });
  }
  launch.unload = unload;

  /* Спрос перед выгрузкой — один на обе кнопки (большая в режиме выгрузки и
     маленькая при изменённых параметрах). */
  function askUnload() {
    B.openModal({
      eyebrow: B.t('Сервер'), title: B.t('Выгрузить модель?'),
      body: '<p>' + B.esc(B.t('Модель будет остановлена, VRAM и ОЗУ освободятся. Файл модели и параметры запуска останутся на месте.')) + '</p>' +
        '<div class="plan-list"><div><span>' + B.esc(B.t('Файл модели')) + '</span><b>' + B.esc(B.t('останется')) + '</b></div>' +
        '<div><span>' + B.esc(B.t('Текущие параметры')) + '</span><b>' + B.esc(B.t('сохранятся')) + '</b></div>' +
        '<div><span>' + B.esc(B.t('Активные запросы')) + '</span><b>' + B.esc(B.t('будут прерваны')) + '</b></div></div>',
      actions: [{ label: B.t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        { label: B.t('Выгрузить'), className: 'danger', icon: 'i-stop', onClick: () => { B.closeModal(); unload(); } }]
    });
  }

  function openInterface() {
    if (launch.busy) return;
    launch.busy = true;
    B.act('/api/open-interface')
      .then(r => B.toast(B.t('Интерфейс Basalt'), (r && r.message) || '', 'info'))
      .catch(() => null)
      .then(() => { launch.busy = false; });
  }

  /* ---------- Инициализация ---------- */
  /* Контрол тронули: с этой секунды пульт показывает выбор пользователя, и
     снимок больше не должен его перезаписывать. */
  function edited() { state.touched.launch = true; }

  B.initLaunch = function () {
    bindSparks();
    $('#q-model').addEventListener('change', e => { edited(); state.current.model = e.target.value; syncFields(); });
    $('#q-ctx').addEventListener('change', e => {
      edited();
      state.current.ctx = Number(e.target.value) || 0;
      ctxByModel.set(state.current.model, state.current.ctx);
      syncFields();
    });
    $('#vram-seg').addEventListener('click', e => {
      const b = e.target.closest('[data-v]');
      if (b) { edited(); state.current.vram = b.dataset.v; syncFields(); }
    });
    $('#kv-seg').addEventListener('click', e => {
      const b = e.target.closest('[data-k]');
      if (b) { edited(); state.current.kv = b.dataset.k; syncFields(); }
    });
    $('#q-vision').addEventListener('click', () => { edited(); state.current.vision = !state.current.vision; syncFields(); });
    $('#q-btn').addEventListener('click', () => {
      /* Та же честность, что и в подписи: если на большой кнопке написано
         «Выгрузить модель» — она выгружает, а не перезапускает. */
      if (state.running && state.loadedFile && !isDirty() && state.installed.length) { askUnload(); return; }
      applyParams();
    });
    $('#q-unload').addEventListener('click', askUnload);
    $('#open-basalt').addEventListener('click', openInterface);

    // раз в минуту снимаем «загрузку» с висящего запроса, если панель молчит
    setInterval(() => { if (launch.busy) { launch.busy = false; syncFields(); } }, 60000);
    syncFields();
    updateSummary();
  };

  /* Пульт перерисовывается на каждый снимок и при каждом нажатии — отсюда
     зовут и то, и другое. */
  B.onShown(() => { syncFields(); updateSummary(); tick(); });
})();
