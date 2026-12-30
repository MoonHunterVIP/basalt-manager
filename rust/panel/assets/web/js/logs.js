/* ==========================================================================
   Журнал.

   Единственный источник — поле `log` снимка: панель отдаёт хвост файла
   <папка состояния>/server.log (см. `state::log_tail`). Временных меток движок
   в файл не пишет, поэтому время здесь не показывается: своя колонка была бы
   выдумкой. Уровень тоже берётся из вывода, а не из фантазии интерфейса.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state } = B;

  const logs = B.logs = { raw: null, lines: [], errors: 0, warns: 0, query: '', level: 'all', follow: true };

  /* Движок ставит «error:» и «warning:» сразу после метки процесса. Строки
     вида «… end=error» — исход проблемы уже написан отдельной строкой, поэтому
     здесь это предупреждение, а не вторая ошибка. */
  function levelOf(line) {
    const m = /^\[[^\]]+\]\s*(fatal|error|warning|warn)\b/i.exec(line);
    if (m) {
      const w = m[1].toLowerCase();
      return (w === 'fatal' || w === 'error') ? 'error' : 'warn';
    }
    return /\bend=error\b/i.test(line) ? 'warn' : 'info';
  }
  /* Подпись уровня в колонке журнала: короткая (колонка узкая), ключи словаря —
     те же слова. Перевод берётся при отрисовке: в момент загрузки модуля
     словарь языка ещё не поднят, поэтому это функция, а не карта-константа. */
  function lvlLabel(level) {
    if (level === 'warn') return t('ПРЕД.');
    if (level === 'error') return t('ОШИБ.');
    return t('ИНФО');
  }

  function parse() {
    logs.lines = (state.log || '').split('\n')
      .filter(line => line.trim() !== '')
      .map(line => ({ text: line, level: levelOf(line) }));
    logs.errors = logs.lines.filter(l => l.level === 'error').length;
    logs.warns = logs.lines.filter(l => l.level === 'warn').length;
  }

  function matches(item) {
    if (logs.level !== 'all' && item.level !== logs.level) return false;
    if (!logs.query) return true;
    return item.text.toLowerCase().indexOf(logs.query.toLowerCase()) >= 0;
  }

  function rowHtml(item) {
    return '<div class="log-line ' + item.level + '">' +
      '<span class="log-lvl ' + item.level + '">' + B.esc(lvlLabel(item.level)) + '</span>' +
      '<span class="log-msg">' + B.esc(item.text) + '</span></div>';
  }

  /* Перерисовка только когда изменился сам хвост: снимок приходит раз в секунду,
     а журнал молчит большую часть времени. `force` нужен фильтрам. */
  function render(force) {
    const term = $('#log-term');
    if (!term) { logs.raw = state.log || ''; parse(); return; }
    const raw = state.log || '';
    if (raw !== logs.raw || force) {
      logs.raw = raw;
      parse();
      // без «следить» держим то же расстояние от конца, иначе строки прыгают
      const fromBottom = logs.follow ? 0 : term.scrollHeight - term.scrollTop;
      const visible = logs.lines.filter(matches);
      term.innerHTML = visible.length
        ? visible.map(rowHtml).join('')
        : '<div class="log-empty">' + B.esc(logs.lines.length
          ? t('Под текущий фильтр нет ни одной строки.')
          : t('Журнал пуст — запустите сервер, чтобы увидеть вывод.')) + '</div>';
      if (logs.follow) term.scrollTop = term.scrollHeight;
      else term.scrollTop = Math.max(0, term.scrollHeight - fromBottom);
    }
    updateStats();
  }

  function updateStats() {
    $('#log-count').textContent = B.fmtInt(logs.lines.length);
    $('#log-errors').textContent = B.fmtInt(logs.errors);
    $('#log-warns').textContent = t('предупреждений: {0}', logs.warns);
    const file = $('#log-file');
    if (file) file.textContent = (state.stateDir ? state.stateDir + '/' : '') + 'server.log';
    const live = $('#log-live');
    if (live) {
      const dot = $('.dot', live);
      if (dot) dot.classList.toggle('ok', !!state.running);
      const label = $('span', live);
      if (label) label.textContent = state.running ? t('Сервер работает') : t('Сервер остановлен');
    }
  }
  function t(key) { return B.t.apply(null, arguments); }

  logs.render = render;

  /* ------------------------------ органы ------------------------------ */
  B.initLogs = function () {
    let timer;
    $('#log-search').addEventListener('input', e => {
      clearTimeout(timer);
      timer = setTimeout(() => { logs.query = e.target.value.trim(); render(true); }, 160);
    });
    $('#log-level').addEventListener('click', e => {
      const b = e.target.closest('[data-level]');
      if (!b) return;
      logs.level = b.dataset.level;
      $$('#log-level [role="radio"]').forEach(x => {
        const on = x === b;
        x.classList.toggle('is-on', on);
        x.setAttribute('aria-checked', String(on));
      });
      render(true);
    });
    $('#log-follow').addEventListener('change', e => {
      logs.follow = e.target.checked;
      if (logs.follow) { const term = $('#log-term'); term.scrollTop = term.scrollHeight; }
    });
    $('#log-copy').addEventListener('click', () => {
      const lines = logs.lines.filter(matches).map(x => x.text);
      if (!lines.length) {
        B.toast(t('Копировать нечего'), t('В журнале нет строк под текущий фильтр.'), 'info');
        return;
      }
      B.copyText(lines.join('\n')).then(() => {
        B.toast(t('Скопировано'), t('{0} {1} в буфере обмена.', B.fmtInt(lines.length),
          B.plural(lines.length, 'строка', 'строки', 'строк')), 'ok');
      }, () => B.toast(t('Не удалось скопировать'), t('Браузер не дал доступ к буферу обмена.'), 'err'));
    });
    $('#log-clear').addEventListener('click', () => {
      B.openModal({
        eyebrow: t('Журнал'),
        title: t('Очистить журнал?'),
        body: '<p>' + t('Будет удалён файл журнала — сейчас в нём последние {0} {1}.',
          B.fmtInt(logs.lines.length), B.plural(logs.lines.length, 'строка', 'строки', 'строк')) + '</p>' +
          '<div class="alert info"><svg class="ic"><use href="#i-info"/></svg><div>' +
          t('Сервер при следующем сообщении создаст файл заново, текущий вывод процесса не прерывается.') +
          '</div></div>',
        actions: [
          { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
          {
            label: t('Очистить'), className: 'primary danger', icon: 'i-trash', onClick: () => {
              B.act('/api/clear-log', {}).then(() => {
                B.closeModal();
                logs.raw = null;
                render(true);
              }, () => B.closeModal());
            }
          }
        ]
      });
    });
    // пользователь уscrollил вверх — слежение выключается само
    $('#log-term').addEventListener('scroll', () => {
      const term = $('#log-term');
      const nearBottom = term.scrollHeight - term.scrollTop - term.clientHeight < 36;
      if (!nearBottom && logs.follow) {
        logs.follow = false;
        $('#log-follow').checked = false;
      }
    });

    B.onShown(view => { if (view === 'log') render(); });
    render(true);
  };
})();
