//! Basalt terminal — команда `basalt`: запуск, мониторинг, модели и клиенты
//! сервера Basalt.
//!
//! Грамматика команд — как у терминала Strata (`strata ...` → `basalt ...`):
//! `launch`, `status`, `monitor`, `serve`, `models`, `download(s)`, `connect`,
//! `doctor`, `logs`, `update`. Функционал — из десктоп-панели Basalt Manager:
//! тот же код ядра (rust/panel как библиотека), те же папки и настройки, тот
//! же каталог моделей с Hugging Face и те же форки движка под видеокарту.
//!
//! Коды возврата (как у argparse и strata): 0 — успех, 1 — ошибка,
//! 2 — ошибка синтаксиса. Язык вывода — настройка `ui_lang` или `--lang`
//! (терминал v1: ru/en).

mod args;
mod connect;
mod downloads;
mod doctor;
mod env;
mod i18n;
mod launch;
mod logs;
mod models;
mod monitor;
mod monitor_tui;
mod out;
mod plan;
mod presets;
mod serve;
mod status;
mod update;
mod wizard;

use env::Env;
use i18n::tr;

fn main() {
    // Консоль — на UTF-8 (иначе русский текст справки — кракозябры в консоли
    // с CP866/CP1251); тот же вызов, что у панели.
    #[cfg(windows)]
    basalt_manager_panel::win::set_console_utf8();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&argv));
}

fn run(argv: &[String]) -> i32 {
    // глобальные флаги до команды: --version, --help, --lang
    let mut lang_override: Option<String> = None;
    let mut cmd: Option<&str> = None;
    let mut i = 0usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--version" | "-V" => {
                println!(
                    "basalt {} (ядро {} · rust {})",
                    env!("CARGO_PKG_VERSION"),
                    basalt_manager_panel::state::MANAGER_VERSION,
                    rustc_semver()
                );
                return 0;
            }
            "--help" | "-h" => {
                print!("{}", usage(lang_override.as_deref()));
                return 0;
            }
            "--lang" => {
                match argv.get(i + 1) {
                    Some(l) => lang_override = Some(l.clone()),
                    None => {
                        eprintln!("basalt: --lang требует значение (ru или en)");
                        return 2;
                    }
                }
                i += 2;
            }
            s if s.starts_with('-') => {
                eprintln!("basalt: неизвестный флаг {s} — см. `basalt --help`");
                return 2;
            }
            _ => {
                cmd = Some(argv[i].as_str());
                i += 1;
                break;
            }
        }
    }
    let Some(cmd) = cmd else {
        // голый `basalt` в интерактивном терминале — мастер запуска (как
        // strata); в пайпе/редиректе — справка и код 2
        if wizard::interactive() {
            let env = Env::load(lang_override.as_deref());
            return wizard::run(&env);
        }
        eprint!("{}", usage(lang_override.as_deref()));
        return 2;
    };
    let rest = &argv[i..];
    let env = Env::load(lang_override.as_deref());
    let lang = env.lang.clone();
    let code = match cmd {
        "launch" => launch::run(&env, rest),
        "status" => status::run(&env, rest),
        "monitor" => monitor::run(&env, rest),
        "serve" => serve::run(&env, rest),
        "models" => models::run(&env, rest),
        "download" => downloads::download(&env, rest),
        "downloads" => downloads::run(&env, rest),
        "connect" => connect::run(&env, rest),
        "doctor" => doctor::run(&env, rest),
        "logs" => logs::run(&env, rest),
        "update" => update::run(&env, rest),
        other => {
            let ru = format!("basalt: неизвестная команда «{other}» — см. `basalt --help`");
            let en = format!("basalt: unknown command «{other}» — see `basalt --help`");
            eprintln!("{}", tr(&lang, &ru, &en));
            2
        }
    };
    code
}

/// Версия rustc сборки — из option_env (cargo не ставит без скрипта сборки),
/// поэтому показываем то, что знаем точно: ядро и пакет.
fn rustc_semver() -> &'static str {
    option_env!("RUSTC_SEMVER").unwrap_or("—")
}

fn usage(lang_override: Option<&str>) -> String {
    // язык справки: --lang или настройка (окружение ещё не загружено —
    // читаем settings.json напрямую, дёшево)
    let lang = lang_override
        .map(str::to_string)
        .unwrap_or_else(|| {
            let st = basalt_manager_panel::paths::read_json(
                &basalt_manager_panel::paths::state_dir().join("settings.json"),
            );
            st.get("ui_lang")
                .and_then(|v| v.as_str())
                .unwrap_or("ru")
                .to_string()
        });
    let lang = if lang == "ru" { "ru" } else { "en" };
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    let c = |name: &str, ru: &str, en: &str| {
        format!("  {name:<10}  {}\n", t(ru, en))
    };
    format!(
        "\
usage: basalt [--version] [--help] [--lang ru|en] <command> [options]

{launch}{status}{monitor}{serve}{models}{download}{downloads}{connect}{doctor}{logs}{update}
{hint}",
        launch = c("launch", "настроить, запустить и наблюдать сервер (главная команда)",
                   "set up, serve and watch the server (the main command)"),
        status = c("status", "состояние сервера: модель, адрес, ключ, метрики",
                   "server state: model, address, key, metrics"),
        monitor = c("monitor", "монитор: железо и показатели движка (снимок)",
                    "monitor: hardware and engine metrics (snapshot)"),
        serve = c("serve", "сервер в этом окне (foreground; Ctrl+C — стоп)",
                  "server in this window (foreground; Ctrl+C stops)"),
        models = c("models", "установленные модели и каталог Hugging Face",
                   "installed models and the Hugging Face catalog"),
        download = c("download", "скачать пак из каталога (с прогрессом)",
                     "download a catalog pack (with progress)"),
        downloads = c("downloads", "очередь закачек: list, pause, resume, cancel",
                      "download queue: list, pause, resume, cancel"),
        connect = c("connect", "подключение приложений: конфиги и проверка",
                    "client apps: configs and checks"),
        doctor = c("doctor", "проверка ПК: видеокарта, форк, диск, модели (read-only)",
                   "PC check: card, fork, disk, models (read-only)"),
        logs = c("logs", "журнал сервера: хвост или слежение (--follow)",
                 "server log: tail or follow (--follow)"),
        update = c("update", "обновления движка и менеджера (проверка)",
                   "engine and manager updates (check)"),
        hint = t(
            "\nВ терминале `basalt` или `basalt launch` без флагов открывает мастер запуска\n\
             (движок, модель, параметры — шаг за шагом).\n\n\
             Примеры:\n  basalt launch --plan --family qwen4 --model stq        что произойдёт\n  basalt launch --model my-model.basalt --no-tui --yes   скачать и запустить\n  basalt status --output json                            состояние для скрипта\n  basalt connect opencode --write                        конфиг OpenCode\n\n\
             Подсказка: `basalt <команда> --help` — все флаги команды. Коды возврата:\n\
             0 — успех, 1 — ошибка, 2 — ошибка синтаксиса.\n",
            "\nIn a terminal, bare `basalt` or `basalt launch` opens the launch wizard\n\
             (engine, model, settings — step by step).\n\n\
             Examples:\n  basalt launch --plan --family qwen4 --model stq        what would happen\n  basalt launch --model my-model.basalt --no-tui --yes   download and serve\n  basalt status --output json                            state for scripts\n  basalt connect opencode --write                         OpenCode config\n\n\
             Hint: `basalt <command> --help` lists every flag of a command. Exit codes:\n\
             0 — ok, 1 — error, 2 — usage error.\n"
        ),
    )
}