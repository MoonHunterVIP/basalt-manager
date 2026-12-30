/* Официальные знаки клиентских приложений. Единый источник —
   rust/panel/assets/logos.json: он же подставляется сюда при сборке панели
   (build.rs), поэтому в репозитории не лежит 80 КБ base64 в двух копиях.
   Записи: id → { "src": data-URI, "plate": "light" | "dark" | "none" }.

   plate — плашка, на которой знак остаётся видимым: у части знаков свой фон
   (Aider, OpenCode), у части белый знак, исчезающий на светлой карточке
   (Continue). Значения выставлены по замеру видимости на реальном фоне
   плитки, а не на глаз; отсутствие поля — обычная светлая плашка. */
(function () {
  'use strict';
  window.Basalt = window.Basalt || {};
  const RAW = /*__LOGOS__*/{};
  const LOGOS = {}, LOGO_PLATE = {};
  Object.keys(RAW).forEach(id => {
    LOGOS[id] = RAW[id].src;
    if (RAW[id].plate) LOGO_PLATE[id] = RAW[id].plate;
  });
  Object.freeze(LOGOS);
  Object.freeze(LOGO_PLATE);
  window.Basalt.LOGOS = LOGOS;
  window.Basalt.LOGO_PLATE = LOGO_PLATE;
})();
