//! Разбор аргументов команд — небольшой own-парсер в духе argparse:
//! `--флаг значение`, `--флаг=значение`, булевы флаги и позиционные слова.
//! Ошибка синтаксиса — сообщение и код возврата 2 (как у `strata` и панели).

/// Разобранный вызов команды: значения флагов и позиционные аргументы.
pub struct Args {
    /// --имя → значение (None у булевых флагов); порядок сохраняется
    flags: Vec<(String, Option<String>)>,
    /// позиционные аргументы (команды, имена моделей, APP)
    pos: Vec<String>,
}

impl Args {
    /// Разобрать argv. `value_flags` — имена флагов, которые принимают
    /// значение из следующего слова (`--context 128k`, `--model NAME`);
    /// слитая форма `--флаг=значение` работает у любого имени.
    pub fn parse(argv: &[String], value_flags: &[&str]) -> Args {
        let mut flags: Vec<(String, Option<String>)> = Vec::new();
        let mut pos: Vec<String> = Vec::new();
        let mut i = 0usize;
        while i < argv.len() {
            let a = &argv[i];
            if let Some(rest) = a.strip_prefix("--") {
                let (name, value, step) = match rest.find('=') {
                    Some(k) => (rest[..k].to_string(), Some(rest[k + 1..].to_string()), 1),
                    None => {
                        if value_flags.contains(&rest)
                            && i + 1 < argv.len()
                            && !argv[i + 1].starts_with("--")
                        {
                            (rest.to_string(), Some(argv[i + 1].clone()), 2)
                        } else {
                            (rest.to_string(), None, 1)
                        }
                    }
                };
                flags.push((name, value));
                i += step;
            } else {
                pos.push(a.clone());
                i += 1;
            }
        }
        Args { flags, pos }
    }

    /// Флаг присутствует (булев).
    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }

    /// Значение флага (None, если флага нет или он булев).
    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }

    /// Значение с приведением к числу; ошибка с именем флага.
    pub fn num(&self, name: &str) -> Result<Option<i64>, String> {
        match self.value(name) {
            None => Ok(None),
            Some(s) => s
                .trim()
                .parse::<i64>()
                .map(Some)
                .map_err(|_| format!("--{name}: ожидалось число, получено «{s}»")),
        }
    }

    /// Позиционные аргументы.
    pub fn pos(&self) -> &[String] {
        &self.pos
    }

    /// Первое позиционное слово.
    pub fn first(&self) -> Option<&str> {
        self.pos.first().map(|s| s.as_str())
    }

    /// Неизвестные флаги (не из списка команды) — для сообщения об ошибке.
    pub fn unknown_flags<'a>(&'a self, known: &[&str]) -> Vec<&'a str> {
        self.flags
            .iter()
            .map(|(n, _)| n.as_str())
            .filter(|n| !known.contains(n))
            .collect()
    }
}