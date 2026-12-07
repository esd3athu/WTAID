//! Settings-window localisation.
//!
//! Russian strings are the keys: every call site passes the literal it used to
//! show, and `tr` returns the English text when the language is English. A
//! missing translation falls back to Russian instead of an empty label.

use std::sync::atomic::{AtomicU8, Ordering};

use wtaid_config::Language;

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Select the language for the next frame.
pub fn set_language(language: Language) {
    CURRENT.store(
        match language {
            Language::Russian => 0,
            Language::English => 1,
        },
        Ordering::Relaxed,
    );
}

/// Current settings-window language.
#[must_use]
pub fn language() -> Language {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Language::English
    } else {
        Language::Russian
    }
}

/// Translate a Russian UI string.
#[must_use]
pub fn tr(russian: &'static str) -> &'static str {
    if language() == Language::Russian {
        russian
    } else {
        lookup(russian)
    }
}

/// Translate a template and fill positional `{}` placeholders in order.
#[must_use]
pub fn tf_pos(template: &'static str, values: &[&str]) -> String {
    let mut text = tr(template).to_string();
    for value in values {
        if let Some(start) = text.find("{}") {
            text.replace_range(start..start + 2, value);
        }
    }
    text
}

/// Translate a template and fill `{name}` placeholders.
#[must_use]
pub fn tf(russian: &'static str, values: &[(&str, &str)]) -> String {
    let mut text = tr(russian).to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

fn lookup(russian: &'static str) -> &'static str {
    match russian {
        " Гц" => " Hz",
        " мс" => " ms",
        "0 — без сглаживания; 300–600 мс убирает дрожание Ny/Vy/AoA, но добавляет задержку" => {
            "0 — no smoothing; 300–600 ms removes Ny/Vy/AoA jitter, but adds delay"
        }
        "0 — только в момент срабатывания" => {
            "0 — only when the condition becomes true"
        }
        "1 = первый двигатель" => "1 = first engine",
        "HUD — отдельный процесс: закрытие этого окна останавливает оверлей, запущенный кнопкой ниже." => {
            "HUD is a separate process: closing this window stops the overlay started by the button below."
        }
        "War Thunder не запущена" => "War Thunder is not running",
        "WTAID — настройки" => "WTAID — settings",
        "{chord}+стрелки — двигать выбранные индикаторы (без выделения — все) · {chord}+H — скрыть/показать · {chord}+R — сброс окна · {chord}+Q — выход" => {
            "{chord}+arrows — move selected indicators (all when nothing is selected) · {chord}+H — hide/show · {chord}+R — reset window · {chord}+Q — exit"
        }
        "«Выбрать в игре» показывает замороженный кадр игры: обведи цифры, затем подпись — оверлей сам сохранит область поиска и якорь. «Проверить чтение» показывает, что видит модель." => {
            "«Pick in game» shows a frozen game frame: drag a box around the digits, then around the label — the overlay saves the search area and anchor. «Test reading» shows what the model reads."
        }
        "Адрес" => "Address",
        "Переменные — имена полей профиля (полный список — во вкладке «Профили»):\nias_kmh, tas_kmh, mach, altitude_m, altitude_ft, radar_altitude_m, vertical_speed_mps, load_factor, aoa_deg, aos_deg, heading_deg, pitch_deg, roll_angle_deg, roll_rate_deg_s, roll_time_s, turn_rate_deg_s, turn_time_s, turn_radius_m, acceleration_mps2, specific_energy_jkg, sep_mps, horizontal_speed_kmh, glide_range_m, fuel_kg, fuel_percent, fuel_flow_kg_min, endurance_min, bsfc, tsfc, flaps_percent, gear_percent, airbrake_percent, aileron_percent, elevator_percent, rudder_percent, mixture_percent, radiator_percent, oil_radiator_percent, wing_sweep_percent, wing_sweep_lever_percent, nozzle_deg, throttle_percent, rpm, manifold_pressure_atm, supercharger_gear, power_hp, thrust_kgf, propeller_efficiency_percent, propeller_pitch_deg, oil_temperature_c, water_temperature_c, head_temperature_c, wep_time_s.\nДвигатель: добавь номер через _2, _3 … _8, например rpm_2 или oil_temperature_c_3. Без номера — первый двигатель.\n\nОператоры: + - * / %, сравнения > >= < <= == !=, логика && || !, скобки.\nФункции: min(a,b), max(a,b), abs(x), clamp(x,lo,hi), sqrt(x), round(x), floor(x), ceil(x). Константа pi.\n\nПримеры:\n(tas_kmh - ias_kmh) / 3.6   — разница TAS и IAS, м/с\nload_factor - 1             — избыточная перегрузка\nrpm_2 / 100                 — обороты второго двигателя в %\naltitude_ft / 1000          — эшелон\nendurance_min < 5           — условие для порога\n\nПропущенная переменная, деление на ноль и NaN дают «—». В поле значения формула должна давать число, в условиях — true/false." => {
            "Variables are profile fields (full list in the Profiles tab):\nias_kmh, tas_kmh, mach, altitude_m, altitude_ft, radar_altitude_m, vertical_speed_mps, load_factor, aoa_deg, aos_deg, heading_deg, pitch_deg, roll_angle_deg, roll_rate_deg_s, roll_time_s, turn_rate_deg_s, turn_time_s, turn_radius_m, acceleration_mps2, specific_energy_jkg, sep_mps, horizontal_speed_kmh, glide_range_m, fuel_kg, fuel_percent, fuel_flow_kg_min, endurance_min, bsfc, tsfc, flaps_percent, gear_percent, airbrake_percent, aileron_percent, elevator_percent, rudder_percent, mixture_percent, radiator_percent, oil_radiator_percent, wing_sweep_percent, wing_sweep_lever_percent, nozzle_deg, throttle_percent, rpm, manifold_pressure_atm, supercharger_gear, power_hp, thrust_kgf, propeller_efficiency_percent, propeller_pitch_deg, oil_temperature_c, water_temperature_c, head_temperature_c, wep_time_s.\nEngine: add a number with _2, _3 … _8, e.g. rpm_2 or oil_temperature_c_3. Without a number — the first engine.\n\nOperators: + - * / %, comparisons > >= < <= == !=, logic && || !, parentheses.\nFunctions: min(a,b), max(a,b), abs(x), clamp(x,lo,hi), sqrt(x), round(x), floor(x), ceil(x). Constant pi.\n\nExamples:\n(tas_kmh - ias_kmh) / 3.6   — TAS minus IAS, m/s\nload_factor - 1             — excess load factor\nrpm_2 / 100                 — second engine RPM in %\naltitude_ft / 1000          — flight level\nendurance_min < 5           — threshold condition\n\nA missing variable, division by zero and NaN show «—». A value formula must produce a number; a condition must produce true/false."
        }
        "Язык" => "Language",
        "Русский" => "Russian",
        "Адрес и частоту опроса оверлей читает при запуске; частота обновления HUD применяется сразу." => {
            "The overlay reads the address and poll rate at startup; the HUD refresh rate applies immediately."
        }
        "Взять текущий" => "Use current",
        "Включить горячие клавиши" => "Enable hotkeys",
        "Во сколько раз увеличивать вырезанную область перед распознаванием. Для мелких HUD-цифр (10–16 px) обычно 2; больше — для очень мелких, меньше — для крупных." => {
            "How many times to enlarge the cropped area before recognition. For small HUD digits (10–16 px) 2 is usual; more for tiny digits, less for large ones."
        }
        "Вставить переменную" => "Insert variable",
        "Выбери индикатор на холсте или в списке. Ctrl+клик добавляет к выбору." => {
            "Select an indicator on the canvas or in the list. Ctrl+click adds to the selection."
        }
        "Выбранный индикатор" => "Selected indicator",
        "Выбрано индикаторов" => "Selected indicators",
        "Выбрать в игре" => "Pick in game",
        "Глобальные горячие клавиши" => "Global hotkeys",
        "Горячие клавиши отключены." => "Hotkeys are disabled.",
        "Двигатель" => "Engine",
        "Двигатель: добавь _2 … _8, например rpm_2 или oil_temperature_c_3" => {
            "Engine: add _2 … _8, e.g. rpm_2 or oil_temperature_c_3"
        }
        "Добавить" => "Add",
        "Добавить индикатор" => "Add indicator",
        "Добавить порог" => "Add rule",
        "Добавить предупреждение" => "Add alert",
        "Добавить текст" => "Add text",
        "Дублировать текущий" => "Duplicate current",
        "Единица" => "Unit",
        "Если Alt+Shift переключает раскладку Windows, выбери Ctrl+Alt." => {
            "If Alt+Shift switches the Windows keyboard layout, choose Ctrl+Alt."
        }
        "Запустить" => "Start",
        "Звуки" => "Sound",
        "Звуковые предупреждения" => "Sound alerts",
        "Знаков после запятой" => "Decimals",
        "Имя" => "Name",
        "Индикатор" => "Indicator",
        "Используется, когда для типа самолёта нет отдельного профиля. «Не менять» оставляет текущий профиль." => {
            "Used when the aircraft type has no separate profile. «Keep current» leaves the active profile."
        }
        "Источник" => "Source",
        "Логическое выражение из полей профиля, например:\nload_factor > 8 && gear_percent > 0\nendurance_min < 5\n\nОператоры и функции — как в формуле индикатора." => {
            "A logical expression over profile fields, for example:\nload_factor > 8 && gear_percent > 0\nendurance_min < 5\n\nOperators and functions are the same as in indicator formulas."
        }
        "Масштаб OCR" => "OCR scale",
        "Модификаторы" => "Modifiers",
        "Мышь проходит сквозь оверлей" => {
            "Mouse passes through the overlay"
        }
        "На тестовых значениях условие ложно — индикатор будет скрыт" => {
            "The condition is false on the sample values — the indicator will be hidden"
        }
        "На холсте нет индикаторов: добавь индикатор или включи формулу." => {
            "There are no indicators on the canvas: add one or enable the formula."
        }
        "Настройки" => "Settings",
        "Новое имя" => "New name",
        "Новый профиль" => "New profile",
        "Область поиска" => "Search area",
        "Обновление HUD, Гц" => "HUD refresh, Hz",
        "Общие настройки применяются ко всем выбранным. Позиции удобнее двигать на холсте                  или стрелками оверлея." => {
            "Shared settings apply to all selected indicators. Positions are easier to move on the canvas or with the overlay arrows."
        }
        "Оверлей" => "Overlay",
        "Опционально. Тип самолёта — поле type из /indicators, например f_16a_block_15_adf." => {
            "Optional. The aircraft type is the type field from /indicators, e.g. f_16a_block_15_adf."
        }
        "Остановить" => "Stop",
        "Отмена" => "Cancel",
        "Ошибка" => "Error",
        "Ошибка условия" => "Condition error",
        "Перезапустить" => "Restart",
        "Переименовать" => "Rename",
        "Переключать профиль при входе в самолёт" => {
            "Switch profile when entering an aircraft"
        }
        "Переменные" => "Variables",
        "Перетаскивай блоки на холсте или двигай выделенные стрелками. Ctrl+клик выбирает несколько индикаторов. Без выделения стрелки оверлея двигают все." => {
            "Drag blocks on the canvas or move the selected ones with the arrows. Ctrl+click selects several indicators. With nothing selected the overlay arrows move all of them."
        }
        "По размеру монитора" => "Fit to monitor",
        "Подпись" => "Label",
        "Позиция" => "Position",
        "Пока ни одного индикатора." => "No indicators yet.",
        "Показывать" => "Show",
        "Показывать HUD" => "Show HUD",
        "Показывать по условию" => "Show if",
        "Поле" => "Field",
        "Пороги: первое совпадение задаёт цвет значения" => {
            "Rules: the first match sets the value colour"
        }
        "Префикс" => "Prefix",
        "Пример" => "Example",
        "Пример: —" => "Example: —",
        "Проверить" => "Test",
        "Проверить связь" => "Test connection",
        "Проверить чтение" => "Test reading",
        "Профили" => "Profiles",
        "Профили по самолётам" => "Aircraft profiles",
        "Профиль" => "Profile",
        "Размер" => "Size",
        "Размер и ширина" => "Size and width",
        "Сбросить подпись, единицу и точность" => {
            "Reset label, unit and precision"
        }
        "Сбросить позицию" => "Reset position",
        "Свой адрес…" => "Custom address…",
        "Сглаживание" => "Smoothing",
        "Скрывать вне самолёта" => "Hide outside an aircraft",
        "Скрывать, когда игра не в фокусе" => {
            "Hide when the game is not focused"
        }
        "Снять выделение" => "Clear selection",
        "Создать" => "Create",
        "Сохранить" => "Save",
        "Сохранить имя" => "Save name",
        "Стандартный профиль" => "Standard profile",
        "Суффикс" => "Suffix",
        "Текстовые индикаторы" => "Text indicators",
        "Удалить" => "Delete",
        "Удалить выбранные" => "Delete selected",
        "Удалить профиль" => "Delete profile",
        "Условие" => "Condition",
        "Условие — формула или порог по индикатору с холста. Звук — встроенный тон или WAV/OGG из папки sounds рядом с wtaid.exe. Громкость 40–50 % — комфортный уровень, выше — запас для тихих систем." => {
            "Conditions are a formula or a threshold over an indicator on the canvas. The sound is a built-in tone or a WAV/OGG file from the sounds folder next to wtaid.exe. Volume 40–50 % is a comfortable level; above that is a reserve for quiet systems."
        }
        "Холст" => "Canvas",
        "Цвет значения" => "Value colour",
        "Частота опроса, Гц" => "Poll rate, Hz",
        "Частота повтора" => "Repeat interval",
        "Шаг перемещения, точек за кадр" => "Move step, points per frame",
        "Якорь" => "Anchor",
        "аудиовыход доступен" => "audio output available",
        "аудиовыход недоступен (нужна Windows и звуковое устройство)" => {
            "audio output unavailable (Windows and a sound device are required)"
        }
        "в" => "h",
        "введи тип самолёта" => "enter the aircraft type",
        "включено" => "enabled",
        "встроенный тон" => "built-in tone",
        "выбери индикатор" => "choose an indicator",
        "выбрано" => "selected",
        "высота " => "height ",
        "выше" => "above",
        "громкость" => "volume",
        "длительность" => "duration",
        "запущен отдельно" => "started separately",
        "зациклить" => "loop",
        "знаков " => "decimals ",
        "значение " => "value ",
        "игрок не в самолёте, тип самолёта неизвестен" => {
            "player is not in an aircraft; aircraft type unknown"
        }
        "имя" => "name",
        "кг" => "kg",
        "км/ч" => "km/h",
        "м" => "m",
        "модель ничего не прочитала" => "the model read nothing",
        "настройки" => "settings",
        "не используется при зацикливании" => "not used while looping",
        "не менять" => "keep current",
        "не найден wtaid-overlay рядом с wtaid" => {
            "wtaid-overlay not found next to wtaid"
        }
        "не удалось запросить выбор: {error}" => {
            "failed to request a pick: {error}"
        }
        "не удалось запустить" => "failed to start",
        "не удалось открыть профиль {name}: {error}" => {
            "failed to open profile {name}: {error}"
        }
        "не удалось переименовать профиль: {error}" => {
            "failed to rename profile: {error}"
        }
        "не удалось получить тип: {error}" => {
            "failed to read the aircraft type: {error}"
        }
        "не удалось проверить процесс: {error}" => {
            "failed to check the process: {error}"
        }
        "не удалось создать профиль {name}: {error}" => {
            "failed to create profile {name}: {error}"
        }
        "не удалось создать профиль: {error}" => {
            "failed to create profile: {error}"
        }
        "не удалось сохранить {}" => "failed to save {}",
        "не удалось сохранить позицию: {error}" => {
            "failed to save the position: {error}"
        }
        "не удалось удалить профиль: {error}" => {
            "failed to delete profile: {error}"
        }
        "нельзя удалить единственный профиль" => {
            "cannot delete the only profile"
        }
        "ниже" => "below",
        "нужен wtaid-tools.exe рядом с wtaid.exe (full-сборка)" => {
            "wtaid-tools.exe is required next to wtaid.exe (full build)"
        }
        "оверлей завершился: {status}" => "overlay exited: {status}",
        "оверлей запущен" => "overlay started",
        "оверлей запущен отдельно: закрой его горячей клавишей выхода" => {
            "overlay was started separately: close it with the exit hotkey"
        }
        "оверлей не запущен — сначала нажми «Запустить оверлей»" => {
            "overlay is not running — press «Start overlay» first"
        }
        "оверлей остановлен" => "overlay stopped",
        "оверлей показывает кадр: обведи цифры, затем подпись. Esc — отмена" => {
            "overlay shows the frame: drag the digits, then the label. Esc — cancel"
        }
        "оверлей уже запущен" => "overlay is already running",
        "оверлей уже остановлен" => "overlay is already stopped",
        "окно War Thunder не найдено" => "War Thunder window not found",
        "ошибка" => "error",
        "по умолчанию" => "default",
        "позиция сброшена" => "position reset",
        "получаю тип…" => "reading type…",
        "при зацикливании тон звучит непрерывно, длительность не используется" => {
            "a looping tone is continuous; duration is not used"
        }
        "проверка прервалась" => "check interrupted",
        "проверяю…" => "checking…",
        "профиль" => "profile",
        "профиль {name} удалён" => "profile {name} deleted",
        "профиль {old} переименован в {unique}" => {
            "profile {old} renamed to {unique}"
        }
        "прочитано" => "read",
        "пустой ответ" => "empty response",
        "разверни окно War Thunder и повтори" => {
            "restore the War Thunder window and try again"
        }
        "связь есть · IAS {} · H {} · топливо {}" => {
            "link ok · IAS {} · H {} · fuel {}"
        }
        "сглаживание" => "smoothing",
        "сервер отвечает, но игрок не в самолёте" => {
            "server responds, but the player is not in an aircraft"
        }
        "создан профиль {name}" => "profile {name} created",
        "тип самолёта" => "aircraft type",
        "тип самолёта получен" => "aircraft type received",
        "файл" => "file",
        "файл не найден" => "file not found",
        "формула" => "formula",
        "частота" => "frequency",
        "читаю…" => "reading…",
        "ш" => "w",
        "ширина " => "width ",
        "шрифт " => "font ",
        "№{}" => "No.{}",
        "№{} {}" => "No.{} {}",
        "№{} формула: {}" => "No.{} formula: {}",
        _ => russian,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_strings_are_translated_and_russian_is_the_fallback() {
        set_language(Language::English);
        assert_eq!(tr("Настройки"), "Settings");
        assert_eq!(tr("Оверлей"), "Overlay");
        assert_eq!(
            tf("профиль {name} удалён", &[("name", "x")]),
            "profile x deleted"
        );
        assert_eq!(tf_pos("№{}", &["2"]), "No.2");
        set_language(Language::Russian);
        assert_eq!(tr("Настройки"), "Настройки");
    }
}
