#!/usr/bin/env python3
"""Регенерация каталогов моделей (catalog-<lang>.json + alias-by-file.json).

Что делает:
  * колонка «VRAM+RAM» показывает размер ЭКСПЕРТОВ пака (сколько памяти
    занимают experts; если VRAM+RAM пользователя меньше — недостающие эксперты
    читаются с SSD), а не вес файла. Для плотных моделей (без экспертов) —
    полная потребность памяти (вес + служебные);
  * описания (desc/req/warn) очищены от дублей размеров и механики памяти —
    размер уже показан колонками;
  * каталог дополнен всеми актуальными паками Hugging Face: новые STQ-уровни
    Qwen4 (2.000bpw-6GB-8GB, 4.000bpw-24GB) и community-паки из EXTRA_REPOS
    (раньше прилетали только после кнопки «Обновить модели»).

Размеры экспертов — из README авторов паков (GiB→байты) либо из конфигурации
базовой модели (число экспертов × 3 × hidden × moe_intermediate × bpw/8):
  * Qwen4 STQ v3 и NVFP4 — таблица florian862-art/Qwen4-35B-A3B-STQ-Basalt;
  * Qwen3.8-FN — таблица jesdga/Qwen3.8-Flash-Next-Basalt;
  * Hy4 — разбивка компонентов jesdga/Hy4-flash-Basalt (83.6 GB);
  * ERNIE 5.5 — разбивка компонентов florian862-art/ERNIE-...-Basalt;
  * community GSQ-RCO — секции experts из README (12 512 MiB / 46.84 GiB);
  * оценки для паков без опубликованных данных помечены в таблицах ниже.

Запуск:  python3 tools/gen-catalog.py
Результат перезаписывает rust/panel/assets/catalog-*.json и alias-by-file.json.
"""
import json
import os

ASSETS = os.path.join(os.path.dirname(__file__), "..", "rust", "panel", "assets")
LANGS = ["ru", "en", "es", "it", "ko", "tr", "zh"]
GIB = 1 << 30
SERVICE_BYTES = 1_288_490_188  # как SERVICE_BYTES в community.rs

# ---------------------------------------------------------------- форматтер
# Точная копия fmt::human из rust/panel/src/fmt.rs (единицы 1000).

def human(n: int, lang: str) -> str:
    units = ["Б", "КБ", "МБ", "ГБ", "ТБ"] if lang == "ru" else ["B", "KB", "MB", "GB", "TB"]
    v = float(n)
    for i, u in enumerate(units):
        if abs(v) < 1000.0 or i == len(units) - 1:
            return f"{v:.0f} {u}" if i == 0 else f"{v:.1f} {u}"
        v /= 1000.0


# ------------------------------------------------------- размеры экспертов
# Архитектуры базовых моделей (config.json на Hugging Face):
#   Qwen4-35B-A3B / Qwen3.6-35B-A3B: 40 слоёв × 256 экспертов × 3 × 2048 × 512
#   DeepSeek-V4.1-Flash-1017/1214:   40 × 384 × 3 × 5120 × 2304
#   Mistral 5 Nano:                  29 слоёв экспертов (28 MoE + MTP) × 512 × 2 × 768 × 4096
#   Inkling-2-Mini:                  слои 0–19 (128 × 3 × 2304 × 1152, NVFP4)
#                                    + слои 20–23 (MXFP8)
#   Gemma-4-26B-A4B:                 30 × 128 × 3 × 2816 × 704
QWEN4_EXP_PARAMS = 40 * 256 * 3 * 2048 * 512          # 32 212 254 720
DS_EXP_PARAMS = 40 * 384 * 3 * 5120 * 2304            # 543 581 798 400
INK_PER_LAYER = 128 * 3 * 2304 * 1152                 # 1 019 215 872
GEMMA_EXP_PARAMS = 30 * 128 * 3 * 2816 * 704          # 22 837 985 280

def gib(x: float) -> int:
    return round(x * GIB)

# Файл → байты экспертов. Опубикованные значения (README авторов) и оценки
# (помечены «оценка»: bpw из конфигурации/аналогов).
EXPERT_BYTES = {
    # Qwen4 STQ v3 — таблица README florian862-art (Experts, GiB)
    "Qwen4-35B-A3B-STQ-2.000bpw-6GB-8GB.basalt": gib(7.65),
    "Qwen4-35B-A3B-STQ-2.500bpw-8GB.basalt": gib(9.52),
    "Qwen4-35B-A3B-STQ-2.750bpw-12GB.basalt": gib(10.46),
    "Qwen4-35B-A3B-STQ-3.000bpw-16GB.basalt": gib(11.40),
    "Qwen4-35B-A3B-STQ-4.000bpw-24GB.basalt": gib(15.15),
    # Qwen4 NVFP4 — опубликовано в том же README (16.88 GiB) и для всех
    # производных NVFP4-паков той же базы (эксперты те же, файл отличается
    # n-gram/PLE-таблицами)
    "Qwen4-35B-A3B-NVFP4.basalt": gib(16.88),
    "Qwen4-35B-A3B-abliterated-NVFP4.basalt": gib(16.88),
    "Qwen4-35B-A3B-Uncensored-NVFP4-Shockem.basalt": gib(16.88),
    "Qwen4-35B-A3B-Unbound-NVFP4.basalt": gib(16.88),
    "Qwen4-35B-A3B-Unbound-NVFP4-PLE-Q8_0.basalt": gib(16.88),
    "Qwen4-35B-A3B-Uncensored.basalt": gib(16.88),
    "Qwen4-35B-A3B-Uncensored-NVFP4.basalt": gib(16.88),
    # Qwen4 MXFP8 — оценка: 32.21 млрд параметров × 8.25 bpw / 8
    "Qwen4-35B-A3B-MXFP8.basalt": round(QWEN4_EXP_PARAMS * 8.25 / 8),
    "Qwen4-35B-A3B-abliterated-MXFP8.basalt": round(QWEN4_EXP_PARAMS * 8.25 / 8),
    # Qwen3.6-35B-A3B (та же архитектура, что Qwen4) NVFP4 — оценка
    "Qwen3.6-35B-A3B-NVFP4.basalt": round(QWEN4_EXP_PARAMS * 4.5 / 8),
    # Qwen3.8-FN — таблица README jesdga (Experts, GiB)
    "Qwen3.8-FN-UD-IQ1_S.basalt": gib(31.1),
    "Qwen3.8-FN-UD-IQ1_M.basalt": gib(32.4),
    "Qwen3.8-FN-UD-IQ2_XS.basalt": gib(39.4),
    "Qwen3.8-FN-UD-IQ3_XXS.basalt": gib(46.8),
    "Qwen3.8-FN-UD-IQ4_XS.basalt": gib(56.2),
    "Qwen3.8-FN-UD-Q4_K_XL.basalt": gib(71.7),
    "Qwen3.8-FN-NVFP4-DQ6_K.basalt": gib(63.3),
    "Qwen3.8-FN-NVFP4-DQ8.basalt": gib(63.3),
    "Qwen3.8-FN-UD-Q5_K_XL.basalt": gib(91.6),
    "Qwen3.8-FN-UD-Q6_K_XL.basalt": gib(101.7),
    "Qwen3.8-FN-Q8_0.basalt": gib(119.5),
    "Qwen3.8-FN-Uncensored-NVFP4-DQ6_K.basalt": gib(63.3),
    "Qwen3.8-FN-Uncensored-NVFP4-DQ8.basalt": gib(63.3),
    # DeepSeek-V4.1-Flash-1017 — оценки: bpw квантов UD (2.30/2.45 из таблицы
    # FN-линейки) и NVFP4 4.5; порядок подтверждается README («RAM holds most
    # of its experts, about 320 GB or more» для NVFP4)
    "DeepSeek-V4.1-Flash-1017-UD-IQ1_M.basalt": round(DS_EXP_PARAMS * 2.30 / 8),
    "DeepSeek-V4.1-Flash-1017-UD-IQ2_XXS.basalt": round(DS_EXP_PARAMS * 2.45 / 8),
    "DeepSeek-V4.1-Flash-1017-NVFP4.basalt": round(DS_EXP_PARAMS * 4.5 / 8),
    # DeepSeek-V4.1-Flash-1214 STQ — оценка: DS_EXP_PARAMS × bpw / 8 (та же
    # архитектура экспертов, что у 1017; сверено с «Loaded» в
    # docs/model-file/deepseek.md: trunk укладывается в ±11 GiB)
    "DeepSeek-V4.1-Flash-1214-STQ-1.750bpw-v2.basalt": round(DS_EXP_PARAMS * 1.750 / 8),
    "DeepSeek-V4.1-Flash-1214-STQ-2.250bpw.basalt": round(DS_EXP_PARAMS * 2.250 / 8),
    "DeepSeek-V4.1-Flash-1214-STQ-2.750bpw.basalt": round(DS_EXP_PARAMS * 2.750 / 8),
    "DeepSeek-V4.1-Flash-1214-STQ-3.250bpw.basalt": round(DS_EXP_PARAMS * 3.250 / 8),
    # Mistral 5 Nano (MXFP4 4.25 bpw) — оценка из конфигурации: 29 слоёв
    # экспертов (28 MoE + MTP) × 512 × 2 × 768 × 4096
    "Mistral-5-Nano-Preview-MXFP4.basalt": round(29 * 512 * 2 * 768 * 4096 * 4.25 / 8),
    # Hy4 — разбивка компонентов README jesdga (routed experts, GB)
    "Hy4-flash-NVFP4.basalt": 83_600_000_000,
    # Inkling-2-Mini — оценка: слои 0–19 NVFP4 + слои 20–23 MXFP8
    "Inkling-2-Mini-NVFP4-MX8.basalt": round(
        20 * INK_PER_LAYER * 4.5 / 8 + 4 * INK_PER_LAYER * 8.25 / 8
    ),
    # ERNIE 5.5 — разбивка компонентов README florian862-art (133.88 GiB)
    "ERNIE-5.5-Flash-Preview-MXFP4.basalt": gib(133.88),
    # Gemma-4-26B-A4B — оценка: 22.84 млрд параметров экспертов × 4.5/8
    "Gemma-4-26B-A4B-it-NVFP4-F8.basalt": round(GEMMA_EXP_PARAMS * 4.5 / 8),
    # Community GSQ-RCO Qwen4 — секция experts из README reitsu333/roofkid
    # (12 512 MiB на пак)
    "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Q8PLE.basalt": 12512 * (1 << 20),
    "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-BF16PLE.basalt": 12512 * (1 << 20),
    "Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-Q8PLE.basalt": 12512 * (1 << 20),
    "Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-BF16PLE.basalt": 12512 * (1 << 20),
    "Qwen4-35B-A3B-GSQ-RCO-IQ3_S.basalt": 12512 * (1 << 20),
    # Community GSQ-RCO Qwen3.8-FN — routed experts 46.84 GiB (README
    # Shockem/knoopx; willfalco подтверждает: «experts the GPUs do not hold
    # (50.4 GB)»)
    "Qwen3.8-FN-GSQ-RCO-IQ3_S-Q8PLE.basalt": gib(46.84),
    "Qwen3.8-FN-GSQ-RCO-abliterated-IQ3_S-Q8PLE.basalt": gib(46.84),
    "Qwen3.8-FN-GSQ-RCO-IQ3_S-Q8NG.basalt": gib(46.84),
    "Qwen3.8-FN-GSQ-RCO-IQ3_S.basalt": gib(46.84),
    "Swift-Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S_G8.basalt": gib(46.84),
    "Huihui-Qwen3.8-FN-abl-v2-Swift-GSQ-RCO-IQ3_S-MLfix.basalt": gib(46.84),
    "Swift-1.5-FN-GSQ-RCO-IQ3_S.basalt": gib(46.84),
    "QFN-3.8-IQ3_S-MTP.basalt": gib(46.84),
}

# Плотные модели (без экспертов): колонка = вес + служебные (старая формула).
DENSE_FILES = {
    "Qwen3.8-27B-QUASAR-NVFP4.basalt",
    "Qwen3.8-27B-Uncensored-NVFP4.basalt",
    "Gemma-4-12B-it-F8.basalt",
    "Gemma-4-31B-it-NVFP4-F8.basalt",
    "Muse-Glimmer-1.5-30B-NVFP4.basalt",
    # Muse Glimmer STQ PAIR1 — плотные (без экспертов), 4 уровня Attn
    "Muse-Glimmer-1.5-30B-STQ-2.00bpw-Attn2.50.basalt",
    "Muse-Glimmer-1.5-30B-STQ-2.50bpw-Attn3.00.basalt",
    "Muse-Glimmer-1.5-30B-STQ-3.00bpw-Attn3.50.basalt",
    "Muse-Glimmer-1.5-30B-STQ-3.50bpw-Attn4.00.basalt",
}

# ---------------------------------------------------------------- заметки
MEM_NOTE_EXPERT = {
    "ru": "Эксперты модели занимают {e} памяти (VRAM+RAM). Если видеопамяти и ОЗУ вместе меньше — недостающие эксперты будут читаться с SSD.",
    "en": "The model's experts take {e} of memory (VRAM+RAM). If combined VRAM+RAM is less — the missing experts will be read from SSD.",
    "es": "Los expertos del modelo ocupan {e} de memoria (VRAM+RAM). Si la VRAM+RAM combinada es menor — los expertos que falten se leerán del SSD.",
    "it": "Gli esperti del modello occupano {e} di memoria (VRAM+RAM). Se VRAM+RAM combinati sono inferiori — gli esperti mancanti verranno letti dal SSD.",
    "ko": "모델의 전문가가 메모리(VRAM+RAM) {e}를 차지합니다. VRAM+RAM이 더 적으면 부족한 전문가들은 SSD에서 읽힙니다.",
    "tr": "Modelin uzmanları {e} bellek (VRAM+RAM) kaplar. VRAM+RAM daha azsa eksik uzmanlar SSD'den okunur.",
    "zh": "模型的专家占用内存 (VRAM+RAM) {e}。如果 VRAM+RAM 更小——不足的专家将从 SSD 读取。",
}
MEM_NOTE_DENSE = {
    "ru": "Плотная модель: все веса должны поместиться в VRAM+RAM. Если памяти не хватит — часть весов будет читаться с SSD.",
    "en": "Dense model: all weights must fit in VRAM+RAM. If memory is not enough — some weights will be read from SSD.",
    "es": "Modelo denso: todos los pesos deben caber en VRAM+RAM. Si no hay suficiente memoria — parte de los pesos se leerá del SSD.",
    "it": "Modello denso: tutti i pesi devono stare in VRAM+RAM. Se la memoria non basta — parte dei pesi verrà letta dal SSD.",
    "ko": "조밀한 모델: 모든 가중치가 VRAM+RAM에 들어아야 합니다. 메모리가 부족하면 일부 가중치가 SSD에서 읽힙니다.",
    "tr": "Yoğun model: tüm ağırlıklar VRAM+RAM'e sığmalı. Bellek yetmezse — bazı ağırlıklar SSD'den okunur.",
    "zh": "密集模型：所有权重都必须装入 VRAM+RAM。如果内存不足——部分权重将从 SSD 读取。",
}

# ------------------------------------------------------- правки описаний
# Убираем дубли размеров («файл около X», «большой файл (около X)») из req и
# механику памяти из warn — размер уже показан колонками.

SLOW_REGULAR = {
    "ru": "На обычных ПК будет медленно.",
    "en": "Will be slow on regular PCs.",
    "es": "Será lento en PCs normales.",
    "it": "Sarà lento su PC normali.",
    "ko": "일반 PC에서는 느림.",
    "tr": "Normal PC'lerde yavaş olacak.",
    "zh": "在普通PC上会很慢。",
}
SLOW_12GB = {
    "ru": "На картах 12 ГБ — будет медленно.",
    "en": "On 12 GB cards — will be slow.",
    "es": "En tarjetas de 12 GB — será lento.",
    "it": "Su schede da 12 GB — sarà lento.",
    "ko": "12 GB 카드에서는 느림.",
    "tr": "12 GB kartlarda — yavaş olacak.",
    "zh": "在12 GB显卡上 — 会很慢。",
}
SLOW_LESS_12GB = {
    "ru": "На картах меньше 12 ГБ — будет медленно.",
    "en": "On cards with less than 12 GB — will be slow.",
    "es": "En tarjetas con menos de 12 GB — será lento.",
    "it": "Su schede con meno di 12 GB — sarà lento.",
    "ko": "12 GB 미만 카드에서는 느림.",
    "tr": "12 GB'dan az kartlarda — yavaş olacak.",
    "zh": "在低于12 GB的显卡上 — 会很慢。",
}
REQ_262K_IMG = {
    "ru": "Контекст 262K, vision (картинки).",
    "en": "262K context, vision (images).",
    "es": "Contexto de 262K, visión (imágenes).",
    "it": "Contesto 262K, visione (immagini).",
    "ko": "컨텍스트 262K, 비전(이미지).",
    "tr": "262K bağlam, vizyon (görüntüler).",
    "zh": "上下文262K，视觉（图片）。",
}
REQ_262K = {
    "ru": "Контекст 262K, vision.",
    "en": "262K context, vision.",
    "es": "Contexto 262K, visión.",
    "it": "Contesto 262K, visione.",
    "ko": "컨텍스트 262K, 비전.",
    "tr": "262K bağlam, vizyon.",
    "zh": "上下文262K，视觉。",
}
REQ_1M = {
    "ru": "Контекст 1M.",
    "en": "1M context.",
    "es": "Contexto 1M.",
    "it": "Contesto 1M.",
    "ko": "컨텍스트 1M.",
    "tr": "1M bağlam.",
    "zh": "上下文1M。",
}
REQ_1M_IMG = {
    "ru": "Контекст 1M, vision (картинки).",
    "en": "1M context, vision (images).",
    "es": "Contexto de 1M, visión (imágenes).",
    "it": "Contesto 1M, visione (immagini).",
    "ko": "컨텍스트 1M, 비전(이미지).",
    "tr": "1M bağlam, vizyon (görüntüler).",
    "zh": "上下文1M，视觉（图片）。",
}
REQ_1M_SERVER = {
    "ru": "Контекст 1M; серверное железо.",
    "en": "1M context; server hardware.",
    "es": "Contexto 1M; hardware de servidor.",
    "it": "Contesto 1M; hardware da server.",
    "ko": "컨텍스트 1M; 서버 하드웨어.",
    "tr": "1M bağlam; sunucu donanımı.",
    "zh": "上下文1M；服务器硬件。",
}
WARN_SERVER = {
    "ru": "Нужно серверное железо.",
    "en": "Needs server hardware.",
    "es": "Requiere hardware de servidor.",
    "it": "Serve hardware da server.",
    "ko": "서버급 하드웨어가 필요합니다.",
    "tr": "Sunucu donanımı gerekir.",
    "zh": "需要服务器硬件。",
}
DESC_QWEN36 = {
    "ru": "MoE-модель 35B.",
    "en": "35B MoE model.",
    "es": "Modelo MoE 35B.",
    "it": "Modello MoE 35B.",
    "ko": "35B MoE 모델.",
    "tr": "35B MoE modeli.",
    "zh": "35B MoE模型。",
}
NONE = {lang: None for lang in LANGS}

OVERRIDES = {
    "Qwen4-35B-A3B-MXFP8.basalt": {"req": REQ_1M, "warn": SLOW_REGULAR},
    "Qwen4-35B-A3B-abliterated-MXFP8.basalt": {"req": NONE, "warn": SLOW_REGULAR},
    "Qwen4-35B-A3B-Uncensored-NVFP4-Shockem.basalt": {"req": NONE},
    "Qwen3.8-27B-QUASAR-NVFP4.basalt": {"warn": SLOW_12GB},
    "Qwen3.6-35B-A3B-NVFP4.basalt": {"desc": DESC_QWEN36},
    "Qwen3.8-FN-UD-IQ1_M.basalt": {"req": REQ_262K_IMG},
    "Qwen3.8-FN-UD-IQ2_XS.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-UD-IQ3_XXS.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-UD-IQ4_XS.basalt": {"warn": SLOW_REGULAR},
    "Qwen3.8-FN-UD-Q4_K_XL.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-NVFP4-DQ6_K.basalt": {"req": REQ_262K, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-NVFP4-DQ8.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-UD-Q5_K_XL.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-UD-Q6_K_XL.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-Q8_0.basalt": {"req": REQ_262K_IMG, "warn": SLOW_REGULAR},
    "Qwen3.8-FN-Uncensored-NVFP4-DQ8.basalt": {"req": REQ_262K},
    "DeepSeek-V4.1-Flash-1017-UD-IQ2_XXS.basalt": {"req": REQ_1M, "warn": WARN_SERVER},
    "DeepSeek-V4.1-Flash-1017-NVFP4.basalt": {"req": REQ_1M_SERVER},
    "ERNIE-5.5-Flash-Preview-MXFP4.basalt": {"req": REQ_1M},
    "Gemma-4-12B-it-F8.basalt": {"warn": SLOW_LESS_12GB},
}

# ------------------------------------------------------------ новые паки
# Все актуальные .basalt файлы Hugging Face (проверено через HF API
# 2026-12-20): размеры байтов — из API; описания — по README авторов.

def new_stq(bpw_name: str, desc: dict, warn: dict) -> dict:
    return {"desc": desc, "req": NONE, "warn": warn}

NEW_ENTRIES = [
    {
        "repo": "florian862-art/Qwen4-35B-A3B-STQ-Basalt",
        "file": "Qwen4-35B-A3B-STQ-4.000bpw-24GB.basalt",
        "bytes": 32537724296,
        "family": "qwen4", "base": "qwen4", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), флагман линейки — качество выше, чем у NVFP4, при меньшем файле.",
            "en": "Smart quantization (STQ), the flagship of the lineup — higher quality than NVFP4 with a smaller file.",
            "es": "Cuantización inteligente (STQ), el insignia de la línea — calidad superior a NVFP4 con un archivo más pequeño.",
            "it": "Cuantizzazione intelligente (STQ), il fiore all'occhiello della linea — qualità superiore a NVFP4 con un file più piccolo.",
            "ko": "STQ 양자화, 라인업 플래스그십 — NVFP4보다 높은 품질, 더 작은 파일.",
            "tr": "STQ kuantalaması, serinin amiral gemisi — NVFP4'ten yüksek kalite, daha küçük dosya.",
            "zh": "智能量化（STQ），系列旗舰——质量高于 NVFP4，文件更小。",
        },
        "warn": NONE,
        "after": "Qwen4-35B-A3B-STQ-3.000bpw-16GB.basalt",
    },
    {
        "repo": "florian862-art/Qwen4-35B-A3B-STQ-Basalt",
        "file": "Qwen4-35B-A3B-STQ-2.000bpw-6GB-8GB.basalt",
        "bytes": 24484660676,
        "family": "qwen4", "base": "qwen4", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), входной уровень линейки — для карт 6–8 ГБ.",
            "en": "Smart quantization (STQ), the entry tier of the lineup — for 6–8 GB cards.",
            "es": "Cuantización inteligente (STQ), el nivel de entrada de la línea — para tarjetas de 6–8 GB.",
            "it": "Cuantizzazione intelligente (STQ), il livello d'ingresso della linea — per schede da 6–8 GB.",
            "ko": "STQ 양자화, 라인업 엔트리 레벨 — 6–8 GB 카드용.",
            "tr": "STQ kuantalaması, serinin giriş seviyesi — 6–8 GB kartlar için.",
            "zh": "智能量化（STQ），系列入门级——适用于 6–8 GB 显卡。",
        },
        "warn": {
            "ru": "Качество заметно ниже, чем у старших квантов.",
            "en": "Quality noticeably lower than the higher quants.",
            "es": "Calidad notablemente inferior a los cuantizados superiores.",
            "it": "Qualità notevolmente inferiore alle quantizzazioni superiori.",
            "ko": "상위 양자화보다 품질이 현저히 낮음.",
            "tr": "Kalite üst kuantamalardan belirgin şekilde düşük.",
            "zh": "质量明显低于更高量化。",
        },
        "after": "Qwen4-35B-A3B-STQ-4.000bpw-24GB.basalt",
    },
    # ---- community-паки EXTRA_REPOS (раньше только через «Обновить модели»)
    {
        "repo": "reitsu333/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt",
        "file": "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Q8PLE.basalt",
        "bytes": 41863162706,
        "family": "qwen4", "base": "qwen4", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen4 35B): эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Community pack (Qwen4 35B): GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Paquete comunitario (Qwen4 35B): expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Pacchetto della community (Qwen4 35B): esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "커뮤니티 팩 (Qwen4 35B): GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Topluluk paketi (Qwen4 35B): GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "社区包（Qwen4 35B）：GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "reitsu333/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt",
        "file": "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-BF16PLE.basalt",
        "bytes": 61064686427,
        "family": "qwen4", "base": "qwen4", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen4 35B): эксперты GSQ-RCO IQ3_S, таблица n-gram BF16 (без потерь).",
            "en": "Community pack (Qwen4 35B): GSQ-RCO IQ3_S experts, BF16 (lossless) n-gram table.",
            "es": "Paquete comunitario (Qwen4 35B): expertos GSQ-RCO IQ3_S, tabla n-gram BF16 (sin pérdidas).",
            "it": "Pacchetto della community (Qwen4 35B): esperti GSQ-RCO IQ3_S, tabella n-gram BF16 (senza perdita).",
            "ko": "커뮤니티 팩 (Qwen4 35B): GSQ-RCO IQ3_S 전문가, n-gram 테이블 BF16 (무손실).",
            "tr": "Topluluk paketi (Qwen4 35B): GSQ-RCO IQ3_S uzmanları, n-gram tablosu BF16 (kayıpsız).",
            "zh": "社区包（Qwen4 35B）：GSQ-RCO IQ3_S 专家，n-gram 表 BF16（无损）。",
        },
        "warn": NONE,
    },
    {
        "repo": "roofkid/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt",
        "file": "Qwen4-35B-A3B-GSQ-RCO-IQ3_S.basalt",
        "bytes": 60810912678,
        "family": "qwen4", "base": "qwen4", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen4 35B): эксперты GSQ-RCO IQ3_S, таблица n-gram BF16.",
            "en": "Community pack (Qwen4 35B): GSQ-RCO IQ3_S experts, BF16 n-gram table.",
            "es": "Paquete comunitario (Qwen4 35B): expertos GSQ-RCO IQ3_S, tabla n-gram BF16.",
            "it": "Pacchetto della community (Qwen4 35B): esperti GSQ-RCO IQ3_S, tabella n-gram BF16.",
            "ko": "커뮤니티 팩 (Qwen4 35B): GSQ-RCO IQ3_S 전문가, n-gram 테이블 BF16.",
            "tr": "Topluluk paketi (Qwen4 35B): GSQ-RCO IQ3_S uzmanları, n-gram tablosu BF16.",
            "zh": "社区包（Qwen4 35B）：GSQ-RCO IQ3_S 专家，n-gram 表 BF16。",
        },
        "warn": NONE,
    },
    {
        "repo": "reitsu333/Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-Q8PLE-Basalt",
        "file": "Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-Q8PLE.basalt",
        "bytes": 41863166822,
        "family": "qwen4-unc", "base": "qwen4", "kind": "unc",
        "desc": {
            "ru": "Пак сообщества (Qwen4 35B): аблитерация, эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Community pack (Qwen4 35B): abliterated, GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Paquete comunitario (Qwen4 35B): abliterado, expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Pacchetto della community (Qwen4 35B): abliterato, esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "커뮤니티 팩 (Qwen4 35B): 어블리터레이션, GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Topluluk paketi (Qwen4 35B): abliterated, GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "社区包（Qwen4 35B）：去审查（abliterated），GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "reitsu333/Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-Q8PLE-Basalt",
        "file": "Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-BF16PLE.basalt",
        "bytes": 61064691181,
        "family": "qwen4-unc", "base": "qwen4", "kind": "unc",
        "desc": {
            "ru": "Пак сообщества (Qwen4 35B): аблитерация, эксперты GSQ-RCO IQ3_S, таблица n-gram BF16 (без потерь).",
            "en": "Community pack (Qwen4 35B): abliterated, GSQ-RCO IQ3_S experts, BF16 (lossless) n-gram table.",
            "es": "Paquete comunitario (Qwen4 35B): abliterado, expertos GSQ-RCO IQ3_S, tabla n-gram BF16 (sin pérdidas).",
            "it": "Pacchetto della community (Qwen4 35B): abliterato, esperti GSQ-RCO IQ3_S, tabella n-gram BF16 (senza perdita).",
            "ko": "커뮤니티 팩 (Qwen4 35B): 어블리터레이션, GSQ-RCO IQ3_S 전문가, n-gram 테이블 BF16 (무손실).",
            "tr": "Topluluk paketi (Qwen4 35B): abliterated, GSQ-RCO IQ3_S uzmanları, n-gram tablosu BF16 (kayıpsız).",
            "zh": "社区包（Qwen4 35B）：去审查（abliterated），GSQ-RCO IQ3_S 专家，n-gram 表 BF16（无损）。",
        },
        "warn": NONE,
    },
    {
        "repo": "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE-Basalt",
        "file": "Qwen3.8-FN-GSQ-RCO-IQ3_S-Q8PLE.basalt",
        "bytes": 113245914374,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Community pack (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Paquete comunitario (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Pacchetto della community (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "커뮤니티 팩 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Topluluk paketi (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "社区包（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "willfalco/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Basalt",
        "file": "Qwen3.8-FN-GSQ-RCO-IQ3_S-Q8NG.basalt",
        "bytes": 113245914317,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Community pack (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Paquete comunitario (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Pacchetto della community (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "커뮤니티 팩 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Topluluk paketi (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "社区包（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "willfalco/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Basalt",
        "file": "Qwen3.8-FN-GSQ-RCO-IQ3_S.basalt",
        "bytes": 87643882552,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S, таблица n-gram IQ4_NL.",
            "en": "Community pack (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts, IQ4_NL n-gram table.",
            "es": "Paquete comunitario (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S, tabla n-gram IQ4_NL.",
            "it": "Pacchetto della community (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S, tabella n-gram IQ4_NL.",
            "ko": "커뮤니티 팩 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가, n-gram 테이블 IQ4_NL.",
            "tr": "Topluluk paketi (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları, n-gram tablosu IQ4_NL.",
            "zh": "社区包（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家，n-gram 表 IQ4_NL。",
        },
        "warn": NONE,
    },
    {
        "repo": "DarkKitsune/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S_G8-PLEQ8_0",
        "file": "Swift-Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S_G8.basalt",
        "bytes": 114030280841,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Файнтюн Swift-1.5 (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Swift-1.5 fine-tune (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Ajuste fino Swift-1.5 (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Fine-tuning Swift-1.5 (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "Swift-1.5 파인튜닝 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Swift-1.5 ince ayar (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "Swift-1.5 微调（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "knoopx/Swift-1.5-FN-GSQ-RCO-IQ3_S-Basalt",
        "file": "Swift-1.5-FN-GSQ-RCO-IQ3_S.basalt",
        "bytes": 87060906274,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Файнтюн Swift-1.5 (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S.",
            "en": "Swift-1.5 fine-tune (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts.",
            "es": "Ajuste fino Swift-1.5 (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S.",
            "it": "Fine-tuning Swift-1.5 (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S.",
            "ko": "Swift-1.5 파인튜닝 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가.",
            "tr": "Swift-1.5 ince ayar (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları.",
            "zh": "Swift-1.5 微调（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家。",
        },
        "warn": NONE,
    },
    {
        # совпадение имени с паком knoopx — имя на диске с слагем владельца
        # (как делает catalog_add: save_as = «stem-slug»)
        "repo": "jonathan-golden/Swift-1.5-FN-GSQ-RCO-IQ3_S-Basalt",
        "file": "Swift-1.5-FN-GSQ-RCO-IQ3_S.basalt",
        "save_as": "Swift-1.5-FN-GSQ-RCO-IQ3_S-jonathan-golden.basalt",
        "bytes": 87771840383,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Файнтюн Swift-1.5 (Qwen3.8 Flash-Next): эксперты GSQ-RCO IQ3_S.",
            "en": "Swift-1.5 fine-tune (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S experts.",
            "es": "Ajuste fino Swift-1.5 (Qwen3.8 Flash-Next): expertos GSQ-RCO IQ3_S.",
            "it": "Fine-tuning Swift-1.5 (Qwen3.8 Flash-Next): esperti GSQ-RCO IQ3_S.",
            "ko": "Swift-1.5 파인튜닝 (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S 전문가.",
            "tr": "Swift-1.5 ince ayar (Qwen3.8 Flash-Next): GSQ-RCO IQ3_S uzmanları.",
            "zh": "Swift-1.5 微调（Qwen3.8 Flash-Next）：GSQ-RCO IQ3_S 专家。",
        },
        "warn": NONE,
    },
    {
        "repo": "bleachht/Huihui-Qwen3.8-Flash-Next-abliterated-v2-Swift-GSQ-RCO-IQ3_S-MLfix-Basalt",
        "file": "Huihui-Qwen3.8-FN-abl-v2-Swift-GSQ-RCO-IQ3_S-MLfix.basalt",
        "bytes": 87769743134,
        "family": "qwen38-fn-unc", "base": "qwen38-fn", "kind": "unc",
        "desc": {
            "ru": "Файнтюн Huihui Swift (Qwen3.8 Flash-Next, аблитерация): эксперты GSQ-RCO IQ3_S.",
            "en": "Huihui Swift fine-tune (Qwen3.8 Flash-Next, abliterated): GSQ-RCO IQ3_S experts.",
            "es": "Ajuste fino Huihui Swift (Qwen3.8 Flash-Next, abliterado): expertos GSQ-RCO IQ3_S.",
            "it": "Fine-tuning Huihui Swift (Qwen3.8 Flash-Next, abliterato): esperti GSQ-RCO IQ3_S.",
            "ko": "Huihui Swift 파인튜닝 (Qwen3.8 Flash-Next, 어블리터레이션): GSQ-RCO IQ3_S 전문가.",
            "tr": "Huihui Swift ince ayarı (Qwen3.8 Flash-Next, abliterated): GSQ-RCO IQ3_S uzmanları.",
            "zh": "Huihui Swift 微调（Qwen3.8 Flash-Next，去审查）：GSQ-RCO IQ3_S 专家。",
        },
        "warn": NONE,
    },
    {
        "repo": "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-IQ3_S-Q8PLE-Basalt",
        "file": "Qwen3.8-FN-GSQ-RCO-abliterated-IQ3_S-Q8PLE.basalt",
        "bytes": 113491281169,
        "family": "qwen38-fn-unc", "base": "qwen38-fn", "kind": "unc",
        "desc": {
            "ru": "Пак сообщества (Qwen3.8 Flash-Next): аблитерация, эксперты GSQ-RCO IQ3_S, таблица n-gram Q8_0.",
            "en": "Community pack (Qwen3.8 Flash-Next): abliterated, GSQ-RCO IQ3_S experts, Q8_0 n-gram table.",
            "es": "Paquete comunitario (Qwen3.8 Flash-Next): abliterado, expertos GSQ-RCO IQ3_S, tabla n-gram Q8_0.",
            "it": "Pacchetto della community (Qwen3.8 Flash-Next): abliterato, esperti GSQ-RCO IQ3_S, tabella n-gram Q8_0.",
            "ko": "커뮤니티 팩 (Qwen3.8 Flash-Next): 어블리터레이션, GSQ-RCO IQ3_S 전문가, n-gram 테이블 Q8_0.",
            "tr": "Topluluk paketi (Qwen3.8 Flash-Next): abliterated, GSQ-RCO IQ3_S uzmanları, n-gram tablosu Q8_0.",
            "zh": "社区包（Qwen3.8 Flash-Next）：去审查（abliterated），GSQ-RCO IQ3_S 专家，n-gram 表 Q8_0。",
        },
        "warn": NONE,
    },
    {
        "repo": "vincespeed/QFN-3.8-IQ3_S-MTP.basalt",
        "file": "QFN-3.8-IQ3_S-MTP.basalt",
        "bytes": 87889249148,
        "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original",
        "desc": {
            "ru": "Пак сообщества (Qwen3.8 Flash-Next): квантование IQ3_S, MTP-драфтер.",
            "en": "Community pack (Qwen3.8 Flash-Next): IQ3_S quantization, MTP drafter.",
            "es": "Paquete comunitario (Qwen3.8 Flash-Next): cuantización IQ3_S, drafter MTP.",
            "it": "Pacchetto della community (Qwen3.8 Flash-Next): quantizzazione IQ3_S, drafter MTP.",
            "ko": "커뮤니티 팩 (Qwen3.8 Flash-Next): IQ3_S 양자화, MTP 드래프터.",
            "tr": "Topluluk paketi (Qwen3.8 Flash-Next): IQ3_S kuantalama, MTP drafter.",
            "zh": "社区包（Qwen3.8 Flash-Next）：IQ3_S 量化，MTP drafter。",
        },
        "warn": NONE,
    },
    # ---- Muse Glimmer 1.5 30B (official jesdga pack, dense NVFP4)
    # Ada-совместим (docs/models/museglimmer.md: W4A4 widens NVFP4 for FP16
    # tensor cores; 12 GiB card + mapped RAM documented). Проходит условие
    # «запускается на ПК пользователя»: dense, 14.6 GiB весов + spill в RAM.
    {
        "repo": "jesdga/Muse-Glimmer-1.5-Basalt",
        "file": "Muse-Glimmer-1.5-30B-NVFP4.basalt",
        "bytes": 19307681408,
        "family": "museglimmer", "base": "museglimmer", "kind": "original",
        "desc": {
            "ru": "Плотная модель Meta Glimmer (30B): текст, картинки и видео, drafter DFlash 2.",
            "en": "Meta's dense Glimmer model (30B): text, images and video, DFlash 2 drafter.",
            "es": "Modelo denso de Meta Glimmer (30B): texto, imágenes y vídeo, drafter DFlash 2.",
            "it": "Modello denso di Meta Glimmer (30B): testo, immagini e video, drafter DFlash 2.",
            "ko": "Meta Glimmer 조밀 모델 (30B): 텍스트, 이미지, 비디오, DFlash 2 드래프터.",
            "tr": "Meta Glimmer yoğun modeli (30B): metin, görüntü ve video, DFlash 2 drafter.",
            "zh": "Meta Glimmer 密集模型（30B）：文本、图像和视频，DFlash 2 drafter。",
        },
        "req": REQ_1M,
        "warn": NONE,
    },
    # ---- Mistral 5 Nano (MoE 95B, ~7B активных; MXFP4; MTP-драфтер; vision)
    {
        "repo": "jesdga/Mistral-5-Nano-Basalt",
        "file": "Mistral-5-Nano-Preview-MXFP4.basalt",
        "bytes": 59214119810,
        "family": "mistral5", "base": "mistral5", "kind": "original",
        "desc": {
            "ru": "MoE-модель Mistral 5 Nano (95B, ~7B активных): текст и картинки, MTP-драфтер.",
            "en": "Mistral 5 Nano MoE model (95B, ~7B active): text and images, MTP drafter.",
            "es": "Modelo MoE Mistral 5 Nano (95B, ~7B activos): texto e imágenes, drafter MTP.",
            "it": "Modello MoE Mistral 5 Nano (95B, ~7B attivi): testo e immagini, drafter MTP.",
            "ko": "Mistral 5 Nano MoE 모델 (95B, 활성 ~7B): 텍스트와 이미지, MTP 드래프터.",
            "tr": "Mistral 5 Nano MoE modeli (95B, ~7B etkin): metin ve görüntüler, MTP drafter.",
            "zh": "Mistral 5 Nano MoE 模型（95B，~7B 激活）：文本和图片，MTP drafter。",
        },
        "req": REQ_1M_IMG,
        "warn": NONE,
    },
    # ---- DeepSeek V4.1 Flash 1214 STQ (4 уровня; у младшего версия v2)
    {
        "repo": "florian862-art/DeepSeek-V4.1-Flash-1214-STQ-Basalt",
        "file": "DeepSeek-V4.1-Flash-1214-STQ-1.750bpw-v2.basalt",
        "bytes": 300093740257,
        "family": "deepseek41", "base": "deepseek41", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), входной уровень линейки DeepSeek STQ; версия v2 — качество выше, чем у v1.",
            "en": "Smart quantization (STQ), the entry tier of the DeepSeek STQ line; v2 — higher quality than v1.",
            "es": "Cuantización inteligente (STQ), el nivel de entrada de la línea DeepSeek STQ; v2 — mayor calidad que v1.",
            "it": "Cuantizzazione intelligente (STQ), il livello d'ingresso della linea DeepSeek STQ; v2 — qualità superiore a v1.",
            "ko": "STQ 양자화, DeepSeek STQ 라인업 엔트리 레벨; v2 — v1보다 높은 품질.",
            "tr": "STQ kuantalaması, DeepSeek STQ serisinin giriş seviyesi; v2 — v1'den yüksek kalite.",
            "zh": "智能量化（STQ），DeepSeek STQ 系列入门级；v2——质量高于 v1。",
        },
        "req": REQ_1M_IMG,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/DeepSeek-V4.1-Flash-1214-STQ-Basalt",
        "file": "DeepSeek-V4.1-Flash-1214-STQ-2.250bpw.basalt",
        "bytes": 334067602651,
        "family": "deepseek41", "base": "deepseek41", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), средний уровень линейки DeepSeek STQ.",
            "en": "Smart quantization (STQ), the middle tier of the DeepSeek STQ line.",
            "es": "Cuantización inteligente (STQ), el nivel medio de la línea DeepSeek STQ.",
            "it": "Cuantizzazione intelligente (STQ), il livello medio della linea DeepSeek STQ.",
            "ko": "STQ 양자화, DeepSeek STQ 라인업 중급 레벨.",
            "tr": "STQ kuantalaması, DeepSeek STQ serisinin orta seviyesi.",
            "zh": "智能量化（STQ），DeepSeek STQ 系列中等水平。",
        },
        "req": REQ_1M_IMG,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/DeepSeek-V4.1-Flash-1214-STQ-Basalt",
        "file": "DeepSeek-V4.1-Flash-1214-STQ-2.750bpw.basalt",
        "bytes": 368041465051,
        "family": "deepseek41", "base": "deepseek41", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), уровень выше среднего линейки DeepSeek STQ.",
            "en": "Smart quantization (STQ), the upper-middle tier of the DeepSeek STQ line.",
            "es": "Cuantización inteligente (STQ), el nivel medio-alto de la línea DeepSeek STQ.",
            "it": "Cuantizzazione intelligente (STQ), il livello medio-alto della linea DeepSeek STQ.",
            "ko": "STQ 양자화, DeepSeek STQ 라인업 상급 레벨.",
            "tr": "STQ kuantalaması, DeepSeek STQ serisinin orta-üst seviyesi.",
            "zh": "智能量化（STQ），DeepSeek STQ 系列中上水平。",
        },
        "req": REQ_1M_IMG,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/DeepSeek-V4.1-Flash-1214-STQ-Basalt",
        "file": "DeepSeek-V4.1-Flash-1214-STQ-3.250bpw.basalt",
        "bytes": 402015327451,
        "family": "deepseek41", "base": "deepseek41", "kind": "original",
        "desc": {
            "ru": "Умная квантизация (STQ), флагман линейки DeepSeek STQ — качество выше, чем у младших квантов.",
            "en": "Smart quantization (STQ), the flagship of the DeepSeek STQ line — higher quality than the lower quants.",
            "es": "Cuantización inteligente (STQ), el insignia de la línea DeepSeek STQ — calidad superior a los cuantizados inferiores.",
            "it": "Cuantizzazione intelligente (STQ), il fiore all'occhiello della linea DeepSeek STQ — qualità superiore alle quantizzazioni inferiori.",
            "ko": "STQ 양자화, DeepSeek STQ 라인업 플래스그십 — 하위 양자화보다 높은 품질.",
            "tr": "STQ kuantalaması, DeepSeek STQ serisinin amiral gemisi — alt kuantamalardan yüksek kalite.",
            "zh": "智能量化（STQ），DeepSeek STQ 系列旗舰——质量高于较低量化。",
        },
        "req": REQ_1M_IMG,
        "warn": NONE,
    },
    # ---- Muse Glimmer 1.5 30B STQ PAIR1 (плотные; 4 уровня Attn)
    {
        "repo": "florian862-art/Muse-Glimmer-1.5-30B-STQ-Basalt",
        "file": "Muse-Glimmer-1.5-30B-STQ-2.00bpw-Attn2.50.basalt",
        "bytes": 11735059552,
        "family": "museglimmer", "base": "museglimmer", "kind": "original",
        "desc": {
            "ru": "Плотная модель Meta Glimmer (30B), STQ-квантизация, входной уровень линейки.",
            "en": "Meta's dense Glimmer model (30B), STQ quantization, the entry tier of the line.",
            "es": "Modelo denso de Meta Glimmer (30B), cuantización STQ, el nivel de entrada de la línea.",
            "it": "Modello denso di Meta Glimmer (30B), quantizzazione STQ, il livello d'ingresso della linea.",
            "ko": "Meta Glimmer 조밀 모델 (30B), STQ 양자화, 라인업 엔트리 레벨.",
            "tr": "Meta Glimmer yoğun modeli (30B), STQ kuantalaması, serinin giriş seviyesi.",
            "zh": "Meta Glimmer 密集模型（30B），STQ 量化，系列入门级。",
        },
        "req": REQ_1M,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/Muse-Glimmer-1.5-30B-STQ-Basalt",
        "file": "Muse-Glimmer-1.5-30B-STQ-2.50bpw-Attn3.00.basalt",
        "bytes": 13305826627,
        "family": "museglimmer", "base": "museglimmer", "kind": "original",
        "desc": {
            "ru": "Плотная модель Meta Glimmer (30B), STQ-квантизация — уровень для карт 12 ГБ.",
            "en": "Meta's dense Glimmer model (30B), STQ quantization — the tier for 12 GB cards.",
            "es": "Modelo denso de Meta Glimmer (30B), cuantización STQ — el nivel para tarjetas de 12 GB.",
            "it": "Modello denso di Meta Glimmer (30B), quantizzazione STQ — il livello per schede da 12 GB.",
            "ko": "Meta Glimmer 조밀 모델 (30B), STQ 양자화 — 12 GB 카드 레벨.",
            "tr": "Meta Glimmer yoğun modeli (30B), STQ kuantalaması — 12 GB kartlar seviyesi.",
            "zh": "Meta Glimmer 密集模型（30B），STQ 量化——12 GB 显卡级别。",
        },
        "req": REQ_1M,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/Muse-Glimmer-1.5-30B-STQ-Basalt",
        "file": "Muse-Glimmer-1.5-30B-STQ-3.00bpw-Attn3.50.basalt",
        "bytes": 14878690804,
        "family": "museglimmer", "base": "museglimmer", "kind": "original",
        "desc": {
            "ru": "Плотная модель Meta Glimmer (30B), STQ-квантизация — оптимальный уровень для карт 16 ГБ.",
            "en": "Meta's dense Glimmer model (30B), STQ quantization — the optimal tier for 16 GB cards.",
            "es": "Modelo denso de Meta Glimmer (30B), cuantización STQ — el nivel óptimo para tarjetas de 16 GB.",
            "it": "Modello denso di Meta Glimmer (30B), quantizzazione STQ — il livello ottimale per schede da 16 GB.",
            "ko": "Meta Glimmer 조밀 모델 (30B), STQ 양자화 — 16 GB 카드에 최적의 레벨.",
            "tr": "Meta Glimmer yoğun modeli (30B), STQ kuantalaması — 16 GB kartlar için optimal seviye.",
            "zh": "Meta Glimmer 密集模型（30B），STQ 量化——16 GB 显卡的最优级别。",
        },
        "req": REQ_1M,
        "warn": NONE,
    },
    {
        "repo": "florian862-art/Muse-Glimmer-1.5-30B-STQ-Basalt",
        "file": "Muse-Glimmer-1.5-30B-STQ-3.50bpw-Attn4.00.basalt",
        "bytes": 16449457670,
        "family": "museglimmer", "base": "museglimmer", "kind": "original",
        "desc": {
            "ru": "Плотная модель Meta Glimmer (30B), STQ-квантизация: флагман — качество выше NVFP4 при меньшем файле.",
            "en": "Meta's dense Glimmer model (30B), STQ quantization: the flagship — higher quality than NVFP4 with a smaller file.",
            "es": "Modelo denso de Meta Glimmer (30B), cuantización STQ: el insignia — calidad superior a NVFP4 con un archivo más pequeño.",
            "it": "Modello denso di Meta Glimmer (30B), quantizzazione STQ: il fiore all'occhiello — qualità superiore a NVFP4 con un file più piccolo.",
            "ko": "Meta Glimmer 조밀 모델 (30B), STQ 양자화: 플래스그십 — NVFP4보다 높은 품질, 더 작은 파일.",
            "tr": "Meta Glimmer yoğun modeli (30B), STQ kuantalaması: amiral gemisi — NVFP4'ten yüksek kalite, daha küçük dosya.",
            "zh": "Meta Glimmer 密集模型（30B），STQ 量化：旗舰——质量高于 NVFP4，文件更小。",
        },
        "req": REQ_1M,
        "warn": NONE,
    },
]

FAMILY_RU = {
    "qwen4": "Qwen4 35B",
    "qwen38-27b": "Qwen3.8 27B",
    "qwen36": "Qwen3.6 35B",
    "qwen38-fn": "Qwen3.8 Flash-Next",
    "deepseek41": "DeepSeek V4.1 Flash",
    "hy4": "Hy4 flash",
    "inkling2": "Inkling 2 Mini",
    "ernie55": "ERNIE 5.5 Flash",
    "gemma4": "Gemma 4",
    "museglimmer": "Muse Glimmer 1.5",
    "mistral5": "Mistral 5 Nano",
}


def mem_for(entry: dict, lang: str) -> dict:
    """Новая колонка VRAM+RAM: размер экспертов (или полная память у плотных).

    mem_bytes — то же значение числом (байты): по нему UI решает, помещается
    ли пак в память этого ПК (VRAM+RAM железа), и рисует плашку «рекомендуется».
    """
    disk = entry.get("save_as") or entry["file"]
    if disk in DENSE_FILES:
        total = entry["bytes"] + SERVICE_BYTES
        return {"total": human(total, lang), "note": MEM_NOTE_DENSE[lang], "mem_bytes": total}
    eb = EXPERT_BYTES.get(entry["file"])
    if eb is None:
        raise SystemExit(f"нет размера экспертов для {entry['file']}")
    return {"total": human(eb, lang), "note": MEM_NOTE_EXPERT[lang].replace("{e}", human(eb, lang)), "mem_bytes": eb}


def build_catalog(lang: str, base_entries: list) -> list:
    # base уже может содержать NEW_ENTRIES с предыдущего запуска генератора —
    # фильтруем по имени на диске, чтобы повторный запуск не задвоил записи
    # (идемпотентность: генератор читает catalog-ru.json как базу и дописывает
    # NEW_ENTRIES сверху).
    new_disk = {n.get("save_as") or n["file"] for n in NEW_ENTRIES}
    base_entries = [e for e in base_entries if e["file"] not in new_disk]
    out = []
    for e in base_entries:
        ov = OVERRIDES.get(e["file"], {})
        ne = dict(e)
        if "desc" in ov:
            ne["desc"] = ov["desc"][lang]
        if "req" in ov:
            ne["req"] = ov["req"][lang]
        if "warn" in ov:
            ne["warn"] = ov["warn"][lang]
        m = mem_for(e, lang)
        ne["mem"] = {"total": m["total"], "note": m["note"]}
        ne["mem_bytes"] = m["mem_bytes"]
        # статическая рекомендация убрана: плашку в UI рисует железо
        # (mem_bytes против VRAM+RAM этого ПК), не флаг из каталога
        ne["rec"] = False
        # ключевый порядок как в существующих записях
        ordered = {k: ne[k] for k in ["repo", "file", "src", "bytes", "family", "base",
                                     "kind", "desc", "req", "warn", "rec", "family_ru",
                                     "human", "mem", "mem_bytes"]}
        out.append(ordered)
    # новые паки: с привязкой после указанной записи либо в конец
    pending = [n for n in NEW_ENTRIES if "after" not in n]
    for n in NEW_ENTRIES:
        if "after" not in n:
            continue
        row = make_row(n, lang)
        idx = next(i for i, x in enumerate(out) if x["file"] == n["after"])
        out.insert(idx + 1, row)
    # остальное (community) — в конец: рендер сгруппирует по base сам
    for n in pending:
        out.append(make_row(n, lang))
    return out


def make_row(n: dict, lang: str) -> dict:
    disk = n.get("save_as") or n["file"]
    m = mem_for(n, lang)
    row = {
        "repo": n["repo"],
        "file": disk,                      # имя на диске = ключ закачки
        "src": n["file"],                  # имя файла в репозитории HF
        "bytes": n["bytes"],
        "family": n["family"],
        "base": n["base"],
        "kind": n["kind"],
        "desc": n["desc"][lang],
        "req": n.get("req", NONE)[lang] if "req" in n else None,
        "warn": n["warn"][lang],
        "rec": False,
        "family_ru": FAMILY_RU[n["base"]],
        "human": human(n["bytes"], lang),
        "mem": {"total": m["total"], "note": m["note"]},
        "mem_bytes": m["mem_bytes"],
    }
    return row


def main():
    with open(os.path.join(ASSETS, "catalog-ru.json"), encoding="utf-8") as f:
        base = json.load(f)
    # байты во всех языках должны совпадать (проверка целостности)
    for lang in LANGS:
        with open(os.path.join(ASSETS, f"catalog-{lang}.json"), encoding="utf-8") as f:
            data = json.load(f)
        assert len(data) == len(base), lang
        for a, b in zip(data, base):
            assert a["file"] == b["file"] and a["bytes"] == b["bytes"], (lang, a["file"])

    for lang in LANGS:
        cat = build_catalog(lang, base)
        path = os.path.join(ASSETS, f"catalog-{lang}.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(cat, f, ensure_ascii=False)
        print(f"{path}: {len(cat)} записей")

    # alias-by-file.json: ключ — имя на диске; поля как у существующих записей
    alias_path = os.path.join(ASSETS, "alias-by-file.json")
    with open(alias_path, encoding="utf-8") as f:
        alias = json.load(f)
    for lang in ["ru"]:
        cat = build_catalog(lang, base)
        for row in cat:
            key = row["file"]
            if key in alias:
                continue
            alias[key] = {
                "repo": row["repo"],
                "file": row["src"],
                "bytes": row["bytes"],
                "family": row["family"],
                "base": row["base"],
                "kind": row["kind"],
                "rec": row["rec"],
                "desc": row["desc"],
                # mem_bytes — как в catalog-*.json: терминал и проверка
                # «помещается ли» берут память пака из этой записи
                "mem_bytes": row["mem_bytes"],
            }
            if row.get("src") != key:
                alias[key]["save_as"] = key
    # порядок ключей — как в каталоге
    order = [row["file"] for row in build_catalog("ru", base)]
    alias = {k: alias[k] for k in order if k in alias}
    with open(alias_path, "w", encoding="utf-8") as f:
        json.dump(alias, f, ensure_ascii=False)
    print(f"{alias_path}: {len(alias)} ключей")


if __name__ == "__main__":
    main()