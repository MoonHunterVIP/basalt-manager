// Одноразовый генератор арта установщика Windows (партия W6): арты
// коммитятся в installer/art/, генератор — для пересборки при смене логотипа.
//
// Алгоритм логотипа скопирован из rust/panel/src/tray.rs (порт Python
// _render_icon: гексагональные кольца, градиент ember, суперсэмплинг 2×2,
// banker's rounding) — рендер идентичен значку трея и .desktop-иконке.
//
// Сборка и запуск (хост, linux):
//   rustc -O tools/gen-installer-art.rs -o /tmp/opencode/gen-art
//   /tmp/opencode/gen-art [каталог_арта]        # по умолчанию installer/art
//
// Результаты:
//   wizard.bmp       — картинка мастера Inno (656×1256, 24-бит BMP). Inno держит
//                      пропорции 164:314 (левая картинка страниц «Добро
//                      пожаловать» и «Установка завершена»), а область картинки
//                      при 250% DPI — 534×1022, поэтому рисуем в 4 раза больше
//                      классики: downsampling даёт чёткость на любом DPI.
//                      Состав: фон панели (#0a0d12 → #0e1219) с дизерингом,
//                      сетка сот как на карте эксперта, логотип с ember-
//                      свечением, ember-полоса внизу;
//   wizard-small.bmp — маленькая картинка мастера (176×176, квадрат — область
//                      58×58 при 100% DPI и 159×159 при 250%): логотип в шапке
//                      внутренних страниц;
//   icon.ico         — значок 256px (BMP-in-ICO, 32bpp с альфой) — SetupIconFile
//                      установщика и ресурс MAINICONexe (installer/icon.rc);
//   info.txt         — страница «Что устанавливается» (InfoBeforeFile): RU+EN,
//                      UTF-8 (Inno 6.3+ принимает .txt; RTF с \u-кодами ломался).
//
// Только stdlib: никаких крейтов (BMP/ICO/RTF пишутся руками).

// ------------------------------------------------------- логотип (tray.rs)

const SIDE: f64 = 8.1; // сторона гексагона из svg
const MARK_RING: [((f64, f64), (u8, u8, u8)); 6] = [
    ((47.585, 32.0), (44, 53, 62)),
    ((39.795, 45.5), (34, 42, 49)),
    ((24.205, 45.5), (44, 53, 62)),
    ((16.415, 32.0), (34, 42, 49)),
    ((24.205, 18.5), (58, 69, 80)),
    ((39.795, 18.5), (44, 53, 62)),
];
const MARK_CENTER: (f64, f64) = (32.0, 32.0); // гексагон с градиентом ember
const EMBER: [(u8, u8, u8); 3] = [(255, 197, 102), (242, 102, 43), (201, 70, 28)];

/// Шесть вершин правильного «остриём кверху» гексагона с центром (cx, cy)
/// и стороной `side`.
fn hexagon(cx: f64, cy: f64, side: f64) -> [(f64, f64); 6] {
    let w = side * 3.0f64.sqrt() / 2.0;
    [
        (cx, cy - side),
        (cx + w, cy - side / 2.0),
        (cx + w, cy + side / 2.0),
        (cx, cy + side),
        (cx - w, cy + side / 2.0),
        (cx - w, cy - side / 2.0),
    ]
}

/// Гексагоны логотипа: поле 64×64, сторона SIDE (как в svg и tray.rs).
fn hex_points(cx: f64, cy: f64) -> [(f64, f64); 6] {
    hexagon(cx, cy, SIDE)
}

/// Точка внутри выпуклого многоугольника (трассировка лучом вправо).
fn inside(px: f64, py: f64, pts: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// round() в Python — «banker's rounding»: половинки на чётное.
fn py_round(x: f64) -> f64 {
    let f = x.floor();
    let frac = x - f;
    if frac > 0.5 {
        f + 1.0
    } else if frac < 0.5 {
        f
    } else if (f as i64) % 2 == 0 {
        f
    } else {
        f + 1.0
    }
}

fn lerp3(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    (
        py_round(a.0 as f64 + ((b.0 as f64) - (a.0 as f64)) * t) as u8,
        py_round(a.1 as f64 + ((b.1 as f64) - (a.1 as f64)) * t) as u8,
        py_round(a.2 as f64 + ((b.2 as f64) - (a.2 as f64)) * t) as u8,
    )
}

/// Смешивает пиксель с цветом `src` поверх текущего: a — прозрачность 0..1.
fn blend(px: &mut [u8; 3], src: (u8, u8, u8), a: f64) {
    if a <= 0.0 {
        return;
    }
    let a = a.min(1.0);
    for (ch, src) in px.iter_mut().zip([src.0, src.1, src.2]) {
        *ch = py_round(*ch as f64 * (1.0 - a) + src as f64 * a) as u8;
    }
}

/// Рендерит логотип заданного размера в RGBA (суперсэмплинг 2×2); результат
/// — size*size*4 байт. Фон — скруглённый прямоугольник #0E1114 (как у значка
/// трея); вне него — прозрачные пиксели.
fn render_icon(size: usize) -> Vec<u8> {
    let ss = 2usize; // суперсэмплинг 2×2
    let bw = size * ss;
    let bh = size * ss;
    let k = 64.0 / bw as f64; // масштаб поля 64×64 в пиксели
    let ring: [(Vec<(f64, f64)>, (u8, u8, u8)); 6] = std::array::from_fn(|i| {
        let ((cx, cy), col) = MARK_RING[i];
        (hex_points(cx, cy).to_vec(), col)
    });
    let center = hex_points(MARK_CENTER.0, MARK_CENTER.1);
    let xs: Vec<f64> = center.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = center.iter().map(|p| p.1).collect();
    let (x0, x1) = (
        xs.iter().cloned().fold(f64::INFINITY, f64::min),
        xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
    );
    let (y0, y1) = (
        ys.iter().cloned().fold(f64::INFINITY, f64::min),
        ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
    );
    let mut buf = vec![0u8; bw * bh * 4];
    for y in 0..bh {
        let vy = (y as f64 + 0.5) * k;
        for x in 0..bw {
            let vx = (x as f64 + 0.5) * k;
            // скруглённый прямоугольник фона
            let dx = (14.0 - vx).max(0.0).max(vx - (64.0 - 14.0));
            let dy = (14.0 - vy).max(0.0).max(vy - (64.0 - 14.0));
            if dx * dx + dy * dy > 14.0 * 14.0 {
                continue;
            }
            let mut col = (14u8, 17u8, 20u8); // #0E1114
            for (pts, c) in &ring {
                if inside(vx, vy, pts) {
                    col = *c;
                }
            }
            if inside(vx, vy, &center) {
                let mut t = ((vx - x0) / (x1 - x0).max(1e-6) + (vy - y0) / (y1 - y0).max(1e-6)) / 2.0;
                t = t.min(1.0).max(0.0);
                col = if t < 0.55 {
                    lerp3(EMBER[0], EMBER[1], t / 0.55)
                } else {
                    lerp3(EMBER[1], EMBER[2], (t - 0.55) / 0.45)
                };
            }
            let i = (y * bw + x) * 4;
            buf[i] = col.0;
            buf[i + 1] = col.1;
            buf[i + 2] = col.2;
            buf[i + 3] = 255;
        }
    }
    // даунсемплинг ss×ss → итоговый размер
    let mut out = vec![0u8; size * size * 4];
    let n = (ss * ss) as u32;
    for oy in 0..size {
        for ox in 0..size {
            let (mut rs, mut gs, mut bs, mut als) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..ss {
                let base = ((oy * ss + sy) * bw + ox * ss) * 4;
                for sx in 0..ss {
                    let i = base + sx * 4;
                    rs += buf[i] as u32;
                    gs += buf[i + 1] as u32;
                    bs += buf[i + 2] as u32;
                    als += buf[i + 3] as u32;
                }
            }
            let i = (oy * size + ox) * 4;
            out[i] = (rs / n) as u8;
            out[i + 1] = (gs / n) as u8;
            out[i + 2] = (bs / n) as u8;
            out[i + 3] = (als / n) as u8;
        }
    }
    out
}

// ------------------------------------------------------------- BMP/ICO/RTF

/// 24-бит BMP (bottom-up, BGR, строки выравниваются по 4 байтам).
fn write_bmp(path: &std::path::Path, w: usize, h: usize, px: &[[u8; 3]]) {
    let row = (w * 3 + 3) / 4 * 4;
    let mut data = Vec::with_capacity(row * h);
    for y in (0..h).rev() {
        for x in 0..w {
            let c = px[y * w + x];
            data.extend_from_slice(&[c[2], c[1], c[0]]); // BGR
        }
        data.extend(std::iter::repeat(0u8).take(row - w * 3));
    }
    let pixel_off = 14u32 + 40u32;
    let file_size = pixel_off as usize + data.len();
    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 4]); // reserved
    out.extend_from_slice(&pixel_off.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes()); // INFOHEADER
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&24u16.to_le_bytes()); // bpp
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(data.len() as i32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // ppm + clrUsed + clrImportant
    out.extend_from_slice(&data);
    std::fs::write(path, out).expect("bmp");
}

/// ICO 256px из RGBA: BMP-in-ICO (BITMAPINFOHEADER с удвоенной высотой —
/// XOR-слой BGRA + AND-маска; альфа в XOR-слое — Vista+). Классический
/// контейнер, windres и Inno читают его без вопросов.
fn write_ico(path: &std::path::Path, size: usize, rgba: &[u8]) {
    let row = size * 4;
    let mask_row = size / 8; // битов, кратность 4 байтам: 256/8 = 32 ✓
    let xor_len = row * size;
    let mask_len = mask_row * size;
    let img_len = 40 + xor_len + mask_len;
    let mut out: Vec<u8> = vec![0, 0, 1, 0, 1, 0]; // reserved, type=ICO, count=1
    let w8 = if size >= 256 { 0u8 } else { size as u8 };
    out.push(w8); // ширина (256 → 0)
    out.push(w8); // высота
    out.push(0); // цветов
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bitcount
    out.extend_from_slice(&(img_len as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // смещение данных
    // BITMAPINFOHEADER: высота ×2 (XOR + AND)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&0u32.to_le_bytes()); // sizeImage
    out.extend_from_slice(&[0u8; 16]);
    // XOR-слой: bottom-up, BGR + альфа
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            out.push(rgba[i + 2]); // B
            out.push(rgba[i + 1]); // G
            out.push(rgba[i]); // R
            out.push(rgba[i + 3]); // A
        }
    }
    // AND-маска: все нули (непрозрачные пиксели; альфа решает всё)
    out.extend(std::iter::repeat(0u8).take(mask_len));
    std::fs::write(path, out).expect("ico");
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "installer/art".to_string());
    std::fs::create_dir_all(&dir).expect("каталог арта");

    // 1. wizard.bmp — 1664×640 (внешний баннер современного стиля мастера):
    //    градиент фона панели, сетка сот, логотип 320px с ember-свечением,
    //    ember-полоса внизу
    let (w, h) = (656usize, 1256usize);
    let top = [10u8, 13u8, 18u8]; // #0a0d12
    let bot = [14u8, 18u8, 25u8]; // #0e1219
    let mut px = vec![[0u8; 3]; w * h];
    // Диффузия по ±0.5 LSB: фон — почти чёрный градиент всего в 4 уровня на
    // канал, без шума по вертикали идут заметные полосы (640 px высоты).
    let mut noise = 0x9e37_79b9u32;
    for y in 0..h {
        let t = y as f64 / (h - 1) as f64;
        for x in 0..w {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let d = ((noise >> 13) as f64 / 262144.0) - 0.5; // -0.5 .. +0.5
            px[y * w + x] = [
                py_round(top[0] as f64 + (bot[0] - top[0]) as f64 * t + d) as u8,
                py_round(top[1] as f64 + (bot[1] - top[1]) as f64 * t + d) as u8,
                py_round(top[2] as f64 + (bot[2] - top[2]) as f64 * t + d) as u8,
            ];
        }
    }
    // Сетка сот — та же геометрия, что на карте экспертов панели: соты
    // «остриём кверху», ряды со сдвигом на полсоты. Рисуем тонкую обводку
    // только внутри прямоугольника соты (проверять по всему полю — лишнее).
    // Палитра и яркость линии берутся из колец логотипа, поэтому узор читается
    // как часть бренда, а не как случайный шум.
    let cell = w as f64 / 12.0; // сторона соты: 12 сот по ширине картинки
    let stroke = w as f64 / 410.0; // толщина обводки (~1.6 px у классики)
    let hex_w = cell * 3.0f64.sqrt();
    let mut row = 0usize;
    let mut seed = 0x5eed_1234u32; // детерминированный ПСЧ: арт воспроизводим
    let mut cy = cell * 0.5;
    while cy < h as f64 + cell {
        let offset = if row % 2 == 1 { hex_w / 2.0 } else { 0.0 };
        let mut cx = -hex_w + offset;
        while cx < w as f64 + hex_w {
            seed = seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let col = MARK_RING[((seed >> 16) % MARK_RING.len() as u32) as usize].1;
            let alpha = 0.08 + ((seed >> 8) & 0x3f) as f64 * 0.0022; // 0.08..0.22
            let outer = hexagon(cx, cy, cell);
            let inner = hexagon(cx, cy, cell - stroke);
            let x0 = (cx - hex_w / 2.0 - 1.0).max(0.0) as usize;
            let x1 = (cx + hex_w / 2.0 + 1.0).min(w as f64 - 1.0) as usize;
            let y0 = (cy - cell - 1.0).max(0.0) as usize;
            let y1 = (cy + cell + 1.0).min(h as f64 - 1.0) as usize;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (vx, vy) = (x as f64 + 0.5, y as f64 + 0.5);
                    if inside(vx, vy, &outer) && !inside(vx, vy, &inner) {
                        blend(&mut px[y * w + x], col, alpha);
                    }
                }
            }
            cx += hex_w;
        }
        cy += cell * 1.5;
        row += 1;
    }
    // Мягкое ember-свечение под логотипом: квадратичное затухание от центра
    let logo_size = w * 5 / 8;
    let (lx, ly) = ((w - logo_size) / 2, (h - logo_size) / 2 - h / 16);
    let gcx = lx as f64 + logo_size as f64 / 2.0;
    let gcy = ly as f64 + logo_size as f64 / 2.0;
    let radius = logo_size as f64 * 1.15;
    for y in 0..h {
        for x in 0..w {
            let dx = x as f64 - gcx;
            let dy = y as f64 - gcy;
            let d = (dx * dx + dy * dy).sqrt() / radius;
            if d >= 1.0 {
                continue;
            }
            blend(&mut px[y * w + x], EMBER[1], (1.0 - d) * (1.0 - d) * 0.30);
        }
    }
    // логотип: альфа-смешивание (прозрачные пиксели фона не трогаем)
    let logo = render_icon(logo_size);
    for y in 0..logo_size {
        for x in 0..logo_size {
            let i = (y * logo_size + x) * 4;
            if logo[i + 3] == 0 {
                continue;
            }
            let a = logo[i + 3] as f64 / 255.0;
            let p = &mut px[(ly + y) * w + (lx + x)];
            blend(
                p,
                (logo[i], logo[i + 1], logo[i + 2]),
                a,
            );
        }
    }
    // ember-полоса внизу (градиент EMBER по ширине)
    for y in (h - w / 40)..h {
        for x in 0..w {
            let t = x as f64 / (w - 1) as f64;
            let c = if t < 0.5 {
                lerp3(EMBER[0], EMBER[1], t / 0.5)
            } else {
                lerp3(EMBER[1], EMBER[2], (t - 0.5) / 0.5)
            };
            px[y * w + x] = [c.0, c.1, c.2];
        }
    }
    write_bmp(&std::path::Path::new(&dir).join("wizard.bmp"), w, h, &px);

    // 2. wizard-small.bmp — 176×176 (WizardSmallImageFile): логотип по центру
    //    на фоне панели + тонкая ember-рамка снизу. Квадрат: Inno сохраняет
    //    пропорции, а область под 250% DPI — 159×159, поэтому рисуем с запасом.
    let (sw, sh) = (176usize, 176usize);
    let mut spx = vec![[10u8, 13u8, 18u8]; sw * sh]; // #0a0d12
    let small = sw * 3 / 4;
    let logo_s = render_icon(small);
    let (lx, ly) = ((sw - small) / 2, (sh - small) / 2);
    for y in 0..small {
        for x in 0..small {
            let i = (y * small + x) * 4;
            if logo_s[i + 3] == 0 {
                continue;
            }
            let a = logo_s[i + 3] as f64 / 255.0;
            let p = &mut spx[(ly + y) * sw + (lx + x)];
            blend(p, (logo_s[i], logo_s[i + 1], logo_s[i + 2]), a);
        }
    }
    for y in (sh - sh / 35)..sh {
        for x in 0..sw {
            let t = x as f64 / (sw - 1) as f64;
            let c = if t < 0.5 {
                lerp3(EMBER[0], EMBER[1], t / 0.5)
            } else {
                lerp3(EMBER[1], EMBER[2], (t - 0.5) / 0.5)
            };
            spx[y * sw + x] = [c.0, c.1, c.2];
        }
    }
    write_bmp(&std::path::Path::new(&dir).join("wizard-small.bmp"), sw, sh, &spx);

    // 3. icon.ico — 256px, BMP-in-ICO
    write_ico(
        &std::path::Path::new(&dir).join("icon.ico"),
        256,
        &render_icon(256),
    );

    // 4. info.txt — страница информации мастера (RU + EN). UTF-8 с BOM:
    // Inno Setup 6 без BOM читает .txt как ANSI и кириллица превращается в
    // кракозябры (та же причина, по которой BOM нужен .iss).
    //
    // Описание стандартное: что это за программа, что произойдёт во время
    // установки и на что обратить внимание. Папку установки НЕ указываем —
    // её спрашивает следующий шаг мастера (Выбор папки), и прежний текст с
    // %LOCALAPPDATA%...\Basalt Manager противоречил этому шагу.
    //
    // Два языка подряд — потому что InfoBeforeFile в Inno один на все языки
    // мастера; язык мастер спрашивает отдельно.
    let ru = [
        "Basalt Manager — панель управления локальным LLM-сервером Basalt.\n",
        "\n",
        "Менеджер определяет вашу видеокарту, устанавливает подходящий движок, скачивает модели, запускает сервер и показывает мониторинг — всё в одном окне.\n",
        "\n",
        "Что произойдёт во время установки:\n",
        "• На следующем шаге мастер спрашивает корневую папку Basalt. В неё лягут подпапки manager (программа), engine (движок) и models (модели); настройки и журнал — в state. По умолчанию это %LOCALAPPDATA%\\Programs\\Basalt.\n",
        "• Ярлык будет создан в меню «Пуск».\n",
        "• На странице задач отметьте нужное: «Автозапуск» (значок в трее, без окна браузера), «Запустить Basalt Manager» и «Прочитать README». Две последние по умолчанию сняты.\n",
        "\n",
        "Обратите внимание:\n",
        "• Движок и модели не входят в установщик: при первом запуске панель предложит скачать сборку движка под вашу видеокарту, модели скачиваются в разделе «Модели».\n",
        "• При удалении панель спросит про настройки, модели и движок; логи удаляются всегда.\n",
    ];
    let en = [
        "Basalt Manager — a control panel for the local Basalt LLM server.\n",
        "\n",
        "The manager detects your graphics card, installs a matching engine, downloads models, starts the server and shows monitoring — all in one window.\n",
        "\n",
        "What happens during setup:\n",
        "• The next wizard step asks for the Basalt root folder. It gets manager (the program), engine and models subfolders; settings and logs go to state. The default is %LOCALAPPDATA%\\Programs\\Basalt.\n",
        "• A shortcut is created in the Start menu.\n",
        "• On the tasks page tick what you need: \"Autostart\" (a tray icon, no browser window), \"Start Basalt Manager\" and \"Read the README\". The last two are off by default.\n",
        "\n",
        "Please note:\n",
        "• The engine and models are not part of the installer: on first launch the panel offers to download an engine build for your graphics card; models are downloaded in the \"Models\" section.\n",
        "• When uninstalling, the panel asks about settings, models and the engine; logs are always deleted.\n",
    ];
    let mut body = String::new();
    for text in ru.iter() {
        body.push_str(text);
    }
    body.push_str("\n----------------------------------------\n\n");
    for text in en.iter() {
        body.push_str(text);
    }
    let mut file: Vec<u8> = Vec::with_capacity(3 + body.len());
    file.extend_from_slice(&[0xEF, 0xBB, 0xBF]); // UTF-8 BOM — см. комментарий выше
    file.extend_from_slice(body.as_bytes());
    std::fs::write(std::path::Path::new(&dir).join("info.txt"), file).expect("info.txt");

    for name in ["wizard.bmp", "wizard-small.bmp", "icon.ico", "info.txt"] {
        let p = std::path::Path::new(&dir).join(name);
        println!("{}: {} байт", p.display(), std::fs::metadata(&p).unwrap().len());
    }

}