/* ==========================================================================
   Basalt Manager 2.0 — точка входа.

   Порядок такой: сначала снимок панели (из него берётся язык интерфейса),
   затем словарь языка, и только потом модули — иначе первая отрисовка успела
   бы выйти по-русски даже при выбранном английском.

   Адрес: ?view=main|models|api|log|settings · ?tab=installed · ?theme=dark|light
   Это «глубокие ссылки» из меню трейя и уведомлений. Ещё один параметр —
   ?lang=<код языка>: его запоминает сервер (ui_lang), а страница берёт из него
   язык до первой отрисовки; меняются язык и весь интерфейс целиком, переходом.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $ } = B;
  const q = new URLSearchParams(location.search);

  /* ---------- Аварийная плашка: интерфейс не должен «молча ломаться» ---------- */
  const errors = [];
  function showError(where, message, stack) {
    errors.push(where + ': ' + message + (stack ? '\n' + String(stack).split('\n').slice(0, 3).join('\n') : ''));
    let box = document.getElementById('js-error');
    if (!box) {
      box = document.createElement('div');
      box.id = 'js-error';
      box.className = 'js-error';
      box.setAttribute('role', 'alert');
      box.innerHTML = '<b>' + B.esc(B.t('Ошибка интерфейса')) + '</b><ul></ul>';
      document.body.appendChild(box);
    }
    $('ul', box).innerHTML = errors.map(e => '<li>' + B.esc(e).replace(/\n/g, '<br>') + '</li>').join('');
  }
  window.addEventListener('error', e => showError(B.t('исключение'), e.message, e.error && e.error.stack));
  window.addEventListener('unhandledrejection', e => {
    const r = e.reason;
    showError('promise', (r && r.message) || String(r), r && r.stack);
  });
  B.showError = showError;

  /* ---------- Инициализация ---------- */
  function initModules() {
    B.initCore();          // тема, навигация, модальные окна, ловушки фокуса
    B.map.init();          // карта экспертов: canvas + наблюдатель за размером
    B.initModels();        // каталог, загрузки, установленные модели
    B.initApi();           // сеть, ключ, конфиги клиентов
    B.initLogs();          // журнал движка
    B.initSettings();      // вкладки, поиск, движок, хранилище
    B.initLaunch();        // пульт запуска и общий таймер на 1 Гц
    B.initWizard();        // мастер первого запуска

    /* reset не передаём: мастер сам решает — повторная настройка или
       продолжение с запомненного шага (см. openWizard в wizard.js) */
    $('#open-wizard').addEventListener('click', () => B.wizard.openWizard());

    // Переходы из пустых состояний и подсказок.
    document.addEventListener('click', e => {
      const open = e.target.closest('[data-open-wizard]');
      if (open) { e.preventDefault(); B.wizard.openWizard(); }
    });

    applyQuery();
  }

  /* ---------- Параметры адреса ---------- */
  function applyQuery() {
    const theme = q.get('theme');
    if (theme === 'light' || theme === 'dark') B.applyTheme(theme, { save: false });

    const view = q.get('view');
    if (view && B.VIEW_META[view]) B.setView(view);
    if (q.get('tab') && B.models.selectTab) B.models.selectTab(q.get('tab'));
  }

  /* Возврат «куда смотрели» после перезагрузки страницы при смене языка
     (см. saveResumeState в core.js): раздел, вкладка, незавершённый мастер и
     прокрутка. Ключ одноразовый — стёрт сразу, чтобы не оживать при обычном
     запуске панели или ручной перезагрузке. */
  function restoreResume() {
    let raw = null;
    try {
      raw = localStorage.getItem('basalt.ui-resume');
      if (raw) localStorage.removeItem('basalt.ui-resume');
    } catch (e) { return; }
    if (!raw) return;
    let r = {};
    try { r = JSON.parse(raw) || {}; } catch (e) { return; }
    if (r.view && B.VIEW_META[r.view]) B.setView(r.view);
    if (r.setPanel && B.settings.openPanel) B.settings.openPanel(r.setPanel);
    if (r.modelTab && B.models.selectTab) B.models.selectTab(r.modelTab);
    if (r.wizard && B.wizard.resumeWizard) B.wizard.resumeWizard(r.wizard.step, r.wizard.maxStep);
    if (r.scroll) {
      // снимки дорисовывают разделы ещё пару секунд — подстрахуемся повтором
      window.scrollTo(0, r.scroll);
      B.sleep(350).then(() => window.scrollTo(0, r.scroll));
    }
  }

  /* Язык первой отрисовки: `?lang=` важнее снимка. Снимок панель кэширует в
     фоновом потоке, и он мог быть построен до того, как сервер записал новый
     язык, — страница поднялась бы на старом языке, хотя пользователь только что
     выбрал новый (переключение языка и делает переход на `/?lang=`). */
  const langQ = (code => (code && B.LANGS.some(l => l.code === code) ? code : null))(q.get('lang'));

  /* Первый снимок нужен до инициализации модулей: из него берётся язык, и он
     же заполняет состояние, чтобы первая отрисовка была не пустой. Язык просим
     и у снимка: он кэшируется по языку, и запрос без `?lang=` вернул бы снимок
     прежнего языка (часть подписей панель локализует сама). */
  function boot() {
    B.get('/api/state' + (langQ ? '?lang=' + encodeURIComponent(langQ) : ''))
      .then(snap => {
        B.applySnapshot(snap);
        return B.loadLang(langQ || B.state.lang);
      })
      .then(() => {
        /* Сначала подписи самой разметки: их не рисует ни один модуль, и
           переводятся они словарём (ключ — русская фраза из app.html). */
        B.localizeStatic();
        initModules();
        B.render();
        return B.watch();
      })
      .then(() => {
        /* Первый запуск: панель уже сказала, что движка и моделей нет. Мастер
           открываем после первого снимка — иначе он рисовал бы пустоту.
           Если до этого была смена языка — сначала возвращаем человека туда,
           где он стоял (resume-ключ перекрывает автооткрытие). */
        restoreResume();
        B.wizard.autoOpen();
      })
      .catch(e => {
        /* Панель не ответила: модули всё равно поднимаем, чтобы интерфейс был
           живым, а уведомление о потере связи покажет сам опрос. */
        showError(B.t('запуск'), e.message, e.stack);
        initModules();
        B.watch();
      });
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();
})();
