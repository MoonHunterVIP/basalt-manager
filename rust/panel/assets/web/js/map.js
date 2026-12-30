/* ==========================================================================
   Карта экспертов и весов.

   Единственный источник — срез `experts_map` из метрик движка (панель отдаёт
   его через `GET /api/metrics`). Что в нём лежит, описано в документации
   движка (`docs/running.md`):

     * `total`     — сколько у модели экспертов всего;
     * `tier[i]`   — где живёт i-я сота: 0 VRAM, 1 соседняя карта или PCIe,
                     2 ОЗУ, 3 файл на диске;
     * `routed[i]` — сколько обращений делает к ней декод в секунду (ноль,
                     когда генерации нет);
     * `recent[i]` — те же обращения, затухающие со временем.

   Отсюда и весь рисунок: цвет соты — её «дом», яркость — как часто к ней
   обращаются, вспышка — обращение за последнюю секунду. Для плотной модели
   движок присылает тем же срезом веса (`kind: "weights"`), поэтому рисунок не
   меняется: слои весов читаются памятью так же, как эксперты.

   Ничего не дорисовываем «для живости»: нет метрик — карта гаснет и говорит об
   этом прямым текстом.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state } = B;

  const R = 10.5, DX = Math.sqrt(3) * R, DY = 1.5 * R, PAD = 8;
  const TIER_FILL = ['t0', 't1', 't2', 't3'];
  /* Ярус памяти для подписи соты. Функция с t(), а не карта-константа: модуль
     поднимается раньше словаря, и подпись должна попасть в сверку перевода.
     VRAM и SSD не переводим — так их пишут на всех языках. */
  function tierName(i) {
    return ['VRAM', B.t('PCIe / соседняя карта'), B.t('ОЗУ'), 'SSD'][i] || '';
  }
  const SPARK_COLOR = ['80,220,170', '120,180,255', '255,200,110', '255,140,120'];
  const REDUCED = window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)').matches;

  const map = B.map = {
    cells: [], polys: [], cols: 0, raf: null,
    prevRouted: null, hover: -1, selected: -1, sparks: [],
    view: { w: 0, h: 0, dpr: 1, scale: 1, offX: 0, offY: 0 },
  };

  /* ---------- сетка ----------
     Сетку держим квадратной: столько же, сколько рисует веб-интерфейс движка
     (его плитка — ceil(√n)² сот). Растянутая в широкую плитку та же сотня
     рядов заканчивается полупустой строкой — это выглядит недоделанно,
     а квадрат заполнен целиком. Рисунок вписывается в плитку целиком. */
  function columns(n) {
    return Math.max(1, Math.round(Math.sqrt(n || 1)));
  }

  function hexPoints(cx, cy, r) {
    const p = [];
    for (let k = 0; k < 6; k++) {
      const a = Math.PI / 180 * (60 * k - 30);
      p.push((cx + r * Math.cos(a)).toFixed(1) + ',' + (cy + r * Math.sin(a)).toFixed(1));
    }
    return p.join(' ');
  }

  function build(n) {
    const cols = columns(n), rows = Math.ceil(n / cols);
    map.cols = cols;
    map.cells = [];
    for (let i = 0; i < n; i++) {
      const col = i % cols, row = Math.floor(i / cols), shift = (row % 2) ? DX / 2 : 0;
      map.cells.push({ i: i, x: PAD + R + col * DX + shift, y: PAD + R + row * DY });
    }
    const w = PAD * 2 + cols * DX + DX / 2, h = PAD * 2 + (rows - 1) * DY + 2 * R;
    const NS = 'http://www.w3.org/2000/svg';
    map.svg.setAttribute('viewBox', '0 0 ' + w.toFixed(1) + ' ' + h.toFixed(1));
    const g = document.createElementNS(NS, 'g');
    map.polys = map.cells.map(c => {
      const p = document.createElementNS(NS, 'polygon');
      p.setAttribute('points', hexPoints(c.x, c.y, R - 0.72));
      p.setAttribute('class', 'flat');
      p.dataset.i = String(c.i);
      g.appendChild(p);
      return p;
    });
    map.svg.innerHTML = '';
    map.svg.appendChild(g);
    map.selected = -1; map.hover = -1; map.prevRouted = null; map.sparks = [];
    resize();
  }

  function resize() {
    if (!map.wrap || !map.canvas) return;
    const r = map.wrap.getBoundingClientRect();
    const w = Math.max(1, Math.round(r.width)), h = Math.max(1, Math.round(r.height));
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const vb = (map.svg.getAttribute('viewBox') || '0 0 1 1').split(' ');
    const vbW = Number(vb[2]) || 1, vbH = Number(vb[3]) || 1;
    const scale = Math.min(w / vbW, h / vbH);
    map.view = { w: w, h: h, dpr: dpr, scale: scale, offX: (w - vbW * scale) / 2, offY: (h - vbH * scale) / 2 };
    map.canvas.width = Math.round(w * dpr);
    map.canvas.height = Math.round(h * dpr);
  }

  function cellScreen(i) {
    const c = map.cells[i];
    if (!c) return null;
    return [map.view.offX + c.x * map.view.scale, map.view.offY + c.y * map.view.scale];
  }

  /* ---------- данные ---------- */
  function expertsMap() {
    const m = state.metrics && state.metrics.experts_map;
    if (!m || !Array.isArray(m.tier) || !m.tier.length) return null;
    // панель молчит (закрыта или перезапускается) — свежие ли это числа?
    if (!B.metricsFresh(6)) return null;
    return m;
  }
  map.data = expertsMap;

  /* ---------- соты → экран ---------- */
  function paint() {
    const m = expertsMap();
    if (!m) { idleOn(); return; }
    $('#map-idle').hidden = true;
    if (map.cells.length !== m.tier.length || map.cols !== columns(m.tier.length)) build(m.tier.length);

    /* Цвет соты — её «дом» (ярус памяти), как в веб-интерфейсе движка: соты
       сразу яркие, а не полупрозрачные заготовки. Поверх цвета — яркость по
       затухающим обращениям, нормированным по медиане, а не по максимуму:
       одна «разогретая» сота не должна обесцвечивать остальные пять сотен. */
    const sorted = m.recent.slice().sort((a, b) => a - b);
    const med = sorted[sorted.length >> 1] || 1;
    for (let i = 0; i < map.polys.length; i++) {
      const poly = map.polys[i];
      poly.setAttribute('class', TIER_FILL[m.tier[i]] || 'flat');
      const v = m.recent[i] || 0;
      poly.style.fillOpacity = (0.62 + 0.38 * (1 - Math.exp(-v / med / 5))).toFixed(2);
    }
    markSelection();
    setStats(m);
  }

  function idleOn() {
    map.polys.forEach(p => { p.setAttribute('class', 'flat'); p.style.removeProperty('fill-opacity'); });
    const idle = $('#map-idle');
    // причину говорит панель: движок вообще закрыт или просто нет модели
    const down = !state.running && !state.loading;
    $('#map-idle-title').textContent = !state.panelOk ? B.t('Панель не отвечает')
      : down ? B.t('Модель выгружена') : B.t('Метрик движка пока нет');
    $('#map-idle-text').textContent = !state.panelOk
      ? B.t('Менеджер закрыт или перезапускается — как только он вернётся, карта восстановится сама.')
      : down ? B.t('Запустите модель — и карта оживёт: будет видно, как маршрутизация перескакивает между экспертами.')
        : B.t('Модель грузится: как только движок начнёт отвечать, здесь появятся настоящие обращения.');
    idle.hidden = false;
    setStats(null);
    clearCanvas();
  }

  /* ---------- вспышки обращений ----------
     Полоса «обращений за последнюю секунду» — это разница двух срезов: если
     к соте стали обращаться чаще, по ней пробегает вспышка. Между снимками
     метрик яркость гаснет так же, как затухает `recent` в движке. */
  function feed(m) {
    if (!m || REDUCED || state.mapPaused) { map.prevRouted = null; return; }
    const now = m.routed || [], prev = map.prevRouted;
    if (prev && prev.length === now.length) {
      // максимум вспышек на срез: иначе на полной загрузке экран превращается в кашу
      let budget = 26;
      for (let i = 0; i < now.length && budget > 0; i++) {
        const up = now[i] - (prev[i] || 0);
        if (up > 0.5) { map.sparks.push({ i: i, born: performance.now(), power: Math.min(1, up / 40) }); budget--; }
      }
      if (map.sparks.length > 120) map.sparks = map.sparks.slice(-120);
    }
    map.prevRouted = now.slice();
  }

  function clearCanvas() {
    const ctx = map.canvas && map.canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, map.canvas.width, map.canvas.height);
  }

  function draw(ts) {
    const ctx = map.canvas && map.canvas.getContext('2d');
    if (!ctx) return;
    const v = map.view;
    ctx.setTransform(v.dpr, 0, 0, v.dpr, 0, 0);
    ctx.clearRect(0, 0, v.w, v.h);
    map.sparks = map.sparks.filter(s => ts - s.born < 1400);
    const m = state.metrics && state.metrics.experts_map;
    map.sparks.forEach(s => {
      const p = cellScreen(s.i);
      if (!p) return;
      const age = (ts - s.born) / 1400;
      const alpha = (1 - age) * (0.25 + 0.5 * s.power);
      const rr = (R - 2) * v.scale * (1 + age * 0.8);
      const color = SPARK_COLOR[(m && m.tier[s.i]) || 0] || SPARK_COLOR[0];
      const grad = ctx.createRadialGradient(p[0], p[1], 0, p[0], p[1], rr);
      grad.addColorStop(0, 'rgba(' + color + ',' + alpha.toFixed(3) + ')');
      grad.addColorStop(1, 'rgba(0,0,0,0)');
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(p[0], p[1], rr, 0, Math.PI * 2);
      ctx.fill();
    });
  }

  function frame(ts) {
    map.raf = requestAnimationFrame(frame);
    if (document.hidden || state.mapPaused || state.view !== 'main') return;
    draw(ts);
  }

  /* ---------- подписи, легенда, доступность ---------- */
  function setStats(m) {
    const weights = !!m && m.kind === 'weights';
    const per = m ? Math.max(1, Math.round(m.total / m.tier.length)) : 0;
    $('#map-title').textContent = weights ? B.t('Карта весов') : B.t('Карта экспертов');
    $('#map-meta').textContent = m
      ? B.t('{cells} сот · {total} {what}', {
        cells: B.fmtInt(m.tier.length), total: B.fmtInt(m.total),
        what: weights ? B.t('слоёв весов') : B.t('экспертов'),
      })
      : B.t('нет данных движка');
    $('#map-sub').textContent = m
      ? (weights
        ? B.t('Каждая сота — часть весов модели. Цвет показывает, где они читаются, а огонь — как активно идёт по ним генерация.')
        : B.t('Каждая сота — {per} экспертов. Цвет показывает, где живёт эксперт, а огонь — как часто нейросеть обращается к нему прямо сейчас.', { per: B.fmtInt(per) }))
      : B.t('Метрики движка недоступны — как только модель начнёт отвечать, карта оживёт.');

    const total = m ? m.tier.length : 0;
    const counts = [0, 0, 0, 0];
    if (m) m.tier.forEach(x => { if (counts[x] != null) counts[x]++; });
    $$('#map-legend .leg-item[data-tier]').forEach(el => {
      const tier = Number(el.dataset.tier), b = $('b', el);
      if (b) b.textContent = total ? (counts[tier] / total * 100).toFixed(1) + '%' : '—';
      el.classList.toggle('is-off', total > 0 && counts[tier] === 0);
    });

    const share = $('#map-request');
    /* Полоса под картой: куда прямо сейчас уходят обращения. Пока идёт
       генерация, считаем их по числу обращений на соту (routed) — это трафик
       декода. На простое обращений нет, и полоса показывает, где соты живут. */
    const routed = (m && m.routed) || [];
    const busy = routed.some(x => x > 0);
    const flow = [0, 0, 0, 0];
    let flowTotal = 0;
    if (busy) {
      for (let i = 0; i < routed.length; i++) {
        const tier = m.tier[i];
        if (flow[tier] != null) { flow[tier] += routed[i] || 0; flowTotal += routed[i] || 0; }
      }
    }
    const use = busy && flowTotal > 0;
    const unit = use ? flow : counts, unitTotal = use ? flowTotal : total;
    $('span', share).textContent = use
      ? (weights ? B.t('Обращения по весам') : B.t('Обращения по памяти'))
      : weights ? B.t('Веса по памяти') : B.t('Эксперты по памяти');
    $$('.split-bar i', share).forEach((el, tier) => {
      el.style.width = (unitTotal ? unit[tier] / unitTotal * 100 : 0).toFixed(1) + '%';
    });
    $('b', share).textContent = unitTotal
      ? (unit[0] / unitTotal * 100).toFixed(1) + '% ' + (use ? B.t('идёт из VRAM') : B.t('в VRAM'))
      : B.t('данных нет');

    const pill = $('#map-live'), live = !!m && (state.running || (m.routed || []).some(x => x > 0));
    pill.classList.toggle('is-live', live && !state.mapPaused);
    $('span', pill).textContent = state.mapPaused ? B.t('пауза')
      : live ? B.t('в реальном времени') : B.t('ожидание запросов');

    setDetail(map.selected >= 0 ? map.selected : -1, m);
    $('#expert-map').setAttribute('aria-label',
      B.t('Карта: {cells} сот. Стрелки выбирают соту, сведения показываются под картой.',
        { cells: B.fmtInt(total) }));
  }

  function detailText(i, m) {
    m = m || expertsMap();
    if (!m) {
      return B.t('Метрик движка нет: запустите модель, чтобы увидеть, где живут её эксперты и как часто к ним обращаются.');
    }
    if (i < 0 || i >= m.tier.length) {
      return B.t('Наведите на соту или выберите её стрелками — покажем ярус памяти, экспертов и частоту обращений.');
    }
    const per = Math.max(1, Math.round(m.total / m.tier.length));
    const weights = m.kind === 'weights';
    const from = i * per + 1, to = Math.min(m.total, (i + 1) * per);
    const parts = [
      B.t('Сота {n} · {tier}', { n: B.fmtInt(i + 1), tier: tierName(m.tier[i]) || B.t('неизвестно') }),
      weights ? B.t('веса {a}–{b}', { a: B.fmtInt(from), b: B.fmtInt(to) })
        : B.t('эксперты {a}–{b}', { a: B.fmtInt(from), b: B.fmtInt(to) }),
      B.t('{r} обращений в секунду · затухающих {rec}',
        { r: (m.routed[i] || 0).toFixed(1), rec: B.fmtInt(m.recent[i] || 0) }),
    ];
    return parts.join(' · ');
  }

  function setDetail(i, m) {
    $('#map-detail').textContent = detailText(i, m);
  }

  /* ---------- выбор и подсказка ---------- */
  function markSelection() {
    map.polys.forEach((p, i) => {
      p.classList.toggle('sel', i === map.selected);
      p.classList.toggle('hover', i === map.hover && i !== map.selected);
    });
  }

  function showTip(i, x, y) {
    const tip = $('#map-tip');
    if (i < 0 || i >= map.cells.length) { tip.hidden = true; return; }
    const box = map.wrap.getBoundingClientRect();
    const at = cellScreen(i);
    tip.hidden = false;
    tip.textContent = detailText(i);
    const left = Math.round(Math.min(box.width - 12, Math.max(12, x == null ? at[0] : x - box.left)));
    const top = Math.round(Math.max(6, (y == null ? at[1] : y - box.top) - 44));
    tip.style.left = left + 'px';
    tip.style.top = top + 'px';
  }

  function select(i) {
    map.selected = i;
    markSelection();
    setDetail(i >= 0 ? i : map.selected);
    showTip(i);
  }

  function cellFromEvent(e) {
    if (!map.cells.length) return -1;
    const box = map.wrap.getBoundingClientRect();
    const sx = (e.clientX - box.left - map.view.offX) / map.view.scale;
    const sy = (e.clientY - box.top - map.view.offY) / map.view.scale;
    let best = -1, bestD = (R * 1.6) * (R * 1.6);
    for (const c of map.cells) {
      const d = (c.x - sx) * (c.x - sx) + (c.y - sy) * (c.y - sy);
      if (d < bestD) { bestD = d; best = c.i; }
    }
    return best;
  }

  /* ---------- ввод ---------- */
  function bind() {
    const box = $('#expert-map');
    box.addEventListener('pointermove', e => {
      const i = cellFromEvent(e);
      if (i !== map.hover) { map.hover = i; markSelection(); }
      showTip(i, e.clientX, e.clientY);
      setDetail(i >= 0 ? i : map.selected);
    });
    box.addEventListener('pointerleave', () => { map.hover = -1; markSelection(); showTip(-1); setDetail(map.selected); });
    box.addEventListener('click', e => select(cellFromEvent(e)));
    box.addEventListener('blur', () => showTip(-1));
    box.addEventListener('keydown', e => {
      const n = map.cells.length;
      if (!n) return;
      if (e.key === 'Escape') { select(-1); return; }
      if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].indexOf(e.key) < 0) return;
      e.preventDefault();
      const step = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1
        : e.key === 'ArrowUp' ? -map.cols : map.cols;
      select(Math.max(0, Math.min(n - 1, (map.selected < 0 ? n - 1 : map.selected) + step)));
    });

    const pause = $('#map-pause');
    pause.addEventListener('click', () => {
      state.mapPaused = !state.mapPaused;
      pause.classList.toggle('is-on', state.mapPaused);
      pause.innerHTML = '<svg class="ic"><use href="#i-' + (state.mapPaused ? 'play' : 'pause') + '"/></svg>';
      pause.setAttribute('aria-label', state.mapPaused ? B.t('Возобновить анимацию карты') : B.t('Приостановить анимацию карты'));
      pause.setAttribute('title', state.mapPaused ? B.t('Продолжить') : B.t('Пауза'));
      if (state.mapPaused) clearCanvas();
      setStats(expertsMap());
    });

    // плитка стала заметно шире или уже — перекладываем соты заново
    let resizeTimer = null;
    window.addEventListener('resize', () => {
      clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => {
        const m = expertsMap();
        if (m && columns(m.tier.length) !== map.cols) build(m.tier.length);
        else resize();
        paint();
      }, 250);
    });
  }

  /* ---------- точка входа ---------- */
  map.init = function () {
    const box = $('#expert-map');
    map.wrap = box;
    map.svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    map.svg.setAttribute('preserveAspectRatio', 'xMidYMid meet');
    map.svg.setAttribute('aria-hidden', 'true');
    map.canvas = document.createElement('canvas');
    map.canvas.className = 'act';
    map.canvas.setAttribute('aria-hidden', 'true');
    box.appendChild(map.svg);
    box.appendChild(map.canvas);
    bind();
    paint();
    if (!REDUCED) map.raf = requestAnimationFrame(frame);
  };

  /* Шапка раздела: какая сборка движка отвечает за этот экран. Версию берём у
     самого движка (срез метрик), если он работает, — иначе у панели: файлы на
     диске и запущенный процесс могут различаться до перезапуска. */
  function renderIdentity() {
    const run = (state.metrics && state.metrics.engine && state.metrics.engine.engine) || null;
    const fork = state.fork || {};
    const ver = run || state.engine.version || null;
    const pill = $('#engine-ver-pill');
    if (pill) {
      pill.className = 'pill mono' + (run ? ' ok' : ' neutral');
      pill.innerHTML = '<i class="dot' + (run ? ' ok' : '') + '"></i> ' +
        B.esc(ver ? (fork.fork_name || 'Basalt') + ' ' + ver : B.t('движок не отвечает'));
    }
    const note = $('#engine-gpu-note');
    if (note) {
      const gpu = (state.hw && state.hw.gpu) || {};
      const cc = fork.cc ? 'sm_' + String(fork.cc).replace('.', '') + ' · ' : '';
      note.textContent = gpu.name ? cc + B.shortGpu(gpu.name) : cc.replace(' · ', '');
    }
  }

  /* Метрики приходят отдельным запросом (см. core.js): 576×3 числа на каждый
     снимок состояния — лишняя нагрузка и на движок, и на канал. */
  B.onMetrics(function () {
    const m = expertsMap();
    paint();
    if (m) feed(m);
    renderIdentity();
  });

  B.onShown(function () { renderIdentity(); });
})();
