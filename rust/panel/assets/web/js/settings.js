/* ==========================================================================
   Настройки: интерфейс, движок, архивы версий, папки и обновления.

   Раздел ничего не «симулирует». Права на запись у панели:
     POST /api/update-check, /api/update, /api/auto-update-check — движок;
     POST /api/versions, /api/version-switch, /api/version-delete,
          /api/version-delete-all — архивы версий на диске;
     POST /api/manager-update-check, /api/manager-update,
          /api/manager-update-apply, /api/manager-auto-update-check — сама панель;
     POST /api/paths, /api/move-models — папки; /api/shortcut — ярлык;
     POST /api/window-close — поведение закрытия окна.
   Ход долгих операций приходит из снимка (`update`, `versions.op`, `moves`),
   поэтому прогресс честный: панель знает байты и фазу, интерфейс их только
   показывает. Язык и тема — единственные настройки вне панели: язык сохраняет
   сам сервер при открытии страницы (?lang=), тема живёт в localStorage.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state } = B;

  const settings = B.settings = {
    /* список релизов с GitHub: null — ещё не запрашивали (кэш панели — 6 часов) */
    avail: null, availBusy: false, storeSel: null, availSel: null,
    storeSig: null, availSig: null, query: '',
  };
  function t(key) { return B.t.apply(null, arguments); }

  /* «Проверено 4 мин назад» — панель отдаёт unix-время последней проверки. */
  function ago(ts) {
    if (!ts) return '';
    const min = Math.round((Date.now() / 1000 - ts) / 60);
    if (min < 1) return t('только что');
    if (min < 60) return t('{0} мин назад', B.fmtInt(min));
    return t('{0} ч назад', B.fmtInt(Math.round(min / 60)));
  }
  /* Фазы операций движка: их называет панель (download/extract/swap/env). */
  function phaseRu(phase) {
    const map = {
      download: t('скачивание архива'), extract: t('распаковка'),
      swap: t('замена движка'), env: t('обновление окружения'),
    };
    return map[phase] || t('операция');
  }
  function percent(got, total) { return total ? Math.round(100 * (got || 0) / total) : 0; }
  function fileOf(p) { return p ? String(p).split(/[\\/]/).pop() : ''; }

  /* ---------- тосты об операциях: одно сообщение = один тост ----------
     Снимок приходит каждую секунду, поэтому без «уже показали» каждый тост
     повторялся бы десятки раз. */
  const shown = {};
  function once(key, text, kind) {
    if (!text || shown[key] === text) return;
    shown[key] = text;
    B.toast(kind === 'err' ? t('Не получилось') : t('Готово'), text, kind);
  }

  /* ================= вкладки разделов ================= */
  function selectTab(tab, flash) {
    if (!tab) return;
    if (settings.query) clearSearch();
    $$('#set-tabs [role="tab"]').forEach(el => {
      const on = el === tab;
      el.classList.toggle('is-active', on);
      el.setAttribute('aria-selected', String(on));
      el.tabIndex = on ? 0 : -1;
    });
    $$('#set-panels > .set-panel').forEach(p => { p.hidden = p.id !== tab.dataset.panel; });
    if (flash) {
      const panel = $('#' + tab.dataset.panel);
      const row = panel && $('.set-row', panel);
      if (row) flashRow(row);
    }
    if (tab.dataset.panel === 'sp-engine') loadVersions(false);
  }
  /* Вкладки нужны «снаружи» для восстановления интерфейса после смены языка:
     страница перезагружается, и раздел настроек должен открыться той же
     вкладкой, на которой пользователь стоял. */
  settings.currentPanel = function () {
    const el = $('#set-tabs [role="tab"].is-active');
    return el ? el.dataset.panel : null;
  };
  settings.openPanel = function (id) {
    const tab = $('#set-tabs [data-panel="' + id + '"]');
    if (tab) selectTab(tab);
  };
  function flashRow(row) {
    row.classList.remove('is-flash');
    void row.offsetWidth;
    row.classList.add('is-flash');
    setTimeout(() => row.classList.remove('is-flash'), 1500);
  }
  settings.flashRow = flashRow;

  /* ================= сквозной поиск по настройкам =================
     Ищем и по самому разделу, и по связанным контролам других разделов
     (сеть и ключ живут на странице «API»), чтобы запрос «ключ» что-то находил. */
  function allRows() { return $$('.set-row'); }
  function ownerView(row) {
    const view = row.closest('.view');
    return view ? view.dataset.view : null;
  }
  function panelName(row) {
    const panel = row.closest('.set-panel');
    const tab = panel && $('#set-tabs [data-panel="' + panel.id + '"]');
    if (tab) return tab.querySelector('span').textContent.trim();
    const view = ownerView(row);
    return (view && B.VIEW_META[view] && B.t(B.VIEW_META[view].title)) || t('Настройки');
  }
  function rowTitle(row) {
    const el = $('.set-title', row);
    if (!el) return t('Настройка');
    const clone = el.cloneNode(true);
    // пилюли и бейджи («выключен», «домашняя сеть») — не часть названия настройки
    $$('.pill, .badge', clone).forEach(node => node.remove());
    return clone.textContent.replace(/\s+/g, ' ').trim() || t('Настройка');
  }
  function rowDesc(row) {
    const d = $('.set-desc', row);
    return d ? d.textContent.replace(/\s+/g, ' ').trim() : '';
  }
  /* Русский морфологически богатый: «обновление» должно находить «обновления».
     Полные формы слова задаёт автор строки через data-search. */
  function wordForms(word) {
    const out = [word];
    for (let cut = 1; cut <= 2; cut++) if (word.length - cut >= 4) out.push(word.slice(0, -cut));
    return out;
  }
  function matches(row, q) {
    const words = ((row.dataset.search || '') + ' ' + rowTitle(row) + ' ' + rowDesc(row))
      .toLowerCase().split(/[^a-zа-яё0-9-]+/).filter(Boolean);
    return q.toLowerCase().split(/\s+/).filter(Boolean).every(term => {
      const forms = wordForms(term);
      // совпадение по началу слова: «обновл» ловит «обновлении», «ключ» не ловит «переключении»
      return words.some(word => forms.some(f => word.indexOf(f) === 0));
    });
  }
  function renderResults(q) {
    const hit = allRows().filter(r => matches(r, q));
    $('#set-results-count').textContent = B.fmtInt(hit.length);
    $('#set-empty').hidden = hit.length !== 0;
    $('#set-results-list').hidden = hit.length === 0;
    $('#set-results-list').innerHTML = hit.map(r => {
      const where = panelName(r), desc = rowDesc(r);
      return '<button class="result-row" type="button" data-result-row="' + B.esc(rowTitle(r)) + '">' +
        '<span class="result-title">' + B.esc(rowTitle(r)) + '</span>' +
        '<span class="result-desc">' + B.esc(where + (desc ? ' · ' + desc : '')) + '</span>' +
        '</button>';
    }).join('');
  }
  function clearSearch() {
    settings.query = '';
    $('#set-search').value = '';
    $('#set-clear').hidden = true;
    $('#set-results').hidden = true;
    $('#set-panels').hidden = false;
    allRows().forEach(r => { r.style.display = ''; });
  }
  function showResults(q) {
    settings.query = q;
    $('#set-clear').hidden = false;
    $('#set-panels').hidden = true;
    $('#set-results').hidden = false;
    renderResults(q);
  }

  /* ================= движок ================= */
  function engineUpToDate() {
    const v = state.engine.version, latest = state.engine.latest;
    return !!v && !!latest && v === latest;
  }
  function busyOp() {
    const upd = state.update || {};
    return !!(upd.active || upd.checking);
  }

  function renderEngine() {
    const upd = state.update || {}, fork = state.fork || {};
    const dot = $('#st-engine .tab-dot');
    // точка на вкладке — только когда панель уже знает про новый релиз
    if (dot) dot.hidden = !upd.available;

    $('#eng-cur-ver').textContent = state.engine.version || t('движок не установлен');
    const pill = $('#eng-cur-pill');
    // пилюля — про процесс, а не про файл на диске: версия есть всегда, запуск нет
    pill.className = 'pill ' + (state.loading ? 'warn-soft' : state.server.running ? 'ok' : 'neutral');
    pill.innerHTML = '<i class="dot"></i> ' + B.esc(
      state.loading ? t('загружает модель') : state.server.running ? t('сервер работает') : t('сервер остановлен'));

    const badge = $('#eng-fork-badge');
    badge.hidden = !fork.fork_name;
    badge.textContent = fork.fork_name
      ? fork.fork_name + (fork.cc ? ' · sm_' + String(fork.cc).replace('.', '') : '') : '';

    $('#eng-latest-ver').textContent = upd.latest || t('—');
    const lp = $('#eng-latest-pill');
    if (upd.checking) { lp.className = 'pill neutral'; lp.innerHTML = '<i class="dot"></i> ' + B.esc(t('проверяю…')); }
    else if (upd.error) { lp.className = 'pill bad'; lp.innerHTML = '<i class="dot"></i> ' + B.esc(t('ошибка проверки')); }
    else if (upd.available) { lp.className = 'pill warn-soft'; lp.innerHTML = '<i class="dot"></i> ' + B.esc(t('есть обновление')); }
    else if (upd.latest) { lp.className = 'pill ok'; lp.innerHTML = '<i class="dot"></i> ' + B.esc(t('актуально')); }
    else { lp.className = 'pill neutral'; lp.innerHTML = '<i class="dot"></i> ' + B.esc(t('нет данных')); }

    const note = $('#eng-check-note');
    if (upd.checking) note.textContent = t('Спрашиваем релизы на GitHub…');
    else if (upd.error) note.textContent = t('Последняя проверка не удалась: {0}', upd.error);
    else if (upd.checked) {
      // панель сверяет сборку с релизами форка: чужую сборку она не предлагает «обновить» молча
      const unknown = upd.unknown_build && state.engine.version
        ? ' · ' + t('установленная сборка не совпадает с релизами форка') : '';
      note.textContent = t('Проверено {0} · релизы {1}', ago(upd.checked), upd.repo || 'GitHub') + unknown;
    }
    else note.textContent = t('Об обновлениях движка ещё не спрашивали.');

    const btn = $('#upd-btn');
    if (!upd.latest) {
      btn.disabled = true;
      btn.textContent = t('Сначала проверить релизы');
    } else if (!state.engine.version) {
      btn.disabled = busyOp();
      btn.textContent = t('Установить {0}', upd.latest);
    } else if (engineUpToDate()) {
      btn.disabled = true;
      btn.textContent = t('Установлена актуальная версия');
    } else {
      btn.disabled = busyOp();
      btn.textContent = t('Обновить до {0}', upd.latest);
    }
    btn.hidden = busyOp();
    $('#upd-check').disabled = busyOp();
    $('#upd-auto-sw').setAttribute('aria-checked', String(!!state.engine.auto));

    const prog = $('#upd-progress');
    const show = upd.active || upd.checking;
    prog.hidden = !show;
    if (show) {
      if (upd.active) {
        const p = percent(upd.got, upd.total);
        $('#upd-phase').textContent = phaseRu(upd.phase) + (upd.total
          ? ' · ' + B.fmtBytes(upd.got) + ' / ' + B.fmtBytes(upd.total) : '…');
        $('#upd-percent').textContent = p + '%';
        $('#upd-bar').style.width = p + '%';
      } else {
        $('#upd-phase').textContent = t('запрашиваем список релизов…');
        $('#upd-percent').textContent = '';
        $('#upd-bar').style.width = '0%';
      }
    }
    if (upd.done) once('upd-msg', t(upd.message), 'ok');
    if (upd.error) once('upd-err', t('Обновление движка не удалось: {0}', upd.error), 'err');
    if (upd.notify) {
      const n = upd.notify;
      once('upd-notify', typeof n === 'object'
        ? t('Форк для вашей видеокарты — {0}; доступны релизы {1}', n.fork || n.fork_name || '', upd.latest || '—')
        : String(n), 'warn');
    }
  }
  settings.renderEngine = renderEngine;

  function askEngineUpdate() {
    const target = state.update.latest;
    if (!target || busyOp()) return;
    const running = !!state.server.running;
    B.openModal({
      eyebrow: t('Движок Basalt'),
      title: state.engine.version
        ? t('Обновить {0} до {1}', state.engine.version, target)
        : t('Установить движок {0}', target),
      wide: true,
      body: '<p>' + t('Релиз скачивается в хранилище версий, пока сервер работает. Остановится только замена файлов — несколько секунд.') + '</p>' +
        '<ul class="plan-list">' +
        '<li><svg class="ic"><use href="#i-download"/></svg><span>' + t('Архив {0}', target) + '</span></li>' +
        '<li><svg class="ic"><use href="#i-shield"/></svg><span>' + t('На диске хранится не больше трёх версий этого форка: откат доступен, пока архив на месте.') + '</span></li>' +
        (running
          ? '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' + t('Модель сейчас отвечает на запросы — на время замены файлов они прервутся.') + '</span></li>'
          : '<li><svg class="ic"><use href="#i-check"/></svg><span>' + t('Сервер остановлен — прерывать нечего.') + '</span></li>') +
        '</ul>',
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Скачать и установить'), className: 'primary', icon: 'i-download',
          onClick: () => {
            B.setModalBusy(true);
            B.act('/api/update', {}).then(res => {
              B.closeModal();
              settings.wasRunning = running;
              B.toast(t('Обновление началось'), t((res && res.message) || 'Скачиваем релиз.'), 'info');
            }, () => B.closeModal());
          }
        }
      ]
    });
  }

  /* После замены файлов сервер остановлен: модель запускаем тем же пультом,
     если она работала до обновления. */
  function watchEngineDone() {
    const upd = state.update || {};
    if (!upd.done || upd.active) return;
    if (settings.wasRunning && !state.server.running && state.installed.length) {
      settings.wasRunning = false;
      B.toast(t('Движок обновлён'), t('Модель не запущена — нажмите «Запустить модель» или воспользуйтесь пультом.'), 'ok', {
        actions: [{ label: t('Запустить модель'), onClick: () => B.launch.apply() }]
      });
    }
  }

  /* ================= архивы версий ================= */
  function storeRows() { return (state.versions && state.versions.store) || []; }
  function opRunning() { return !!(state.versions && state.versions.op && state.versions.op.active); }

  function loadVersions(force) {
    if (settings.availBusy) return Promise.resolve();
    settings.availBusy = true;
    return B.post('/api/versions', { force: !!force }).then(r => {
      settings.availBusy = false;
      if (r.store) { /* снимок придёт секундой позже, но список нужен сразу */
        state.versions = { store: r.store, op: (state.versions && state.versions.op) || {} };
      }
      settings.avail = r.available || [];
      $('#ver-note').textContent = r.ok
        ? t('Релизов на GitHub: {0} · на диске: {1}', B.fmtInt(settings.avail.length), B.fmtInt(storeRows().length))
        : t(r.message || '');
      renderVersions();
    }, e => {
      settings.availBusy = false;
      settings.avail = settings.avail || [];
      $('#ver-note').textContent = t(e.message);
      renderVersions();
    });
  }
  settings.loadVersions = loadVersions;

  function renderVersions() {
    const store = storeRows(), op = (state.versions && state.versions.op) || {};
    const activeTag = (store.find(r => r.active) || {}).tag || '';
    const installed = (state.update || {}).installed_tag || state.engine.version || '';
    const onDisk = {};
    store.forEach(r => { onDisk[r.tag] = true; });

    /* --- архивы на диске --- */
    const sig = store.map(r => r.tag + (r.active ? 'A' : '') + (r.size || 0)).join('|');
    const storeSel = $('#ver-store-sel');
    if (sig !== settings.storeSig) {
      settings.storeSig = sig;
      B.setOptions(storeSel, store.length
        ? store.map(r => '<option value="' + B.esc(r.tag) + '">' + B.esc(
          r.tag + ' — ' + B.fmtBytes(r.size) + (r.active ? ' · ' + t('активная') : '')) + '</option>').join('')
        : '<option value="">' + B.esc(t('на диске нет архивов')) + '</option>');
    }
    if (!store.some(r => r.tag === settings.storeSel))
      settings.storeSel = activeTag || (store[0] && store[0].tag) || null;
    if (settings.storeSel && storeSel.value !== settings.storeSel && document.activeElement !== storeSel) storeSel.value = settings.storeSel;

    const canAct = !!settings.storeSel && !op.active;
    const sw = $('#ver-store-sw'), del = $('#ver-store-del');
    const isActiveSel = settings.storeSel === activeTag;
    sw.disabled = !canAct || isActiveSel;
    sw.title = isActiveSel ? t('Эта версия уже активна') : t('Сделать движок {0} активным', settings.storeSel || '');
    sw.textContent = t('Откатить');
    del.disabled = !canAct;
    // панель разрешает удалить и архив активной версии: движок работает, но откат к ней исчезнет
    del.title = isActiveSel ? t('Это активная версия: откат к ней станет недоступен')
      : t('Удалить архив {0} с диска', settings.storeSel || '');
    $('#ver-del-all').disabled = op.active || !store.length;

    /* --- релизы с GitHub --- */
    const list = settings.avail;
    const asig = list === null ? 'null' : list.map(r => r.tag + (r.has_asset ? 'a' : '') + (r.size || 0)).join('|');
    const availSel = $('#ver-avail-sel');
    if (asig !== settings.availSig) {
      settings.availSig = asig;
      B.setOptions(availSel, list === null
        ? '<option value="">' + B.esc(t('список не загружен')) + '</option>'
        : (list.length
          ? list.map(r => '<option value="' + B.esc(r.tag) + '">' + B.esc(r.tag + ' — ' +
            (r.tag === installed ? t('установлена') : r.has_asset ? B.fmtBytes(r.size) : t('нет архива для этой платформы'))) +
            (onDisk[r.tag] && r.tag !== installed ? ' · ' + t('на диске') : '') + '</option>').join('')
          : '<option value="">' + B.esc(t('релизов нет')) + '</option>'));
    }
    if (list && !list.some(r => r.tag === settings.availSel))
      settings.availSel = (list.some(r => r.tag === installed) && installed) || (list[0] && list[0].tag) || null;
    if (settings.availSel && availSel.value !== settings.availSel) availSel.value = settings.availSel;

    const rel = list && list.find(r => r.tag === settings.availSel);
    const install = $('#ver-install-btn');
    if (!rel) { install.disabled = true; install.textContent = t('Установить'); }
    else if (!rel.has_asset) { install.disabled = true; install.textContent = t('Нет архива для этой платформы'); }
    else if (rel.tag === installed) { install.disabled = true; install.textContent = t('Уже установлена'); }
    else {
      install.disabled = op.active;
      install.textContent = onDisk[rel.tag] ? t('Переключить на {0}', rel.tag) : t('Установить {0}', rel.tag);
    }
    $('#ver-refresh').disabled = settings.availBusy || op.active;
    $('#ver-refresh').innerHTML = '<svg class="ic"><use href="#i-refresh"/></svg> ' +
      B.esc(settings.availBusy ? t('Загружаем…') : t('Обновить список'));
    if (list === null && !settings.availBusy && !$('#ver-note').textContent)
      $('#ver-note').textContent = t('Список релизов подгружается автоматически при открытии раздела.');

    /* --- ход операции и её итог --- */
    const prog = $('#ver-progress');
    prog.hidden = !op.active;
    if (op.active) {
      const p = percent(op.got, op.total);
      $('#ver-phase').textContent = (op.tag ? op.tag + ' · ' : '') + phaseRu(op.phase) +
        (op.total ? ' · ' + p + ' %' : '…');
      $('#ver-percent').textContent = op.total ? p + '%' : '';
      $('#ver-bar').style.width = p + '%';
    }
    if (op.done) once('ver-msg', t(op.message), 'ok');
    if (op.error) once('ver-err', t('Операция с версиями не удалась: {0}', op.error), 'err');
  }
  settings.renderVersions = renderVersions;

  function switchVersion(tag, label) {
    B.act('/api/version-switch', { tag: tag }).then(res => {
      B.closeModal();
      B.toast(label, t((res && res.message) || 'Переключаем версию.'), 'info');
    }, () => B.closeModal());
  }

  /* ================= папки и перенос моделей ================= */
  function renderStorage() {
    $('#sto-models-dir').textContent = state.modelsDir || '—';
    $('#sto-models-dir').title = state.modelsDir || '';
    $('#sto-engine-dir').textContent = state.engineDir || '—';
    $('#sto-engine-dir').title = state.engineDir || '';
    $('#sto-state-dir').textContent = state.stateDir || '—';
    $('#sto-state-dir').title = state.stateDir || '';
    $('#about-engine-dir').textContent = state.engineDir || '—';
    $('#about-models-dir').textContent = state.modelsDir || '—';

    const n = state.installed.length;
    $('#inst-count').textContent = B.fmtInt(n);
    const box = $('#inst-list-compact');
    box.innerHTML = n
      ? '<div class="dl-list">' + state.installed.map(m =>
        '<div class="dl-row"><div class="dl-top"><div><div class="dl-name">' + B.esc(m.name) + '</div>' +
        '<div class="dl-status">' + B.esc(m.human || B.fmtBytes(m.size)) +
        (m.ok === false && m.reason ? ' · ' + B.esc(t(String(m.reason))) : '') + '</div></div>' +
        '<div class="dl-actions">' + (m.running
          ? '<span class="pill ok"><i class="dot"></i> ' + B.esc(t('запущена')) + '</span>' : '') +
        '<button class="btn subtle small" type="button" data-goto="models" data-goto-tab="installed">' +
        B.esc(t('Открыть')) + '</button></div></div></div>').join('') + '</div>'
      : '<p class="dl-empty">' + B.esc(t('Пока нет ни одной модели — скачайте пакет во вкладке «Модели».')) + '</p>';

    const mv = state.moves || {};
    $('#move-progress').hidden = !mv.active;
    if (mv.active) {
      const p = percent(mv.got, mv.total);
      $('#move-phase').textContent = t('копирование файлов {0} из {1}', B.fmtInt(mv.done_files || 0), B.fmtInt(mv.total_files || 0));
      $('#move-percent').textContent = p + '%';
      $('#move-bar').style.width = p + '%';
      $('#move-note').textContent = B.fmtBytes(mv.got) + ' · ' + B.fmtBytes(mv.total);
    }
    if (mv.message) once('move-msg', t(mv.message), 'ok');
    if (mv.error) once('move-err', t('Копирование моделей не удалось: {0}', mv.error), 'err');
  }
  settings.renderStorage = renderStorage;

  function askMoveModels() {
    const hasModels = state.installed.length > 0;
    const body = '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' +
      B.esc(state.modelsDir || '') + '</code></div>' +
      '<div class="field"><label for="move-dir">' + B.esc(t('Новая папка моделей')) + '</label>' +
      '<input class="input mono" id="move-dir" placeholder="' + B.esc(t('/home/user/Basalt/models')) + '" autocomplete="off"></div>' +
      '<p class="hint">' + B.esc(hasModels
        ? t('Модели можно скопировать, чтобы не качать их заново. Старая папка удалится только если в ней не останется других файлов.')
        : t('Установленных моделей нет — менеджер просто переключит путь и создаст папку при необходимости.')) + '</p>';
    const actions = [
      { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
      {
        label: hasModels ? t('Скопировать') : t('Сменить папку'), className: 'subtle',
        onClick: () => startMove(false)
      },
    ];
    if (hasModels) actions.push({ label: t('Скопировать и удалить старые'), className: 'primary', icon: 'i-folder', onClick: () => startMove(true) });
    B.openModal({ eyebrow: t('Хранилище'), title: t('Перенос папки моделей'), wide: true, body: body, actions: actions });
  }
  function startMove(removeOld) {
    const input = $('#move-dir');
    const dir = input ? input.value.trim() : '';
    if (!dir) { input.focus(); B.toast(t('Нужен путь'), t('Укажите путь новой папки.'), 'err'); return; }
    B.setModalBusy(true);
    B.act('/api/move-models', { dir: dir, remove_old: removeOld }).then(res => {
      B.closeModal();
      B.toast(t('Перенос начался'), t((res && res.message) || 'Копируем файлы.'), 'info');
    }, () => B.setModalBusy(false));
  }

  /* ================= обновления самой панели ================= */
  /* Откуда запущена панель: AppImage, установленная копия, сборка из исходников.
     Подпись берётся словарём при отрисовке — при загрузке модуля словарь языка
     ещё не поднят, поэтому это функция, а не карта-константа. */
  function modeLabel(mode) {
    if (mode === 'installed') return t('установленная копия');
    if (mode === 'source') return t('папка проекта');
    return mode || '—'; // AppImage и Windows — имена собственные
  }
  function renderManager() {
    const m = state.manager || {};
    const pill = $('#mgr-state-pill');
    if (m.active) { pill.className = 'pill warn-soft'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('скачивается')); }
    else if (m.checking) { pill.className = 'pill neutral'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('проверяю…')); }
    else if (m.error) { pill.className = 'pill bad'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('ошибка проверки')); }
    else if (m.available) { pill.className = 'pill warn-soft'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('есть обновление {0}', m.latest || '')); }
    else if (m.latest) { pill.className = 'pill ok'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('актуальна')); }
    else { pill.className = 'pill neutral'; pill.innerHTML = '<i class="dot"></i> ' + B.esc(t('ещё не проверялась')); }

    $('#mgr-cur-ver').textContent = m.version || '—';
    $('#mgr-latest-ver').textContent = m.latest
      ? m.latest + (m.checked ? ' · ' + t('проверено {0}', ago(m.checked)) : '')
      : t('ещё не проверялась');
    $('#mgr-file').textContent = fileOf(m.file) || (m.asset && m.asset.name) || '—';
    $('#mgr-mode').textContent = modeLabel(m.mode);
    $('#mgr-desc').textContent = t('Релизы менеджера на GitHub. Новый файл проверяется перед заменой, настройки и модели не меняются.');
    $('#mgr-note').textContent = B.t(m.note || '', m.noteArgs)
      || t('Скачанный файл хранится в единственном экземпляре: архива версий панели нет, откат не предусмотрен.');

    $('#mup-check').disabled = !!m.active || !!m.checking;
    $('#mup-dl').disabled = !!m.active || !!m.checking || !m.available;
    $('#mup-dl').innerHTML = '<svg class="ic"><use href="#i-download"/></svg> ' + B.esc(t('Скачать'));
    $('#mup-apply').disabled = !m.canApply || !!m.active;
    $('#mup-auto-sw').setAttribute('aria-checked', String(!!m.auto));

    const prog = $('#mup-progress');
    const show = !!m.active || !!m.checking;
    prog.hidden = !show;
    if (show) {
      if (m.active) {
        const p = percent(m.got, m.total);
        const what = (m.asset && m.asset.name) || fileOf(m.file);
        $('#mup-phase').textContent = t('скачиваю {0}', what) + (m.total
          ? ' · ' + B.fmtBytes(m.got) + ' / ' + B.fmtBytes(m.total) : '…');
        $('#mup-percent').textContent = p + '%';
        $('#mup-bar').style.width = p + '%';
      } else {
        $('#mup-phase').textContent = t('проверяю обновления менеджера…');
        $('#mup-percent').textContent = '';
        $('#mup-bar').style.width = '0%';
      }
    }
    if (m.done) once('mgr-msg', t(m.message), 'ok');
    if (m.error) once('mgr-err', t('Проверка обновлений менеджера не удалась: {0}', m.error), 'err');
    if (m.notify) once('mgr-notify', t('Доступен новый релиз менеджера {0}.', (m.notify && m.notify.latest) || m.latest || ''), 'warn');
  }
  settings.renderManager = renderManager;

  function managerCheck() {
    B.act('/api/manager-update-check', { force: true }).then(res => {
      const upd = res.update || {};
      const msg = res && res.message ? t(res.message) : t('Установлена актуальная версия.');
      B.toast(upd.available ? t('Есть обновление') : t('Обновлений нет'), msg, upd.available ? 'info' : 'ok');
    }, () => { /* причину показал act */ });
  }
  function managerDownload() {
    const m = state.manager || {};
    B.openModal({
      eyebrow: t('Менеджер'), title: t('Скачать релиз {0}?', m.latest || ''), wide: true,
      body: '<p>' + t('Файл скачается в папку состояния. Пока он не применён, менеджер работает как раньше.') + '</p>' +
        '<ul class="plan-list"><li><svg class="ic"><use href="#i-shield"/></svg><span>' +
        t('Настройки, каталог и модели не меняются.') + '</span></li>' +
        '<li><svg class="ic"><use href="#i-info"/></svg><span>' +
        t('Применение заменит только файл менеджера; модель продолжит работать.') + '</span></li></ul>',
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Скачать'), className: 'primary', icon: 'i-download', onClick: () => {
            B.setModalBusy(true);
            B.act('/api/manager-update', {}).then(res => {
              B.closeModal();
              B.toast(t('Скачивание началось'), t((res && res.message) || 'Скачиваем релиз.'), 'info');
            }, () => B.closeModal());
          }
        }
      ]
    });
  }
  function managerApply() {
    B.openModal({
      eyebrow: t('Менеджер'), title: t('Установить скачанный файл?'), wide: true,
      body: '<p>' + t('Менеджер заменит свой файл и попросит перезапуск. Модель и сервер при этом не останавливаются.') + '</p>' +
        (state.manager.notes ? '<div class="alert info"><svg class="ic"><use href="#i-info"/></svg><div>' +
          B.esc(String(state.manager.notes)).slice(0, 600) + '</div></div>' : ''),
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Установить'), className: 'primary', icon: 'i-check', onClick: () => {
            B.setModalBusy(true);
            B.act('/api/manager-update-apply', {}).then(res => {
              /* «Понятно» вставляется вместо кнопок операции: окно переходит в
                 итоговое состояние, от busy нужно отпустить — иначе guard
                 модальных кнопок не пропустит клик по новой кнопке. */
              B.setModalBusy(false);
              B.setModalBody('<p>' + B.esc(t((res && res.message) || 'Файл заменён. Перезапустите менеджер, чтобы изменения вступили в силу.')) + '</p>');
              B.setModalActions([{ label: t('Понятно'), className: 'primary', onClick: () => B.closeModal() }]);
            }, () => B.closeModal());
          }
        }
      ]
    });
  }

  /* ================= общие настройки ================= */
  function renderGeneral() {
    const win = state.window || {};
    // настройка имеет смысл только там, где есть нативное окно
    $('#row-win-close').hidden = !win.win;
    if (win.win) $('#win-close-sel').value = state.winClose;

    const lnk = $('#lnk-state');
    lnk.className = 'pill ' + (state.shortcut ? 'ok' : 'neutral');
    lnk.innerHTML = '<i class="dot"></i> ' + B.esc(state.shortcut ? t('ярлык создан') : t('ярлыка нет'));
    $('#lnk-btn').textContent = state.shortcut ? t('Убрать ярлык') : t('Создать ярлык');
  }
  settings.renderGeneral = renderGeneral;

  function renderAll() {
    renderGeneral();
    renderEngine();
    renderVersions();
    renderStorage();
    renderManager();
    watchEngineDone();
  }

  /* ================= инициализация ================= */
  B.initSettings = function () {
    renderAll();

    $('#set-tabs').addEventListener('click', e => {
      const tab = e.target.closest('[role="tab"]');
      if (tab) selectTab(tab);
    });
    $('#set-tabs').addEventListener('keydown', e => {
      const tabs = $$('#set-tabs [role="tab"]');
      const at = tabs.indexOf(document.activeElement);
      if (at < 0) return;
      const dir = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1 : 0;
      if (!dir) return;
      e.preventDefault();
      const next = tabs[(at + dir + tabs.length) % tabs.length];
      next.focus();
      selectTab(next);
    });

    let searchTimer;
    $('#set-search').addEventListener('input', e => {
      const q = e.target.value.trim();
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => {
        if (!q) clearSearch(); else showResults(q);
      }, 140);
    });
    $('#set-clear').addEventListener('click', () => { clearSearch(); $('#set-search').focus(); });
    $('#set-results-list').addEventListener('click', e => {
      const btn = e.target.closest('[data-result-row]');
      if (!btn) return;
      const title = btn.dataset.resultRow;
      const row = allRows().find(r => rowTitle(r) === title);
      clearSearch();
      if (!row) return;
      const panel = row.closest('.set-panel');
      if (!panel) {
        // настройка живёт в другом разделе: переходим туда и подсвечиваем строку
        const view = ownerView(row);
        if (view) B.setView(view);
        B.sleep(60).then(() => { row.scrollIntoView({ block: 'center', behavior: 'smooth' }); flashRow(row); });
        return;
      }
      selectTab($('#set-tabs [data-panel="' + panel.id + '"]'));
      row.scrollIntoView({ block: 'center', behavior: 'smooth' });
      flashRow(row);
    });

    /* --- тема: настройка браузера, панель открывают и в браузере, и в окне --- */
    $('#theme-sel').addEventListener('change', e => B.applyTheme(e.target.value));

    /* --- закрытие окна --- */
    $('#win-close-sel').addEventListener('change', e => {
      const mode = e.target.value;
      const previous = state.winClose;
      B.act('/api/window-close', { mode: mode }).then(res => {
        B.toast(t('Настройка сохранена'), t((res && res.message) || 'Поведение закрытия окна обновлено.'), 'ok');
      }, () => { $('#win-close-sel').value = previous; });
    });

    /* --- ярлык в системе --- */
    $('#lnk-btn').addEventListener('click', () => {
      B.act('/api/shortcut', { remove: !!state.shortcut }).then(res => {
        B.toast(state.shortcut ? t('Ярлык убран') : t('Ярлык создан'),
          t((res && res.message) || 'Готово.'), 'ok');
      });
    });

    /* --- движок --- */
    $('#upd-check').addEventListener('click', () => {
      B.act('/api/update-check', { force: true }).then(res => {
        const upd = res.update || {};
        B.toast(upd.available ? t('Есть обновление') : t('Обновлений нет'),
          t((res && res.message) || 'Список релизов обновлён.'), upd.available ? 'info' : 'ok');
      });
    });
    $('#upd-btn').addEventListener('click', askEngineUpdate);
    $('#upd-auto-sw').addEventListener('click', () => {
      const on = !state.engine.auto;
      $('#upd-auto-sw').setAttribute('aria-checked', String(on));
      B.act('/api/auto-update-check', { enabled: on }).then(res => {
        B.toast(t('Проверка при запуске'), t((res && res.message) || 'Настройка сохранена.'), 'ok');
      }, () => $('#upd-auto-sw').setAttribute('aria-checked', String(!on)));
    });

    /* --- архивы версий --- */
    $('#ver-store-sel').addEventListener('change', e => {
      settings.storeSel = e.target.value;
      renderVersions();
    });
    $('#ver-store-sw').addEventListener('click', () => {
      const tag = settings.storeSel;
      if (!tag) return;
      B.openModal({
        eyebrow: t('Хранилище версий'), title: t('Сделать движок {0} активным?', tag), wide: true,
        body: '<ul class="plan-list">' +
          '<li><svg class="ic"><use href="#i-restart"/></svg><span>' + t('Сервер остановится на несколько секунд — файлы движка меняются на месте.') + '</span></li>' +
          '<li><svg class="ic"><use href="#i-check"/></svg><span>' + t('Модели, настройки и API-ключ останутся на месте.') + '</span></li>' +
          '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' + t('Если модели понадобились исправления новой версии, запуск может не удалиться — тогда можно вернуться обратно.') + '</span></li></ul>',
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          { label: t('Откатить'), className: 'danger', icon: 'i-restart', onClick: () => switchVersion(tag, t('Откат')) }
        ]
      });
    });
    $('#ver-store-del').addEventListener('click', () => {
      const tag = settings.storeSel;
      if (!tag) return;
      const row = storeRows().find(r => r.tag === tag) || {};
      B.openModal({
        eyebrow: t('Хранилище версий'), title: t('Удалить архив {0}?', tag),
        body: '<p>' + t('Освободится {0}.', B.fmtBytes(row.size)) + '</p>' +
          (row.active ? '<div class="alert warn"><svg class="ic"><use href="#i-warn"/></svg><div>' +
            t('Это архив активной версии: движок продолжит работать, но откат к ней станет недоступен.') +
            '</div></div>' : ''),
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          {
            label: t('Удалить'), className: 'danger', icon: 'i-trash', onClick: () => {
              B.act('/api/version-delete', { tag: tag }).then(res => {
                B.closeModal();
                B.toast(t('Архив удалён'), t((res && res.message) || 'Файлы версии удалены.'), 'ok');
              }, () => B.closeModal());
            }
          }
        ]
      });
    });
    $('#ver-del-all').addEventListener('click', () => {
      B.openModal({
        eyebrow: t('Хранилище версий'), title: t('Удалить все архивы, кроме активной?'), wide: true,
        body: '<p>' + t('Из хранилища удалятся все архивы этого форка, включая архив активной версии.') + '</p>' +
          '<p>' + t('Файлы работающего движка и модели не затрагиваются — но откатиться будет некуда, пока не скачаете релиз заново.') + '</p>',
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          {
            label: t('Удалить все'), className: 'danger', icon: 'i-trash', onClick: () => {
              B.act('/api/version-delete-all', {}).then(res => {
                B.closeModal();
                B.toast(t('Хранилище очищено'), t((res && res.message) || 'Архивы удалены.'), 'ok');
              }, () => B.closeModal());
            }
          }
        ]
      });
    });
    $('#ver-avail-sel').addEventListener('change', e => {
      settings.availSel = e.target.value;
      renderVersions();
    });
    $('#ver-refresh').addEventListener('click', () => loadVersions(true));
    $('#ver-install-btn').addEventListener('click', () => {
      const tag = settings.availSel;
      if (!tag) return;
      const onDisk = storeRows().some(r => r.tag === tag);
      B.openModal({
        eyebrow: t('Хранилище версий'),
        title: onDisk ? t('Переключить на {0}?', tag) : t('Установить движок {0}?', tag),
        wide: true,
        body: '<ul class="plan-list">' +
          (onDisk
            ? '<li><svg class="ic"><use href="#i-check"/></svg><span>' + t('Архив уже на диске — файлы просто заменятся, качать ничего не нужно.') + '</span></li>'
            : '<li><svg class="ic"><use href="#i-download"/></svg><span>' + t('Релиз скачается с GitHub и попадёт в хранилище версий.') + '</span></li>') +
          '<li><svg class="ic"><use href="#i-restart"/></svg><span>' + t('Сервер остановится на время замены файлов.') + '</span></li></ul>',
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          {
            label: onDisk ? t('Переключить') : t('Установить'), className: 'primary', icon: 'i-download',
            onClick: () => switchVersion(tag, onDisk ? t('Переключение версии') : t('Установка версии'))
          }
        ]
      });
    });

    /* --- хранилище --- */
    $('#folder-edit').addEventListener('click', askMoveModels);

    /* --- обновления менеджера --- */
    $('#mup-check').addEventListener('click', managerCheck);
    $('#mup-dl').addEventListener('click', managerDownload);
    $('#mup-apply').addEventListener('click', managerApply);
    $('#mup-auto-sw').addEventListener('click', () => {
      const on = !state.manager.auto;
      $('#mup-auto-sw').setAttribute('aria-checked', String(on));
      B.act('/api/manager-auto-update-check', { enabled: on }).then(res => {
        B.toast(t('Проверка при запуске'), t((res && res.message) || 'Настройка сохранена.'), 'ok');
      }, () => $('#mup-auto-sw').setAttribute('aria-checked', String(!on)));
    });

    B.onShown(view => {
      if (view !== 'settings') return;
      renderAll();
      if (settings.avail === null) loadVersions(false);
    });
  };
})();
