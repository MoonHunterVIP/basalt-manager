/* Каталог, загрузки и установленные модели.

   Один источник правды — снимок панели: POST только вызывает действие,
   следующий снимок приносит новое состояние. Интерфейс не рисует прогресс
   «про запас» и не догадывается о результате — так показанное всегда
   совпадает с тем, что делает панель. */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state, CATALOG, getPack, fmtGB, fmtInt, fmtMBps, clamp, ctxLabel, t } = B;

  const models = B.models = {
    dlSig: '', catSig: '', instSig: '', compactSig: '', dlNodes: new Map(),
    busyAct: false,          // быстрые клики не дублируют /api/download
    dlDoneShown: new Set(),  // тосты об окончании — по одному на финал закачки
    dlErrShown: new Set(),
    moveActive: false        // в этой вкладке открыт модалка переноса
  };

  /* Разделитель путей — как у системы, на которой крутится панель:
     «C:\Users\…\models\file» и «/home/…/models/file» — разные строки. */
  function joinPath(dir, file) {
    return dir + (state.isWindows ? '\\' : '/') + file;
  }

  function safeClass(s) { return String(s).replace(/[^a-z0-9_-]/gi, '_'); }
  function fitBadge(pack) {
    const f = B.fitInfo(pack);
    return '<span class="fit-badge ' + f.cls + '">' + B.esc(f.label) + '</span>';
  }
  const kindBadge = B.kindBadge;
  /* «Живая» закачка — та, что качается, ждёт очереди, стоит на паузе или
     споткнулась. Готовые (done) строки панель отдаёт ещё пару снимков,
     показывать их смысла нет: модель уже в списке установленных. */
  function live(d) { return d && d.status !== 'done' && d.status !== 'cancelled'; }
  function downloadFor(file) { return state.downloads.find(d => d.file === file && live(d)); }
  /* Запись в «установленных» бывает и битой: панель так помечает недокачанный
     файл. Выбирать и запускать можно только целый пак. */
  function instEntry(file) { return state.installed.find(x => x.file === file); }
  function installedOk(file) { const e = instEntry(file); return !!e && e.ok !== false; }
  function plural(n) { return B.plural(n, 'пак', 'пака', 'паков'); }

  /* Оставшееся время — из реальной скорости отдачи панели. Скорости нет
     (закачка в очереди или канал молчит) — не выдумываем оценку. */
  function etaText(d) {
    if (d.status === 'queued') return t('в очереди');
    if (d.status === 'paused') return t('на паузе');
    if (d.status === 'error') return t('ошибка');
    if (!(d.speed > 0)) return t('расчёт…');
    const secs = Math.max(1, Math.round((d.total - d.doneBytes) / d.speed));
    return secs < 90
      ? t('осталось {n} {u}', { n: B.fmtInt(secs), u: B.plural(secs, 'секунда', 'секунды', 'секунд') })
      : t('осталось {n} {u}', { n: B.fmtInt(Math.ceil(secs / 60)), u: B.plural(Math.ceil(secs / 60), 'минута', 'минуты', 'минут') });
  }

  /* ==========================================================================
     Подбор рекомендаций: и для этого ПК, и для любой другой конфигурации.
     Пороги те же, что у значков совместимости (B.fitInfo), — иначе список и
     карточки советов противоречили бы друг другу.
     ====================================================================== */
  const REC_VRAM = [8, 12, 16, 24, 32, 48, 80, 128];
  const REC_RAM = [16, 32, 48, 64, 96, 128, 192, 256, 384, 512];

  /* Память машины: пороги сравнения — в байтах (как и memBytes каталога),
     показ — в двоичных гигабайтах, как их считают Windows и nvidia-smi. */
  function pcMemory() {
    const hw = state.hw || {};
    return {
      vramB: (hw.gpu || {}).mem_total || 0,
      ramB: (hw.ram || {}).total || 0,
      gpuName: (hw.gpu || {}).name ? B.shortGpu(hw.gpu.name) : null,
    };
  }
  function recTarget() {
    const c = state.recCfg;
    if (c.mode === 'custom') {
      // Ползунки заданы в гигабайтах памяти — они двоичные (Гиб).
      const G = 1024 * 1024 * 1024;
      // Часть ОЗУ всегда держит система и приложения — в расчёт идёт 87 % памяти.
      return {
        vramB: c.vram * G, totalB: c.vram * G + c.ram * G * 0.87, custom: true,
        vramLabel: c.vram + ' ' + t('ГБ'), totalLabel: Math.round(c.vram + c.ram * 0.87) + ' ' + t('ГБ'),
      };
    }
    const pc = pcMemory();
    return {
      vramB: pc.vramB, totalB: pc.vramB + pc.ramB, custom: false,
      vramLabel: B.fmtGiB(pc.vramB, 0), totalLabel: B.fmtGiB(pc.vramB + pc.ramB, 0),
    };
  }
  function recConfigHtml(tg) {
    const c = state.recCfg;
    const pc = pcMemory();
    const sel = (id, label, values, unit, current) =>
      '<label class="rec-sel"><span>' + label + '</span><span class="select-wrap small">' +
      '<select id="' + id + '">' +
      values.map(v => '<option value="' + v + '"' + (v === current ? ' selected' : '') + '>' + v + ' ' + unit + '</option>').join('') +
      '</select><svg class="ic"><use href="#i-chevron"/></svg></span></label>';
    const pcNote = pc.gpuName
      ? pc.gpuName + ' · ' + B.fmtGiB((state.hw.gpu || {}).mem_total || 0, 0) + ' VRAM · ' + B.fmtGiB((state.hw.ram || {}).total || 0, 0) + ' ' + t('ОЗУ')
      : t('видеокарта не найдена — подбираем только по ОЗУ');
    return '<div class="rec-config" id="rec-config">' +
      '<div class="seg mini" id="rec-mode" role="radiogroup" aria-label="' + t('Для какой конфигурации подбирать модели') + '">' +
      '<button type="button" role="radio" aria-checked="' + (!tg.custom) + '" class="' + (!tg.custom ? 'is-on' : '') + '" data-rec-mode="pc">' + t('Для этого ПК') + '</button>' +
      '<button type="button" role="radio" aria-checked="' + tg.custom + '" class="' + (tg.custom ? 'is-on' : '') + '" data-rec-mode="custom">' + t('Другая конфигурация') + '</button>' +
      '</div>' +
      (tg.custom
        ? sel('rec-vram', t('Видеопамять'), REC_VRAM, t('ГБ'), c.vram) + sel('rec-ram', t('Оперативная память'), REC_RAM, t('ГБ'), c.ram)
        : '<span class="rec-config-note">' + B.esc(pcNote) + '</span>') +
      '</div>';
  }

  /* Значок «влезает ли» считается по выбранной конфигурации: в режиме
     «другая конфигурация» показывать совместимость по этому ПК было бы неверно. */
  function targetBadge(p, tg) {
    if (p.memBytes <= tg.vramB) return '<span class="fit-badge ok">' + B.esc(t('целиком в {0} VRAM', tg.vramLabel)) + '</span>';
    if (p.memBytes <= tg.totalB) return '<span class="fit-badge info">' + B.esc(t('VRAM + ОЗУ ({0})', tg.totalLabel)) + '</span>';
    return '<span class="fit-badge warn">' + B.esc(t('части хватит только SSD')) + '</span>';
  }

  function renderRecommendations() {
    const box = $('#cat-recs'); if (!box) return;
    /* Полоса селектов «Видеопамять/ОЗУ»: пока пользователь в раскрытом списке,
       её не пересобираем — иначе секундный опрос выкидывал select из-под
       курсора, и список сворачивался на середине прокрутки. Заголовок и
       карточки при этом обновляются как обычно. */
    const oldCfg = $('#rec-config');
    const hold = oldCfg && document.activeElement && document.activeElement.tagName === 'SELECT' &&
      oldCfg.contains(document.activeElement) ? oldCfg : null;
    const tg = recTarget();
    /* Паки с начавшейся закачкой остаёмся показывать: карточки на их месте,
       а не «перескакивают» — карточка показывает прогресс %. Иначе старт
       скачки перестраивает подсказки и человек теряет место в списке. */
    const candidates = CATALOG;
    const byBiggest = arr => arr.slice().sort((a, b) => b.memBytes - a.memBytes);
    const inVram = byBiggest(candidates.filter(p => p.memBytes <= tg.vramB));
    const inTotal = byBiggest(candidates.filter(p => p.memBytes <= tg.totalB));
    /* Первая карточка — самая быстрая: крупнейший пак, который целиком в VRAM,
       а если в VRAM не влезает ни один — самый лёгкий из влезающих в ОЗУ
       (он единственный даст сколько-нибудь быструю генерацию).
       Вторая — самая качественная: крупнейший пак, влезающий в VRAM + ОЗУ.
       Старательно берём разные семьи: два одинаковых заголовка подряд читаются
       как ошибка подбора, а не как «быстрая и качественная версия одного пака». */
    const byLightest = arr => arr.slice().sort((a, b) => a.memBytes - b.memBytes);
    const first = inVram[0] || byLightest(inTotal)[0];
    const rest = inTotal.filter(p => !first || p.file !== first.file);
    const second = rest.find(p => !first || p.base !== first.base) || rest[0];
    const chosen = first ? [first, second].filter(Boolean) : [];
    const sameFamily = chosen.length > 1 && chosen[0].base === chosen[1].base;
    const titles = '<div class="rec-head-titles">' +
      '<h3 class="rec-h3">' + B.esc(t('Рекомендации') + (tg.custom ? ' ' + t('для другой конфигурации') : ' ' + t('для этого ПК'))) + '</h3>' +
      '<p class="rec-sub">' + B.esc(tg.custom
        ? t('Подбираем для {vram} ГБ видеопамяти и {ram} ГБ ОЗУ (≈ {total} вместе). Значки совместимости в списках ниже считают ваш текущий ПК.',
          { vram: state.recCfg.vram, ram: state.recCfg.ram, total: tg.totalLabel })
        : t('Учитываем это железо целиком: {vram} видеопамяти и {ram} ОЗУ.',
          { vram: tg.vramLabel, ram: B.fmtGiB(pcMemory().ramB, 0) })) + '</p></div>';
    let strip;
    if (!chosen.length) {
      const lightest = candidates.length ? candidates.reduce((m, p) => Math.min(m, p.memBytes), Infinity) : 0;
      strip = '<div class="rec-strip"><article class="rec-card"><div class="rec-top">' +
        '<span class="badge neutral">' + B.esc(t('не помещается')) + '</span></div>' +
        '<h3 class="rec-name">' + B.esc(t('Ни один пак не влезает в {0}', tg.totalLabel)) + '</h3>' +
        '<p class="rec-desc">' + B.esc(candidates.length
          ? t('Самый лёгкий пак каталога занимает {0} памяти. Увеличьте объём ОЗУ или дождитесь компактных версий.', B.fmtGiB(lightest, 1))
          : t('Все паки уже скачиваются или установлены — новые появятся здесь, когда загрузка закончится.')) +
        '</p></article></div>';
    } else {
      strip = '<div class="rec-strip">' + chosen.map((p, i) => {
        const dl = downloadFor(p.file);
        const installed = installedOk(p.file);
        const broken = !installed && !dl && !!instEntry(p.file);
        return '<article class="rec-card"><div class="rec-top">' +
          '<span class="badge rec">' + B.esc(i === 0 ? t('быстрый отклик') : t('максимум качества')) + '</span>' +
          targetBadge(p, tg) + '</div><h3 class="rec-name">' + B.esc(p.familyRu) + '</h3>' +
          /* Если обе карточки — одна семья, подписываем файл: иначе два одинаковых
             заголовка невозможно отличить, не открывая каталог. */
          (sameFamily ? '<div class="rec-file">' + B.esc(p.file) + '</div>' : '') +
          '<p class="rec-desc">' + B.esc(p.desc) + '</p><div class="rec-meta">' +
          '<span><b>' + B.esc(p.human) + '</b> ' + B.esc(t('на диске')) + '</span><span><b>' + B.esc(p.memTotal) + '</b> ' + B.esc(t('памяти модели')) + '</span>' +
          '<span>' + B.esc(t('контекст до')) + ' <b>' + ctxLabel(B.ctxMax(p)) + '</b></span></div><div class="rec-actions">' +
          (broken
            ? '<button class="btn primary small" type="button" data-download="' + B.esc(p.file) + '">' + B.esc(t('Докачать')) + '</button>'
            : '<button class="btn ' + (installed || dl ? 'subtle' : 'primary') + ' small" type="button" data-download="' + B.esc(p.file) + '"' +
              (installed || dl ? ' disabled' : '') + '>' + B.esc(installed ? t('Установлено') : t('Скачать')) + '</button>') +
          (installed ? '<button class="btn subtle small" type="button" data-choose="' + B.esc(p.file) + '">' + B.esc(t('Выбрать')) + '</button>' : '') +
          (dl ? '<span class="pill warn mono">' + Math.round(dl.doneBytes / dl.total * 100) + '%</span>' : '') +
          '</div></article>';
      }).join('') + '</div>';
    }
    box.innerHTML = '<div class="rec-head">' + titles + '</div>' + strip;
    const headEl = box.querySelector('.rec-head');
    if (hold) headEl.appendChild(hold);
    else headEl.insertAdjacentHTML('beforeend', recConfigHtml(tg));
  }

  /* ==========================================================================
     Каталог
     ====================================================================== */
  function filteredCatalog() {
    const c = state.catalog;
    const q = c.query.trim().toLowerCase();
    return CATALOG.filter(p => {
      if (c.family !== 'all' && p.base !== c.family) return false;
      if (c.kind !== 'all' && p.kind !== c.kind) return false;
      if (!q) return true;
      return (p.file + ' ' + p.base + ' ' + p.familyRu + ' ' + p.desc + ' ' + (p.req || '')).toLowerCase().includes(q);
    }).sort((a, b) => {
      if (c.sort === 'size') return a.bytes - b.bytes;
      if (c.sort === 'name') return a.file.localeCompare(b.file, 'ru');
      const ra = B.fitInfo(a).level, rb = B.fitInfo(b).level;
      const rank = { vram: 0, split: 1, spill: 2 };
      if (rank[ra] !== rank[rb]) return rank[ra] - rank[rb];
      if (!!b.rec !== !!a.rec) return b.rec ? 1 : -1;
      return b.memBytes - a.memBytes;
    });
  }

  function packButtonHtml(p) {
    const dl = downloadFor(p.file);
    /* Идём по фактическому статусу: строку с начавшейся закачкой не должно
       перекрывать «Выбрать» — недокачанный файл числится в установленных,
       но выбирать его нельзя. */
    if (dl) {
      if (dl.status === 'paused') {
        return '<button class="btn primary small" type="button" data-download="' + B.esc(p.file) + '">' +
          '<svg class="ic"><use href="#i-play"/></svg>' + B.esc(t('Продолжить')) + '</button>';
      }
      return '<button class="btn subtle small" type="button" disabled title="' + B.esc(t('Скачивание идёт — прогресс в блоке «Загрузки».')) + '">' +
        '<span class="spinner" aria-hidden="true"></span>' + Math.round(dl.doneBytes / dl.total * 100) + '%</button>';
    }
    if (installedOk(p.file)) {
      const running = state.running && state.loadedFile === p.file;
      return '<button class="btn subtle small" type="button" data-choose="' + B.esc(p.file) + '"' + (running ? ' disabled' : '') + '>' +
        B.esc(running ? t('Работает') : t('Выбрать')) + '</button>';
    }
    if (instEntry(p.file)) {
      return '<button class="btn primary small" type="button" data-download="' + B.esc(p.file) + '">' +
        B.esc(t('Докачать')) + '</button>';
    }
    return '<button class="btn ' + (p.rec ? 'primary' : 'subtle') + ' small" type="button" data-download="' + B.esc(p.file) + '">' +
      '<svg class="ic"><use href="#i-download"/></svg>' + B.esc(t('Скачать')) + '</button>';
  }

  function renderCatalog() {
    const box = $('#cat-list'); if (!box) return;
    const items = filteredCatalog();
    /* процента скачки в сигнатуре нет: список пересобирался на каждый тик
       прогресса и «дрожал»; проценты дописывает updateCatalogProgress() */
    const sig = state.catalog.query + '|' + state.catalog.family + '|' + state.catalog.kind + '|' + state.catalog.sort + '|' +
      items.map(p => p.file).join(',') + '|' + state.downloads.map(d => d.file + d.status).join(',') + '|' +
      state.installed.map(x => x.file).join(',');
    if (sig === models.catSig) return;
    models.catSig = sig;
    /* пересборка списка не должна швырять человека в начало страницы:
       снимаем прокрутку до записи и возвращаем после */
    const keepY = window.scrollY;
    const backToTop = () => { if (Math.abs(window.scrollY - keepY) > 2) window.scrollTo({ top: keepY, behavior: 'instant' }); };
    if (!items.length) {
      box.innerHTML = '<div class="cat-empty"><svg class="ic"><use href="#i-search"/></svg><br>' + B.esc(t('Ничего не найдено.')) + '<br>' + B.esc(t('Попробуйте убрать фильтры или изменить запрос.')) + '</div>';
      backToTop();
      return;
    }
    /* Пороги строки семьи всегда по текущему ПК — даже когда советы
       перестроены на другую конфигурацию: в подписи это заявлено явно. */
    const pcT = pcFit();
    const groups = new Map();
    items.forEach(p => { if (!groups.has(p.base)) groups.set(p.base, []); groups.get(p.base).push(p); });
    const order = Array.from(groups.keys()).sort((a, b) => {
      const ga = groups.get(a), gb = groups.get(b);
      const ra = ga.some(p => p.rec) ? 0 : 1, rb = gb.some(p => p.rec) ? 0 : 1;
      if (ra !== rb) return ra - rb;
      return Math.min(...ga.map(p => p.memBytes)) - Math.min(...gb.map(p => p.memBytes));
    });
    const searching = !!state.catalog.query.trim();
    box.innerHTML = '<div class="cat-more-note">' + B.esc(t('Найдено {0} {1} · показаны все семьи', fmtInt(items.length), plural(items.length))) +
      '</div>' + order.map(base => {
      const list = groups.get(base);
      const minMemB = Math.min.apply(null, list.map(p => p.memBytes));
      /* В поиске семьи раскрыты по умолчанию, но явно закрытую человеком
         семью пересборка открывать не вправе (shut чистится при смене запроса). */
      const open = searching ? !state.catalog.shut.has(base) : state.catalog.open.has(base);
      const first = list[0];
      /* В строке семьи — только имя, число паков и минимальная память: описания
         вариантов перечислены ниже, повторять их в заголовке не нужно. */
      return '<details class="family-group" data-family="' + B.esc(base) + '"' + (open ? ' open' : '') + '><summary>' +
        '<span class="family-chevron"><svg class="ic"><use href="#i-chevron"/></svg></span>' +
        '<span class="family-name">' + B.esc(first.familyRu) + '</span>' +
        '<span class="family-meta"><span class="badge neutral">' + B.esc(list.length + ' ' + plural(list.length)) + '</span>' +
        '<span class="fit-badge ' + (minMemB <= pcT.vramB ? 'ok' : minMemB <= pcT.totalB ? 'info' : 'warn') + '">' + B.esc(t('от {0}', B.fmtGiB(minMemB, 1))) + '</span></span>' +
        '</summary><div class="family-body">' + list.map(p => {
          const authors = B.packAuthors(p), ctxMax = B.ctxMax(p);
          const kv = B.kvGB(ctxMax, 'nvfp4', p);
          return '<div class="pack-row" data-file="' + B.esc(p.file) + '"><div class="pack-main">' +
            '<div class="pack-name"><span class="fname">' + B.esc(p.file) + '</span>' + kindBadge(p) + fitBadge(p) +
            (p.rec ? '<span class="badge rec">' + B.esc(t('Рекомендуем')) + '</span>' : '') + '</div>' +
            '<div class="pack-desc">' + B.esc(p.desc) + '</div><div class="pack-meta">' +
            '<span>' + B.esc(t('Память модели:')) + ' <b>' + B.esc(p.memTotal) + '</b></span>' +
            '<span>' + B.esc(t('Размер:')) + ' <b>' + B.esc(p.human) + '</b></span>' +
            '<span>' + B.esc(t('Контекст:')) + ' <b>' + B.esc(t('до {0}', ctxLabel(ctxMax))) + '</b></span>' +
            '<span>' + B.esc(t('KV-кэш при {0}:', ctxLabel(ctxMax))) + ' <b>' + (kv == null ? B.esc(t('н/д')) : '≈ ' + kv.toFixed(1) + ' ' + B.esc(t('ГБ'))) + '</b></span>' +
            (authors.repo ? '<span>' + B.esc(t('Автор:')) + ' <b>' + B.esc(authors.repo) + '</b>' +
              (authors.model ? ' ' + B.esc(t('· база')) + ' <b>' + B.esc(authors.model) + '</b>' : '') + '</span>' : '') +
            (p.warn ? '<span class="fit-badge warn">' + B.esc(p.warn) + '</span>' : '') + '</div></div>' +
            '<div class="pack-side"><span class="pack-size">' + B.esc(p.human) + '</span>' +
            '<div class="pack-actions">' + packButtonHtml(p) + '</div></div></div>';
        }).join('') + '</div></details>';
    }).join('');
    backToTop();
  }
  /* Пороги строки семьи считаются по текущему ПК — даже когда советы
     перестроены на другую конфигурацию: в подписи это заявлено явно. */
  function pcFit() {
    const pc = pcMemory();
    return { vramB: pc.vramB, totalB: pc.vramB + pc.ramB };
  }

  /* ==========================================================================
     Загрузки: панель ведёт счётчики, интерфейс только показывает и командует
     ====================================================================== */
  function startDownload(file) {
    if (models.busyAct) return;
    /* битую (недокачанную) запись «установленной» не считаем: такой пак
       можно и нужно докачать — раньше этот guard отвечал «уже установлена»
       и человек не мог починить оборванную загрузку */
    if (installedOk(file)) { B.toast(t('Модель уже установлена'), t('Она доступна в пульте запуска.'), 'info'); return; }
    models.busyAct = true;
    B.act('/api/download', { file })
      .then(r => B.toast(t('Загрузка'), (r && r.message) || t('Закачка началась или уже идёт.'), 'ok'))
      .catch(() => null)
      .then(() => { models.busyAct = false; });
  }

  function dlToggle(d) {
    if (models.busyAct) return;
    models.busyAct = true;
    // пауза сохраняет скачанное; «продолжить» и «повторить» — это снова /api/download (Range)
    const path = d.status === 'running' ? '/api/pause-download' : '/api/download';
    B.act(path, { file: d.file })
      .then(r => B.toast(t('Загрузка'), (r && r.message) || '', 'ok'))
      .catch(() => null)
      .then(() => { models.busyAct = false; });
  }

  function cancelDownload(d) {
    B.openModal({
      eyebrow: t('Загрузка'), title: t('Отменить загрузку?'),
      body: '<p>' + B.esc(t('Файл {0} будет удалён, скачанные {1} освободятся.', d.file, fmtGB(d.doneBytes))) + '</p>' +
        '<ul class="plan-list"><li><svg class="ic"><use href="#i-drive"/></svg><span>' +
        B.esc(t('Свободное место вернётся: +{0}.', fmtGB(d.total - d.doneBytes))) + '</span></li>' +
        '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' +
        B.esc(t('Начать загрузку с этого места после отмены нельзя — только заново.')) + '</span></li></ul>',
      actions: [{ label: t('Не отменять'), className: 'subtle', onClick: () => B.closeModal() },
        { label: t('Отменить загрузку'), className: 'danger', icon: 'i-x', onClick: () => {
          B.closeModal();
          B.act('/api/stop-download', { file: d.file })
            .then(r => B.toast(t('Загрузка отменена'), (r && r.message) || t('Скачанные данные удалены.'), 'info'))
            .catch(() => null);
        } }]
    });
  }

  function rowHtml(d) {
    const p = getPack(d.file) || { human: '—' };
    const pct = clamp(Math.round(d.doneBytes / d.total * 100), 0, 100);
    const cls = d.status === 'paused' ? ' is-paused' : d.status === 'error' ? ' is-error' : '';
    const statusLine = d.status === 'error'
      ? '<span class="dl-err">' + B.esc(d.error || t('Закачка прервалась')) + '</span>'
      : (d.status === 'running' ? fmtMBps(d.speed) + ' · ' : d.status === 'queued' ? t('в очереди') + ' · ' : t('на паузе · ')) +
        '<span data-dl-eta>' + B.esc(etaText(d)) + '</span>';
    const actions =
      ((d.status === 'running' || d.status === 'paused')
        ? '<button class="btn subtle small" type="button" data-dl-action="toggle" aria-pressed="' + (d.status === 'running') + '">' +
          B.esc(d.status === 'running' ? t('Пауза') : t('Продолжить')) + '</button>'
        : d.status === 'error'
          ? '<button class="btn subtle small" type="button" data-dl-action="toggle">' + B.esc(t('Повторить')) + '</button>'
          : '') +
      '<button class="btn subtle small danger-ghost" type="button" data-dl-action="cancel">' + B.esc(t('Отменить')) + '</button>';
    return '<div class="dl-row' + cls + '" data-id="' + B.esc(d.file) + '">' +
      '<div class="dl-top"><div><div class="dl-name">' + B.esc(d.file) + '</div>' +
      '<div class="dl-status">' + (p.familyRu ? B.esc(p.familyRu) + ' · ' : '') + B.esc(p.human) + '</div></div>' +
      '<div class="dl-actions">' + actions + '</div></div>' +
      '<div class="dl-progress"><div class="bar"><i data-dl-bar style="width:' + pct + '%"></i></div>' +
      '<span class="dl-pct" data-dl-pct>' + pct + '%</span></div>' +
      '<div class="dl-meta"><span data-dl-size>' + fmtGB(d.doneBytes) + ' ' + B.esc(t('из')) + ' ' + fmtGB(d.total) + '</span>' +
      '<span data-dl-status>' + statusLine + '</span></div></div>';
  }

  /* Тосты финала — по одному на «файл + момент окончания», как в 1.2:
     готовая строка живёт в снимке ещё немного, а уведомление дублировать нельзя. */
  function finishToasts(rows) {
    rows.forEach(d => {
      const k = d.file + '|' + Math.round(d.finished || 0);
      if (d.status === 'error' && !models.dlErrShown.has(k)) {
        models.dlErrShown.add(k);
        B.toast(t('Загрузка не удалась'), d.file + ' · ' + (d.error || t('сеть не ответила')), 'err');
      } else if (d.status === 'done' && !models.dlDoneShown.has(k)) {
        models.dlDoneShown.add(k);
        const p = getPack(d.file);
        B.toast(t('Модель установлена'), (p ? p.familyRu + ' · ' + p.human : d.file) + ' — ' + t('файл проверен по SHA-256.'), 'ok');
      }
    });
    // ключи ушедших из снимка файлов больше никогда не появятся — убираем их
    const alive = new Set(rows.map(d => d.file + '|' + Math.round(d.finished || 0)));
    models.dlErrShown = new Set(Array.from(models.dlErrShown).filter(k => alive.has(k)));
    models.dlDoneShown = new Set(Array.from(models.dlDoneShown).filter(k => alive.has(k)));
  }

  function renderDownloads() {
    const box = $('#dl-list'), card = $('#download-card'); if (!box || !card) return;
    const list = state.downloads.filter(live);
    card.hidden = !list.length;
    if (!list.length) { models.dlNodes = new Map(); return; }
    const speed = list.reduce((s, d) => s + (d.status === 'running' ? d.speed : 0), 0);
    const speedEl = $('#dl-total-speed');
    if (speedEl) speedEl.textContent = speed > 0 ? fmtMBps(speed) : '—';
    const sig = list.map(d => d.file + d.status + (d.status === 'running' ? '1' : '0')).join('|');
    if (sig === models.dlSig) { updateDownloads(); return; }
    models.dlSig = sig;
    box.innerHTML = list.map(rowHtml).join('');
    models.dlNodes = new Map($$('.dl-row', box).map(n => [n.dataset.id, n]));
    updateDownloads();
  }

  function updateDownloads() {
    state.downloads.forEach(d => {
      const node = models.dlNodes.get(d.file); if (!node) return;
      const pct = clamp(Math.round(d.doneBytes / d.total * 100), 0, 100);
      const bar = $('[data-dl-bar]', node), pctEl = $('[data-dl-pct]', node), size = $('[data-dl-size]', node), eta = $('[data-dl-eta]', node);
      if (bar) bar.style.width = pct + '%';
      if (pctEl) pctEl.textContent = pct + '%';
      if (size) size.textContent = fmtGB(d.doneBytes) + ' ' + t('из') + ' ' + fmtGB(d.total);
      if (eta) eta.textContent = etaText(d);
      const status = $('[data-dl-status]', node);
      if (status && d.status === 'running') {
        status.innerHTML = fmtMBps(d.speed) + ' · ' + B.esc(t('осталось')) + ' <span data-dl-eta>' + B.esc(etaText(d)) + '</span>';
      }
      const toggle = $('[data-dl-action="toggle"]', node);
      if (toggle && d.status !== 'error') {
        toggle.textContent = d.status === 'running' ? t('Пауза') : t('Продолжить');
        toggle.setAttribute('aria-pressed', String(d.status === 'running'));
      }
    });
    updateCatalogButtons();
  }

  function updateCatalogButtons() {
    $$('[data-download]').forEach(btn => {
      const dl = downloadFor(btn.dataset.download);
      if (!dl || dl.status === 'paused') return;   // на паузе кнопка живая: «Продолжить»
      btn.disabled = true;
      btn.innerHTML = '<span class="spinner" aria-hidden="true"></span>' + Math.round(dl.doneBytes / dl.total * 100) + '%';
    });
  }

  /* ==========================================================================
     Установленные
     ====================================================================== */
  function renderHeader() {
    const set = (id, text) => { const el = $(id); if (el) el.textContent = text; };
    const bytes = state.installed.reduce((s, m) => s + (m.size || 0), 0);
    set('#stat-installed', String(state.installed.length));
    set('#stat-installed-size', state.installed.length ? fmtGB(bytes) : '—');
    const hw = state.hw || {}, disk = hw.disk || {};
    set('#stat-free', disk.free != null ? fmtGB(disk.free) : '—');
    set('#stat-free-sub', disk.mount || t('по данным панели'));
    const pc = pcMemory();
    set('#stat-mem', pc.vramB > 0 ? B.fmtGiB(pc.vramB + pc.ramB, 0) : '—');
    set('#stat-mem-sub', pc.vramB > 0 ? t('{0} VRAM + {1} ОЗУ', B.fmtGiB(pc.vramB, 0), B.fmtGiB(pc.ramB, 0)) : t('память машины неизвестна'));
    set('#tab-installed-count', String(state.installed.length));
    /* Счётчик каталога рисует панель: число паков приходит с Hugging Face,
       в разметке его не может быть известно заранее. */
    set('#tab-catalog-count', CATALOG.length ? B.fmtInt(CATALOG.length) : '—');
    const folder = $('#installed-folder');
    if (folder) folder.textContent = state.modelsDir || '—';
    const summary = $('#storage-summary');
    if (summary) {
      summary.textContent = state.installed.length
        ? t('{n} {p} · {size} · свободно {free}. При смене папки модели копируются, старые файлы удаляются только после успешного сохранения настроек.',
            { n: state.installed.length, p: plural(state.installed.length), size: fmtGB(bytes), free: fmtGB(disk.free || 0) })
        : t('В этой папке ещё нет моделей. При смене папки настройки сохраняются до удаления старых копий.');
    }
  }

  function renderInstalled() {
    const box = $('#installed-list'); if (!box) return;
    const rows = state.installed.slice();
    const sig = rows.map(x => x.file + (x.ok ? '1' : '0') + (x.running ? 'r' : '')).join('|') + '|' + (state.running ? state.loadedFile : '') + '|' + state.saved.model;
    if (sig === models.instSig) return;
    models.instSig = sig;
    box.innerHTML = rows.map(item => {
      const p = getPack(item.file) || {};
      const running = !!item.running;
      const selected = state.saved.model === item.file;
      const broken = item.ok === false;
      const status = broken
        ? '<span class="badge warn">' + B.esc(t('файл не докачан')) + ' ' + Math.round(item.percent || 0) + '%</span>'
        : '';
      const launchBtn = broken
        ? '<button class="btn primary small" type="button" data-inst-action="resume">' + B.esc(t('Докачать')) + '</button>'
        : '<button class="btn small ' + (running ? 'subtle' : 'primary') + '" type="button" data-inst-action="launch"' +
          (running || !B.installable(item.file) ? ' disabled' : '') + '>' +
          B.esc(running ? t('Запущена') : t('Выбрать и запустить')) + '</button>';
      return '<div class="inst-row' + (running ? ' is-running' : '') + '" data-file="' + B.esc(item.file) + '">' +
        '<div class="inst-ico"><svg class="ic"><use href="#i-' + (running ? 'activity' : 'layers') + '"/></svg></div>' +
        '<div class="inst-main"><div class="inst-name"><span>' + B.esc(item.file) + '</span>' +
        (running ? '<span class="badge rec">' + B.esc(t('работает сейчас')) + '</span>' : selected ? '<span class="badge neutral">' + B.esc(t('выбрана в пульте')) + '</span>' : '') +
        status +
        '</div><div class="inst-meta"><span>' + B.esc(item.human || '—') + ' ' + B.esc(t('на диске')) + '</span>' +
        (p.memTotal ? '<span>' + B.esc(t('Память:')) + ' ' + B.esc(p.memTotal) + '</span>' : '') +
        (p.kind ? kindBadge(p) : '') +
        (broken ? '<span>' + B.esc(item.reason || t('проверка не пройдена')) + '</span>' : '<span>' + B.esc(t('SHA-256 проверен')) + '</span>') +
        '</div></div>' +
        '<div class="inst-actions">' + launchBtn +
        '<button class="btn subtle small" type="button" data-inst-action="locate">' + B.esc(t('Показать путь')) + '</button>' +
        '<button class="btn subtle small danger-ghost" type="button" data-inst-action="delete">' + B.esc(t('Удалить')) + '</button></div></div>';
    }).join('') || '<div class="empty-block"><svg class="ic"><use href="#i-layers"/></svg>' +
      '<div class="empty-title">' + B.esc(t('Пока ни одной модели')) + '</div>' +
      '<div class="empty-note">' + B.esc(t('Паки качаются в {0} — рабочая папка и настройки не меняются. После загрузки модель появится здесь и в пульте запуска.', state.modelsDir || '—')) + '</div>' +
      '<button class="btn primary small" type="button" data-goto="models"><svg class="ic"><use href="#i-download"/></svg>' + B.esc(t('Открыть каталог')) + '</button></div>';
    renderCompactInstalled();
  }

  function renderCompactInstalled() {
    const box = $('#inst-list-compact'); if (!box) return;
    const rows = state.installed.map(x => x.file).join('|') + '|' + (state.running ? state.loadedFile : '');
    if (rows === models.compactSig) return;
    models.compactSig = rows;
    box.innerHTML = state.installed.map(x => {
      const p = getPack(x.file) || {};
      const running = !!x.running;
      return '<div class="pack-row"><div class="pack-main"><div class="pack-name"><span class="fname">' + B.esc(x.file) + '</span>' +
        (running ? '<span class="badge rec">' + B.esc(t('активна')) + '</span>' : '') + '</div><div class="pack-meta"><span>' +
        (p.familyRu ? B.esc(p.familyRu) + '</span><span>' : '') + '<b>' + B.esc(x.human || '—') + '</b></span><span>' + B.esc(joinPath(state.modelsDir, x.file)) + '</span></div></div>' +
        '<div class="pack-side"><button class="btn subtle small" type="button" data-goto="models" data-goto-tab="installed">' + B.esc(t('Открыть')) + '</button></div></div>';
    }).join('') || '<p class="dl-empty">' + B.esc(t('Модели не установлены.')) + '</p>';
  }
  models.renderCompactInstalled = renderCompactInstalled;

  /* ---------- Вкладки «Каталог / Установленные» ---------- */
  const MTABS = ['catalog', 'installed'];
  function tabNote(name) {
    return name === 'installed'
      ? t('Файлы в папке моделей: запуск, поиск, перенос и удаление')
      : t('Поиск, семейства и версии квантования');
  }
  function selectTab(name, focus) {
    if (!MTABS.includes(name)) name = 'catalog';
    MTABS.forEach(n => {
      const tab = $('#tab-' + n), panel = $('#mtab-' + n), on = n === name;
      if (tab) {
        tab.classList.toggle('is-active', on);
        tab.setAttribute('aria-selected', String(on));
        tab.tabIndex = on ? 0 : -1;               // между вкладками ходят стрелками (общий обработчик в core.js)
        if (on && focus) tab.focus();
      }
      if (panel) panel.hidden = !on;
    });
    const note = $('#models-tabs-note');
    if (note) note.textContent = tabNote(name);
    state.modelTab = name;
    if (name === 'installed') renderInstalled();
  }
  models.selectTab = selectTab;

  /* «Выбрать и запустить»: модель идёт в пульт, а пульт сам решает,
     hot-switch это или запуск с нуля (см. launch.apply). */
  function chooseAndLaunch(file) {
    /* защита от дурака: пак может «вызраться» в DOM между отрисовкой и кликом
       (началась закачка, файл удалён) — тогда не запускаем и не падаем */
    if (downloadFor(file)) {
      B.toast(t('Модель ещё скачивается'), t('Прогресс — в блоке «Загрузки» над каталогом.'), 'info');
      return;
    }
    if (!installedOk(file)) return;
    state.touched.launch = true;
    state.current.model = file;
    if (B.launch && B.launch.sync) {
      B.launch.sync();
      const pr = B.launch.apply ? B.launch.apply() : null;
      if (pr && pr.catch) pr.catch(() => null);   // причину уже показал тост пульта
    }
  }
  models.chooseAndLaunch = chooseAndLaunch;

  function askDelete(file) {
    const item = state.installed.find(x => x.file === file) || { human: '—' };
    const running = state.running && state.loadedFile === file;
    B.openModal({
      eyebrow: t('Хранилище'), title: t('Удалить модель?'), wide: true,
      body: '<p>' + B.esc(t('Файл будет удалён из папки {0}. Каталоги Hugging Face не меняются — пак можно скачать снова.',
        joinPath(state.modelsDir, file))) + '</p>' +
        '<ul class="plan-list"><li><svg class="ic"><use href="#i-drive"/></svg><span>' +
        B.esc(t('Будет удалён один файл {0}, освободится {1}.', file, item.human || '—')) + '</span></li>' +
        '<li><svg class="ic"><use href="#i-check"/></svg><span>' + B.esc(t('Параметры и настройки интерфейса не удаляются.')) + '</span></li>' +
        (running
          ? '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' + B.esc(t('Это активная модель: панель не даст её удалить — сначала остановите сервер.')) + '</span></li>'
          : '<li><svg class="ic"><use href="#i-code"/></svg><span>' + B.esc(t('Конфиги клиентов обновятся, если включена автоперегенерация.')) + '</span></li>') + '</ul>' +
        '<label class="check-line"><input type="checkbox" id="confirm-delete-model" data-confirm-for="confirm-delete-action"> <span>' + B.esc(t('Да, удалить файл с диска')) + '</span></label>',
      actions: [{ label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        { label: t('Удалить'), className: 'danger', icon: 'i-trash', id: 'confirm-delete-action', disabled: true, onClick: () => {
          if (!$('#confirm-delete-model').checked) { B.toast(t('Нужно подтверждение'), t('Отметьте, что вы согласны удалить файл.'), 'warn'); return; }
          B.closeModal();
          B.act('/api/delete', { file: file })
            .then(r => B.toast(t('Модель удалена'), (r && r.message) || t('Файл убран с диска.'), 'ok'))
            .catch(() => null);
        } }]
    });
  }
  models.askDelete = askDelete;

  function locate(file) {
    const path = joinPath(state.modelsDir, file);
    B.openModal({
      eyebrow: t('Файл'), title: t('Путь к модели'),
      body: '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' + B.esc(path) + '</code>' +
        '<button class="btn subtle small" type="button" id="copy-model-path">' + B.esc(t('Копировать путь')) + '</button></div>',
      actions: [{ label: t('Закрыть'), className: 'primary', onClick: () => B.closeModal() }]
    });
    $('#copy-model-path').addEventListener('click', async () => {
      await B.copyText(path); B.toast(t('Скопировано'), t('Путь к файлу в буфере обмена.'), 'ok');
    });
  }

  /* ---------- Папка моделей: перенос и открытие ---------- */
  function openFolder() {
    B.act('/api/open-folder', { which: 'models' })
      .then(r => { if (r && r.message) B.toast(t('Папка моделей'), r.message, 'ok'); })
      .catch(() => null);
  }

  function changeFolder() {
    if (models.moveActive) { B.toast(t('Перенос идёт'), t('Дождитесь окончания операции.'), 'warn'); return; }
    const bytes = state.installed.reduce((s, x) => s + (x.size || 0), 0);
    const has = state.installed.length > 0;
    B.openModal({
      eyebrow: t('Хранилище'), title: t('Перенести папку моделей'), wide: true,
      body: '<p>' + B.esc(has
        ? t('Модели скопируются в новую папку. Старые файлы удалятся только после успешной записи настроек, и только если в старой папке не осталось чужих файлов.')
        : t('Установленных моделей нет — папка просто переключится, новые закачки пойдут туда.')) + '</p>' +
        '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' + B.esc(state.modelsDir || '—') + '</code><span class="pill neutral">' + B.esc(t('сейчас')) + '</span></div>' +
        '<label class="field"><span>' + B.esc(t('Новая папка моделей')) + '</span>' +
        '<input id="move-target" spellcheck="false" placeholder="' + B.esc(t('Например: {0}', '~/Basalt/models')) + '"></label>' +
        (has ? '<ul class="plan-list"><li><svg class="ic"><use href="#i-drive"/></svg><span>' +
          B.esc(t('Копии файлов: {0}. Свободно на текущем диске: {1}.', fmtGB(bytes), fmtGB(((state.hw || {}).disk || {}).free || 0))) + '</span></li>' +
        '<li><svg class="ic"><use href="#i-shield"/></svg><span>' + B.esc(t('Если диск отключат во время копирования, путь не изменится.')) + '</span></li></ul>' : ''),
      actions: [{ label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        ...(has ? [
          { label: t('Только скопировать'), className: 'subtle', icon: 'i-folder', onClick: () => runMove(false) },
          { label: t('Скопировать и удалить старые'), className: 'primary', icon: 'i-folder', onClick: () => runMove(true) },
        ] : [
          { label: t('Сменить папку'), className: 'primary', icon: 'i-folder', onClick: () => runMove(false) },
        ])
      ]
    });
  }
  models.changeFolder = changeFolder;

  function runMove(removeOld) {
    const input = $('#move-target');
    const dir = input ? input.value.trim() : '';
    if (!dir) { B.toast(t('Укажите путь'), t('Введите новую папку моделей.'), 'warn'); return; }
    B.act('/api/move-models', { dir: dir, remove_old: removeOld })
      .then(() => {
        models.moveActive = true;
        moveProgressHtml(t('Перенос начался…'));
      })
      .catch(() => null);
  }

  /* Прогресс переноса берётся из снимка (`moves`): панель пишет туда
     счётчики файлов и байт, обманывать пользователя нечем. */
  function moveProgressHtml(phase, detail) {
    const m = state.moves || {};
    const pct = m.total ? clamp(Math.round(100 * m.got / m.total), 0, 100) : 0;
    B.setModalBusy(true);
    B.setModalActions([{ label: t('Идёт перенос…'), className: 'primary', disabled: true }]);
    B.setModalBody('<p>' + B.esc(t('Перенос папки моделей нельзя отменить на последних секундах.')) + '</p>' +
      '<div class="progress-panel"><div class="progress-top"><span>' + B.esc(m.message || phase) + '</span>' +
      '<span class="mono">' + (m.total ? pct + '%' : m.done_files + '/' + m.total_files) + '</span></div>' +
      '<div class="bar"><i style="width:' + pct + '%"></i></div>' +
      '<div class="progress-note">' + B.esc(t('Старые файлы удаляются только после записи настроек.')) + '</div></div>');
  }

  /* Перенос живёт в снимке, поэтому за его финалом следим на каждом рендере,
     в каком бы разделе ни находился пользователь. */
  let movesWasActive = false;
  function watchMoves() {
    const m = state.moves || {};
    if (m.active && !movesWasActive && !models.moveActive) models.moveActive = true;
    if (m.active) {
      movesWasActive = true;
      if (models.moveActive) moveProgressHtml(t('Перенос…'));
      return;
    }
    if (!movesWasActive) return;
    movesWasActive = false;
    if (!models.moveActive) return;   // финал чужого запуска (другая вкладка) — не наш разговор
    models.moveActive = false;
    if (m.error) {
      B.setModalBusy(false);
      B.setModalBody('<p>' + B.esc(t('Перенос не завершился.')) + '</p><p class="set-note">' + B.esc(m.error) + '</p>');
      B.setModalActions([{ label: t('Закрыть'), className: 'primary', onClick: () => B.closeModal() }]);
      B.toast(t('Перенос не удался'), m.error, 'err');
    } else {
      B.setModalBusy(false);
      B.setModalActions([{ label: t('Готово'), className: 'primary', onClick: () => B.closeModal() }]);
      B.toast(t('Папка моделей перенесена'), state.modelsDir, 'ok');
      models.instSig = ''; models.compactSig = '';
    }
  }

  function renderAll() {
    /* Прокрутка держится якорем: что человек видел на экране, то и остаётся.
       Старт/финиш скачки меняет карточку «Загрузки», подсказки и строки
       каталога — оценивать «на сколько сдвинулось» по высоте карточки
       ненадёжно, поэтому после пересборки возвращаем на место конкретный
       элемент: видимую строку каталога (она выживает даже при пересборке
       списка), а если каталога в кадре нет — любой доживший узел в кадре. */
    const pinned = !$('#view-models').hidden && window.scrollY > 60;
    let anchor = null, top0 = 0, node = null, nodeTop = 0;
    if (pinned) {
      for (let i = 0; i < catRows().length; i++) {
        const r = catRows()[i];
        const rc = r.getBoundingClientRect();
        if (rc.bottom > 40 && rc.top < window.innerHeight - 40) { anchor = r; top0 = rc.top; break; }
      }
      if (!anchor) {
        node = document.elementFromPoint(Math.round(window.innerWidth / 2), Math.round(window.innerHeight * 0.35));
        nodeTop = node ? node.getBoundingClientRect().top : 0;
      }
    }
    renderHeader();
    renderDownloads();
    renderRecommendations();
    renderCatalog();
    updateCatalogProgress();
    renderInstalled();
    finishToasts(state.downloads);
    if (!pinned) return;
    let want = null;
    if (anchor) {
      const file = anchor.dataset.file;
      const again = catRows().filter(r => r.dataset.file === file)[0];
      if (again) want = again.getBoundingClientRect().top - top0;
    } else if (node && node.isConnected) {
      want = node.getBoundingClientRect().top - nodeTop;
    }
    if (want && Math.abs(want) > 2) window.scrollTo({ top: window.scrollY + want, behavior: 'instant' });
  }
  function catRows() { return $$('#cat-list .pack-row[data-file]'); }

  /* Кнопка-прогресс в строке каталога: число обновляем на месте, не трогая
     остальной список (см. сигнатуру renderCatalog). */
  function updateCatalogProgress() {
    state.downloads.filter(live).forEach(d => {
      const row = catRows().filter(r => r.dataset.file === d.file)[0]; if (!row) return;
      const b = $('.pack-actions button', row);
      if (!b || !b.disabled) return;
      const pct = clamp(Math.round(d.doneBytes / d.total * 100), 0, 100) + '%';
      if (b.textContent.trim() !== pct)
        b.innerHTML = '<span class="spinner" aria-hidden="true"></span>' + pct;
    });
  }
  models.renderAll = renderAll;

  B.initModels = function () {
    const fam = $('#cat-family');
    const families = B.familyList().sort((a, b) => a.name.localeCompare(b.name, 'ru'));
    if (fam) fam.innerHTML = '<option value="all">' + B.esc(t('Все семейства · {0}', String(families.length))) + '</option>' + families.map(f =>
      '<option value="' + B.esc(f.base) + '">' + B.esc(f.name) + ' · ' + f.count + '</option>').join('');

    let catTimer;
    $('#cat-search').addEventListener('input', e => {
      clearTimeout(catTimer);
      catTimer = setTimeout(() => { state.catalog.query = e.target.value; state.catalog.shut.clear(); renderCatalog(); }, 160);
    });
    $('#cat-family').addEventListener('change', e => { state.catalog.family = e.target.value; renderCatalog(); });
    $('#cat-sort').addEventListener('change', e => { state.catalog.sort = e.target.value; renderCatalog(); });
    $('#cat-kind').addEventListener('click', e => {
      const b = e.target.closest('[data-kind]'); if (!b) return;
      state.catalog.kind = b.dataset.kind;
      $$('#cat-kind [role="radio"]').forEach(x => {
        const on = x === b; x.classList.toggle('is-on', on); x.setAttribute('aria-checked', String(on));
      });
      renderCatalog();
    });
    $('#cat-list').addEventListener('click', e => {
      const d = e.target.closest('[data-download]'); if (d) { startDownload(d.dataset.download); return; }
      const c = e.target.closest('[data-choose]'); if (c) {
        chooseAndLaunch(c.dataset.choose);
      }
    });
    $('#cat-recs').addEventListener('click', e => {
      const mode = e.target.closest('[data-rec-mode]');
      if (mode) {
        state.recCfg.mode = mode.dataset.recMode;
        renderRecommendations();
        return;
      }
      const d = e.target.closest('[data-download]'); if (d) { startDownload(d.dataset.download); return; }
      const c = e.target.closest('[data-choose]'); if (c) chooseAndLaunch(c.dataset.choose);
    });
    $('#cat-recs').addEventListener('change', e => {
      if (e.target.id === 'rec-vram') { state.recCfg.vram = Number(e.target.value); renderRecommendations(); }
      else if (e.target.id === 'rec-ram') { state.recCfg.ram = Number(e.target.value); renderRecommendations(); }
    });
    /* Состояние семей ведётся прослушивателем toggle. Событие НЕ всплывает:
       слушать надо фазой захвата, иначе запись о раскрытой семье теряется,
       и любая пересборка списка (старт/отмена закачки) захлопывает семьи и
       сбрасывает прокрутку — на глаз это выглядит как перезагрузка страницы. */
    $('#cat-list').addEventListener('toggle', e => {
      const g = e.target.closest('[data-family]');
      if (!g || !g.isConnected) return;
      const base = g.dataset.family;
      if (g.open) { state.catalog.open.add(base); state.catalog.shut.delete(base); }
      else { state.catalog.open.delete(base); state.catalog.shut.add(base); }
    }, true);
    $('#dl-list').addEventListener('click', e => {
      const row = e.target.closest('.dl-row'); if (!row) return;
      const btn = e.target.closest('[data-dl-action]'); if (!btn) return;
      const d = state.downloads.find(x => x.file === row.dataset.id); if (!d) return;
      if (btn.dataset.dlAction === 'toggle') dlToggle(d);
      else cancelDownload(d);
    });
    $('#dl-stop-all').addEventListener('click', () => {
      const running = state.downloads.filter(live);
      if (!running.length) return;
      B.openModal({
        eyebrow: t('Загрузки'), title: t('Остановить все загрузки?'),
        body: '<p>' + B.esc(t('Будут остановлены {0} {1}. Скачанное удалится; докачать с того же места не выйдет.',
          [running.length, plural(running.length)])) + '</p>',
        actions: [{ label: t('Назад'), className: 'subtle', onClick: () => B.closeModal() },
          { label: t('Остановить все'), className: 'danger', icon: 'i-stop', onClick: () => {
            B.closeModal();
            B.act('/api/stop-download', {})
              .then(r => B.toast(t('Загрузки остановлены'), (r && r.message) || t('Скачанное удалено.'), 'info'))
              .catch(() => null);
          } }]
      });
    });
    const muBtn = $('#mu-btn');
    if (muBtn) muBtn.addEventListener('click', () => {
      if (models.busyAct) return;
      models.busyAct = true;
      muBtn.disabled = true;
      B.act('/api/models-check', {})
        .then(r => B.toast(t('Сверка паков'), (r && r.message) || '', 'ok'))
        .catch(() => null)
        .then(() => { models.busyAct = false; muBtn.disabled = false; });
    });

    $('#installed-list').addEventListener('click', e => {
      const row = e.target.closest('[data-file]'), b = e.target.closest('[data-inst-action]');
      if (!row || !b) return;
      const file = row.dataset.file;
      const act = b.dataset.instAction;
      if (act === 'launch') chooseAndLaunch(file);
      else if (act === 'resume') startDownload(file);
      else if (act === 'locate') locate(file);
      else askDelete(file);
    });
    $('#open-folder-btn').addEventListener('click', openFolder);
    $('#change-folder-btn').addEventListener('click', changeFolder);
    const folderEdit = $('#folder-edit');
    if (folderEdit) folderEdit.addEventListener('click', changeFolder);

    const tablist = document.querySelector('.tabs[role="tablist"]');
    if (tablist) tablist.addEventListener('click', e => {
      const tab = e.target.closest('[role="tab"]');
      if (tab) selectTab(tab.dataset.mtab);
    });
    selectTab(state.modelTab || 'catalog');

    models.renderInstalled = renderInstalled;
    models.renderDownloads = renderDownloads;
    models.renderCatalog = renderCatalog;
    models.renderRecommendations = renderRecommendations;
    models.startDownload = startDownload;
    renderAll();

    // каждый снимок (1 Гц) обновляет раздел, даже когда панель открыта на другом экране:
    // заголовку статистики и финалу переноса видно всегда, карточкам — только свои
    B.onShown(view => {
      watchMoves();
      if (view === 'models') renderAll();
    });
  };
})();
