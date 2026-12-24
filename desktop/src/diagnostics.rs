use ztorrent_rust::{Activity, Status, TrackerFailure, TrackerState};

pub fn tracker_failure(error: TrackerFailure) -> String {
    match error {
        TrackerFailure::Timeout => "Истекло время ожидания",
        TrackerFailure::Resolve => "Не удалось найти хост",
        TrackerFailure::Connect => "Нет соединения с сервером",
        TrackerFailure::Http(code) => return format!("HTTP {code}"),
        TrackerFailure::Rejected => "Трекер отклонил запрос",
        TrackerFailure::Html => "Сервер вернул веб-страницу",
        TrackerFailure::InvalidResponse => "Некорректный ответ",
        TrackerFailure::Udp => "Ошибка обмена по UDP",
    }
    .into()
}

pub fn diagnosis(s: &Status, a: &Activity) -> &'static str {
    if s.paused {
        return "Раздача на паузе";
    }
    if s.error.is_some() {
        return "Ошибка торрента — см. строку в списке";
    }
    if s.upload_bps > 0 {
        return "Идёт отдача данных";
    }
    if s.progress_bytes == 0 {
        return "Нет проверенных данных для отдачи";
    }
    if a.read_errors > 0 && s.uploaded_bytes == 0 {
        return "Ошибка чтения блоков. Проверьте доступ к файлам";
    }
    if s.peers == 0 {
        if a.candidates == 0 {
            if a.trackers
                .iter()
                .any(|t| matches!(t, TrackerState::Failed(_)))
            {
                return "Пиры не найдены. Проверьте ошибки во вкладке «Трекеры»";
            }
            return "Пиры пока не найдены";
        }
        if a.incoming + a.outgoing == 0 {
            if a.handshake_failures > 0 {
                return "Не удалось согласовать соединение BitTorrent";
            }
            if a.dial_failures > 0 {
                return "Адреса есть, но подключиться к пирам пока не удалось";
            }
            return "Подключаемся к найденным пирам";
        }
        if a.requests == 0 {
            if a.disconnected_seeds == a.incoming + a.outgoing {
                return "Подключались только сиды. Им не нужны данные";
            }
            if a.interested == 0 {
                return "Пиры отключились, не проявив интереса к данным";
            }
            return "Пиры проявили интерес, но не запросили блоки";
        }
        return "Пиры подключались, сейчас соединений нет";
    }
    if s.peers == s.seeds {
        return "Подключены только сиды. У них уже есть все части";
    }
    if a.demand == 0 {
        return "Подключённые пиры не запрашивают данные";
    }
    if a.unchoked == 0 {
        return "Пиры ждут свободного слота отдачи";
    }
    if a.requests > 0 && a.rejected == a.requests {
        return "Все запросы отклонены. Проверьте доступность частей и слотов";
    }
    "Слот открыт. Ожидаем запросы блоков"
}
