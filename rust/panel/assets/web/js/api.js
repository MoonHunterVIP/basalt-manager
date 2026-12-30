/* ==========================================================================
   API: сеть, ключ доступа и конфиги клиентских приложений.

   Источник правды — панель: режим доступа и порт лежат в settings.json,
   наличие ключа — в файле ключа, «записан» про конфиг клиента — это признак
   нашего блока в самом файле (см. `clients::state`). Интерфейс ничего не
   «помнит» о записях, а только отправляет команды: `POST /api/net`,
   `POST /api/clients`, `POST /api/client-delete`, `POST /api/client-auto`.
   Сам ключ в снимке не ездит — он приходит по `GET /api/key`, когда
   пользователь просит его показать или скопировать.
   ========================================================================== */
(function () {
  'use strict';
  const B = window.Basalt;
  const { $, $$, state } = B;

  /* Описания карточек: id берём из панели (`clients::CLIENTS`), подпись —
     своя. Пути и признак «записан» приходят из снимка, здесь их нет.
     Функция с вызовами t(), а не карта-константа: модуль поднимается раньше
     словаря, да и инструмент сверки (tools/i18n-scan.py) видит только строки
     внутри вызова перевода. */
  function appDesc(id) {
    const d = {
      aider: t('Парный программист в терминале.'),
      cline: t('Агент VS Code с планом и файлами.'),
      continue: t('Автодополнение и чат в VS Code / JetBrains.'),
      crush: t('TUI-клиент с историей и MCP.'),
      dsh: t('Локальный харнесс с patch-конфигом.'),
      goose: t('Автоматизация и тул-агенты Block.'),
      openclaude: t('Клиент Claude-подобных моделей.'),
      openclaw: t('Лёгкий терминальный чат.'),
      opencode: t('Терминальный агент с несколькими поставщиками.'),
      zed: t('Редактор с агентом и assistant.'),
    };
    return d[id] || '';
  }
  /* Конфиги, которые менеджер пишет целиком (clients::OWNED_CLIENT_APPS). */
  const OWNED = ['goose', 'continue', 'aider', 'dsh'];

  const api = B.api = { cur: null, touched: false, keyText: '', revealed: false, sig: '' };

  /* ---------------- адреса ---------------- */
  /* Адрес берём из снимка: панель сама считает LAN IP и порт. `/v1` — путь
     OpenAI-совместимого API, его добавляют клиенты. */
  function apiUrl(pub) {
    const base = pub ? (state.net.urlLan || state.net.urlLocal) : state.net.urlLocal;
    return (base || 'http://127.0.0.1:' + state.net.port) + '/v1';
  }
  function hostPort(pub) {
    const base = pub ? (state.net.lanIp || '127.0.0.1') : '127.0.0.1';
    return base + ':' + state.net.port;
  }

  /* ---------------- контролы: текущее и сохранённое ---------------- */
  function saved() { return state.net.saved; }
  function cur() {
    if (!api.touched) api.cur = { pub: saved().pub, port: saved().port, keyOn: saved().keyOn };
    return api.cur;
  }

  /* ---------------- карточки клиентов ---------------- */
  function clients() { return Array.isArray(state.clients) ? state.clients : []; }

  function renderClients() {
    const box = $('#client-grid');
    if (!box) return;
    const list = clients();
    const sig = list.map(c => c.id + (c.written ? 'w' : '-') + c.where + c.target).join('|') +
      '|' + state.net.port + state.net.pub + state.net.keyOn;
    if (sig === api.sig) return;
    api.sig = sig;
    if (!list.length) {
      box.innerHTML = '<p class="dl-empty">' + B.esc(t('Панель не вернула список приложений.')) + '</p>';
      return;
    }
    box.innerHTML = list.map(c => {
      const desc = appDesc(c.id);
      const plate = B.LOGO_PLATE[c.id] || 'light';
      const logo = B.LOGOS[c.id]
        ? '<img src="' + B.LOGOS[c.id] + '" alt="' + B.esc(t('Логотип {0}', c.name)) + '">'
        : '<span aria-hidden="true">' + B.esc(c.name.slice(0, 2)) + '</span>';
      return '<article class="client-card' + (c.written ? ' is-written' : '') + '" data-client="' + c.id + '">' +
        '<div class="client-head"><span class="client-logo' +
        (B.LOGOS[c.id] && plate !== 'none' ? ' plate-' + plate : '') + '">' + logo + '</span><div>' +
        '<div class="client-name">' + B.esc(c.name) + '</div>' +
        '<div class="client-path"><svg class="ic"><use href="#i-folder"/></svg><code>' +
        B.esc(c.where) + '</code></div></div></div>' +
        '<p class="client-desc">' + B.esc(desc) + '</p>' +
        '<div class="client-foot">' +
        '<button class="btn subtle small" type="button" data-client-action="preview">' + B.esc(t('Предпросмотр')) + '</button>' +
        '<button class="btn ' + (c.written && c.target === 'local' ? 'subtle' : 'primary') + ' small" type="button" data-client-action="local">' + B.esc(t('Этот ПК')) + '</button>' +
        '<button class="btn subtle small" type="button" data-client-action="remote">' + B.esc(t('Другой ПК')) + '</button>' +
        (c.written ? '<button class="btn subtle small danger-ghost" type="button" data-client-action="remove">' + B.esc(t('Убрать Basalt')) + '</button>' : '') +
        '<span class="client-status' + (c.written ? ' is-on' : '') + '">' +
        B.esc(c.written
          ? (c.target === 'remote' ? t('готовится для другого ПК') : t('записан на этом ПК'))
          : t('не настроен')) + '</span></div></article>';
    }).join('');
  }

  /* ---------------- сводка и поля ---------------- */
  function updateSummary() {
    const c = cur();
    const sum = $('#access-summary');
    if (sum) {
      sum.innerHTML =
        '<span class="pill ' + (state.net.pub ? 'warn-soft' : 'neutral') + '"><svg class="ic"><use href="#i-' +
        (state.net.pub ? 'wifi' : 'lock') + '"/></svg> ' +
        B.esc(state.net.pub ? t('Домашняя сеть') : t('Только этот ПК')) + '</span>' +
        '<span class="pill ' + (state.net.keyOn ? 'ok' : 'warn-soft') + '" id="summary-key"><svg class="ic">' +
        '<use href="#i-key"/></svg> ' + B.esc(state.net.keyOn ? t('Ключ включён') : t('Ключ выключен')) + '</span>' +
        '<span class="pill neutral mono">' + B.esc(hostPort(state.net.pub)) + '</span>';
    }
    $('#pub-hint').textContent = state.net.pub
      ? t('Сервер доступен устройствам в домашней сети по HTTP.')
      : t('Сервер доступен только с этого компьютера.');
    $('#pub-warning').hidden = !state.net.pub;

    $('#net-url-val').textContent = apiUrl(c.pub);
    $('#net-url-note').textContent = c.pub ? t('Адрес в локальной сети') : t('Адрес для этого ПК');
    // поле порта не трогаем, пока в нём печатаются
    if (document.activeElement !== $('#net-port')) $('#net-port').value = c.port;

    const ks = $('#key-state');
    ks.className = 'pill ' + (c.keyOn ? 'ok' : 'neutral');
    ks.textContent = c.keyOn ? t('включён') : t('выключен');

    const inp = $('#net-key');
    if (api.revealed && c.keyOn) inp.value = api.keyText || '';
    else if (!api.revealed) inp.value = '';
    inp.placeholder = c.keyOn
      ? (api.keyText ? t('Ключ скрыт — нажмите «Показать»') : t('Ключ скрыт'))
      : t('Ключ появится после включения');
    inp.disabled = !c.keyOn;
    $('#key-show').disabled = !(c.keyOn && api.keyText);
    $('#key-copy').disabled = !c.keyOn;
    $('#key-gen').disabled = !c.keyOn;
    $('#key-show').innerHTML = '<svg class="ic"><use href="#i-' + (api.revealed ? 'eye-off' : 'eye') + '"/></svg>';
    $('#key-show').setAttribute('aria-label', api.revealed ? t('Скрыть ключ') : t('Показать ключ'));
    inp.type = api.revealed ? 'text' : 'password';

    $('#pub-sw').setAttribute('aria-checked', String(c.pub));
    $('#key-sw').setAttribute('aria-checked', String(c.keyOn));
    $('#cc-auto-sw').setAttribute('aria-checked', String(state.net.auto));

    const list = clients();
    const written = list.filter(x => x.written).length;
    $('#clients-count-pill').textContent =
      B.plural(list.length, '{0} приложение', '{0} приложения', '{0} приложений') + ' · ' +
      t('записано: {0}', B.fmtInt(written));

    const dirty = api.touched &&
      (c.pub !== saved().pub || c.port !== saved().port || c.keyOn !== saved().keyOn);
    const saveBtn = $('#net-save');
    saveBtn.disabled = !dirty;
    saveBtn.title = dirty ? t('Сохранить изменения в настройках сети') : t('Изменений нет');
    // перезапуск нужен, пока панель сообщает об этом (порт и адрес читает движок)
    $('#net-restart').hidden = !state.net.restartNeeded;
  }
  function t(key) { return B.t.apply(null, arguments); }
  api.updateSummary = updateSummary;

  /* ---------------- ключ ---------------- */
  function revealKey() {
    if (!state.net.keyOn) {
      B.toast(t('Ключ выключен'), t('Включите API-ключ, чтобы увидеть его значение.'), 'info');
      return;
    }
    if (api.keyText) { api.revealed = !api.revealed; updateSummary(); return; }
    B.loadKey().then(() => {
      api.keyText = state.net.key || '';
      api.revealed = true;
      if (!api.keyText) B.toast(t('Ключ не найден'), t('Панель сообщает, что ключа сейчас нет.'), 'warn');
      updateSummary();
    });
  }
  function copyKey() {
    const send = text => B.copyText(text).then(
      () => B.toast(t('Скопировано'), t('Ключ в буфере обмена.'), 'ok'),
      () => B.toast(t('Не удалось скопировать'), t('Браузер не дал доступ к буферу обмена.'), 'err'));
    if (api.keyText) return send(api.keyText);
    return B.loadKey().then(() => {
      if (!state.net.key) {
        B.toast(t('Ключ не найден'), t('Панель сообщает, что ключа сейчас нет.'), 'warn');
        return;
      }
      api.keyText = state.net.key;
      send(api.keyText);
    });
  }
  /* Новый ключ — действие немедленное: ключ нужен конфигам клиентов прямо
     сейчас, а «Сохранить» может и не понадобиться. Панель возвращает новое
     значение в ответе, поэтому показываем именно его. */
  function regenKey() {
    B.openModal({
      eyebrow: t('Защита'),
      title: t('Создать новый API-ключ?'),
      body: '<p>' + t('Старый ключ перестанет работать сразу же — клиентам, которые его уже знают, понадобится перезапись конфига.') + '</p>' +
        '<div class="alert info"><svg class="ic"><use href="#i-info"/></svg><div>' +
        (state.net.auto
          ? t('Автоперегенерация включена: записанные конфиги обновятся сами.')
          : t('Автоперегенерация выключена: записанные конфиги нужно обновить вручную.')) +
        '</div></div>',
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Создать новый'), className: 'primary', icon: 'i-key', onClick: () => {
            B.act('/api/net', { mode: state.net.pub ? 'lan' : 'local', port: saved().port, key: 'regen' })
              .then(res => {
                B.closeModal();
                if (res && res.key) { api.keyText = res.key; api.revealed = true; }
                else { api.keyText = ''; api.revealed = false; }
                updateSummary();
                B.toast(t('Ключ создан'), t((res && res.message) || 'Ключ обновлён.'), 'ok');
              }, () => B.closeModal());
          }
        }
      ]
    });
  }

  /* ---------------- публичный доступ ---------------- */
  function confirmPublic(turnOn) {
    if (!turnOn) { api.cur = { pub: false, port: cur().port, keyOn: cur().keyOn }; api.touched = true; updateSummary(); return; }
    const hasKey = cur().keyOn || state.net.keyOn;
    B.openModal({
      eyebrow: t('Безопасность'),
      title: t('Включить доступ из домашней сети?'),
      wide: true,
      body: '<p>' + t('Движок будет слушать <code>0.0.0.0:{0}</code>. Любой компьютер в домашней сети сможет отправлять запросы к модели по HTTP без шифрования.', state.net.port) + '</p>' +
        (hasKey
          ? '<ul class="plan-list"><li><svg class="ic"><use href="#i-key"/></svg><span>' +
            t('API-ключ включён: подключения без заголовка <code>Authorization</code> будут отклонены.') + '</span></li>' +
            '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' +
            t('Трафик в локальной сети не шифруется. Не открывайте порт роутером и используйте только доверенную сеть.') + '</span></li></ul>'
          : '<div class="alert warn"><svg class="ic"><use href="#i-shield"/></svg><div>' +
            t('<b>Доступ в сеть без ключа запрещён.</b> Менеджер создаст API-ключ и включит его — вариант «сеть без ключа» недоступен.') +
            '</div></div><ul class="plan-list"><li><svg class="ic"><use href="#i-key"/></svg><span>' +
            t('Будет создан новый ключ вида <code>basalt-…</code>.') + '</span></li>' +
            '<li><svg class="ic"><use href="#i-check"/></svg><span>' +
            t('Запросы без ключа не смогут запустить модель.') + '</span></li></ul>'),
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => { updateSummary(); } },
        {
          label: hasKey ? t('Включить доступ') : t('Создать ключ и включить'),
          className: 'primary', icon: 'i-wifi',
          onClick: () => {
            api.cur = { pub: true, port: cur().port, keyOn: hasKey ? cur().keyOn : true };
            api.touched = true;
            if (!hasKey) { api.keyText = ''; api.revealed = false; }
            B.closeModal();
            updateSummary();
            B.toast(t('Настройки не сохранены'), t('Нажмите «Сохранить настройки», затем перезапустите сервер.'), 'info');
          }
        }
      ]
    });
  }

  /* ---------------- сохранение сети ---------------- */
  function save() {
    const c = cur();
    const port = Number($('#net-port').value);
    if (!Number.isInteger(port) || port < 1024 || port > 65535) {
      $('#net-port').focus();
      B.toast(t('Неверный порт'), t('Диапазон: 1024–65535.'), 'err', { persistent: true });
      return;
    }
    const typed = $('#net-key').value.trim();
    /* Действие с ключом. Панель трактует его так: «on» — создать, если ключа
       нет, «set» — записать введённое, «off» — удалить файл ключа, «regen» —
       новый случайный. Пустая строка — значение не менять. */
    let key = '';
    if (c.keyOn && !saved().keyOn) key = typed ? 'set' : 'on';
    else if (!c.keyOn && saved().keyOn) key = 'off';
    else if (c.keyOn && typed) key = 'set';

    const body = { mode: c.pub ? 'lan' : 'local', port: port, key: key };
    if (key === 'set') body.key_value = typed;

    B.act('/api/net', body).then(res => {
      api.touched = false;
      api.keyText = (res && res.key) || api.keyText;
      if (res && res.key) api.revealed = true;
      B.toast(t('Настройки сохранены'), t((res && res.message) || 'Настройки сети сохранены.'), 'ok');
      updateSummary();
    }, () => { /* причину уже показал act */ });
  }

  /* ---------------- конфиги клиентов ---------------- */
  function openPreview(id) {
    const card = clients().find(c => c.id === id);
    if (!card) return;
    const show = data => {
      const models = data.models || [];
      const rows = models.map(m =>
        '<div><dt>' + B.esc(m.alias) + '</dt><dd class="mono">' + B.fmtInt(m.context) +
        (m.output != null ? ' · ' + B.fmtInt(m.output) : '') + '</dd></div>').join('');
      B.openModal({
        eyebrow: card.name,
        title: t('Что попадёт в конфиг'),
        wide: true,
        body: '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' +
          B.esc(card.where) + '</code></div>' +
          '<dl class="specs"><div><dt>' + B.esc(t('Адрес')) + '</dt><dd class="mono">' + B.esc(data.base_url) + '</dd></div>' +
          '<div><dt>' + B.esc(t('API-ключ')) + '</dt><dd>' +
          B.esc(data.key_set ? t('будет записан') : t('не задан')) + '</dd></div></dl>' +
          '<p class="kicker">' + B.esc(t('Модели и их контекст')) + '</p>' +
          '<dl class="specs">' + rows + '</dl>' +
          '<div class="alert info"><svg class="ic"><use href="#i-shield"/></svg><div>' +
          t('Список моделей и адрес подставляет панель — предпросмотр ничего не записывает.') + '</div></div>',
        actions: [
          { label: t('Закрыть'), className: 'subtle', onClick: () => B.closeModal() },
          { label: t('Записать на этот ПК'), className: 'primary', icon: 'i-download', onClick: () => { B.closeModal(); writeClient(id, 'local'); } }
        ]
      });
    };
    B.post('/api/clients-preview', { app: id, target: 'local' })
      .then(show)
      .catch(e => B.toast(t('Предпросмотр не получился'), t(e.message), 'err'));
  }

  function writeClient(id, target) {
    const card = clients().find(c => c.id === id);
    if (!card) return;
    const remote = target === 'remote';
    B.openModal({
      eyebrow: card.name,
      title: remote ? t('Сохранить конфиг для другого ПК?') : t('Записать конфиг в {0}?', card.name),
      wide: true,
      body: '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' +
        B.esc(remote ? t('папка «Загрузки» · basalt-clients') : card.where) + '</code></div>' +
        '<ul class="plan-list"><li><svg class="ic"><use href="#i-code"/></svg><span>' +
        (OWNED.indexOf(id) >= 0
          ? t('Этот конфиг принадлежит менеджеру: файл будет перезаписан целиком.')
          : t('Файл принадлежит приложению: менеджер добавит свой блок Basalt, остальные настройки останутся на месте.')) +
        '</span></li>' +
        '<li><svg class="ic"><use href="#i-key"/></svg><span>' +
        (state.net.keyOn
          ? t('В файл попадёт текущий API-ключ — не пересылайте конфиг и не выкладывайте его.')
          : t('API-ключ сейчас выключен: в конфиге будет заглушка, ключ можно добавить позже.')) +
        '</span></li>' +
        (remote ? '<li class="warn"><svg class="ic"><use href="#i-warn"/></svg><span>' +
          t('Рядом появится README.txt с путями для другого ПК.') + '</span></li>' : '') +
        '</ul>',
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: remote ? t('Сохранить в «Загрузки»') : t('Записать'),
          className: 'primary', icon: 'i-check',
          onClick: () => {
            B.act('/api/clients', { app: id, target: target }).then(res => {
              B.closeModal();
              B.toast(remote ? t('Файл готов для другого ПК') : t('Конфиг записан'),
                t((res && res.message) || 'Конфиг обновлён.'), 'ok');
            }, () => B.closeModal());
          }
        }
      ]
    });
  }

  function removeClient(id) {
    const card = clients().find(c => c.id === id);
    if (!card) return;
    B.openModal({
      eyebrow: card.name,
      title: t('Убрать конфиг Basalt?'),
      wide: true,
      body: '<div class="folder-row"><svg class="ic"><use href="#i-folder"/></svg><code>' +
        B.esc(card.where) + '</code></div>' +
        '<ul class="plan-list"><li><svg class="ic"><use href="#i-check"/></svg><span>' +
        t('Менеджер уберёт только свой блок: настройки самого приложения останутся.') + '</span></li>' +
        '<li><svg class="ic"><use href="#i-shield"/></svg><span>' +
        t('Если на диске есть резервная копия прежнего конфига, менеджер вернёт её вместо удаления.') + '</span></li></ul>',
      actions: [
        { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
        {
          label: t('Убрать Basalt'), className: 'danger', icon: 'i-trash',
          onClick: () => {
            B.act('/api/client-delete', { app: id }).then(res => {
              B.closeModal();
              B.toast(t('Конфиг убран'), t((res && res.message) || 'Блок Basalt удалён.'), 'ok');
            }, () => B.closeModal());
          }
        }
      ]
    });
  }

  /* ---------------- инициализация ---------------- */
  B.initApi = function () {
    updateSummary();
    renderClients();

    $('#pub-sw').addEventListener('click', () => confirmPublic(!cur().pub));
    $('#key-sw').addEventListener('click', () => {
      const c = cur();
      if (c.keyOn && (c.pub || state.net.pub)) {
        /* защита от дурака: выключить ключ при включённом доступе из сети
           значит получить движок, который не запустится. Не запрещаем —
           предлагаем выключить оба тумблера сразу, одним осознанным действием */
        B.openModal({
          eyebrow: t('Защита'),
          title: t('Выключить API-ключ?'),
          body: '<div class="alert warn"><svg class="ic"><use href="#i-shield"/></svg><div>' +
            t('Сейчас включён доступ из домашней сети. Без ключа модель сможет запустить любое устройство в сети — менеджер не разрешит запуск движка без ключа.') +
            '</div></div>' +
            '<ul class="plan-list"><li><svg class="ic"><use href="#i-wifi"/></svg><span>' +
            t('Можно выключить доступ из сети и ключ вместе: сервер останется доступен только с этого компьютера.') +
            '</span></li></ul>',
          actions: [
            { label: t('Отмена'), className: 'subtle', onClick: () => B.closeModal() },
            {
              label: t('Выключить доступ и ключ'), className: 'danger', icon: 'i-key',
              onClick: () => {
                api.cur = { pub: false, port: cur().port, keyOn: false };
                api.touched = true;
                api.revealed = false;
                B.closeModal();
                updateSummary();
                B.toast(t('Настройки не сохранены'), t('Публичный доступ и ключ помечены выключенными — нажмите «Сохранить настройки».'), 'info');
              }
            }
          ]
        });
        return;
      }
      api.cur = { pub: c.pub, port: c.port, keyOn: !c.keyOn };
      api.touched = true;
      if (!api.cur.keyOn) { api.revealed = false; }
      updateSummary();
    });
    $('#key-show').addEventListener('click', revealKey);
    $('#key-copy').addEventListener('click', copyKey);
    $('#key-gen').addEventListener('click', regenKey);
    $('#net-key').addEventListener('input', () => { api.touched = true; updateSummary(); });
    $('#copy-url').addEventListener('click', () => {
      const url = apiUrl(cur().pub);
      B.copyText(url).then(() => B.toast(t('Скопировано'), url, 'ok'),
        () => B.toast(t('Не удалось скопировать'), t('Браузер не дал доступ к буферу обмена.'), 'err'));
    });
    $('#net-port').addEventListener('input', e => {
      const v = Number(e.target.value);
      api.cur = { pub: cur().pub, port: Number.isInteger(v) ? v : cur().port, keyOn: cur().keyOn };
      api.touched = true;
    });
    $('#cc-auto-sw').addEventListener('click', () => {
      const on = !state.net.auto;
      $('#cc-auto-sw').setAttribute('aria-checked', String(on));
      B.act('/api/client-auto', { enabled: on }).then(res => {
        B.toast(t('Автоперегенерация конфигов'), t((res && res.message) ||
          (on ? t('Конфиги обновятся после смены сети, ключа или списка моделей.')
            : t('Конфиги нужно будет обновить вручную.'))), 'ok');
      }, () => { state.net.auto = !on; updateSummary(); });
    });
    $('#client-grid').addEventListener('click', e => {
      const card = e.target.closest('[data-client]'), btn = e.target.closest('[data-client-action]');
      if (!card || !btn) return;
      const id = card.dataset.client, action = btn.dataset.clientAction;
      if (action === 'preview') openPreview(id);
      else if (action === 'local') writeClient(id, 'local');
      else if (action === 'remote') writeClient(id, 'remote');
      else if (action === 'remove') removeClient(id);
    });
    $('#net-save').addEventListener('click', save);
    $('#net-restart-btn').addEventListener('click', () => {
      B.act('/api/stop', {}).then(() => B.act('/api/start', {}), () => {
        B.toast(t('Сервер не перезапущен'), t('Остановить не удалось — перезапустите вручную.'), 'err');
      });
    });

    B.onShown(view => { if (view === 'api') { updateSummary(); renderClients(); } });
  };
})();
