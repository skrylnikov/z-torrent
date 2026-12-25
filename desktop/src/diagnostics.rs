use ztorrent_rust::{Activity, Status, TrackerFailure, TrackerState};

pub fn tracker_failure(error: TrackerFailure) -> String {
    match error {
        TrackerFailure::Timeout => tr!("Истекло время ожидания", "Request timed out"),
        TrackerFailure::Resolve => tr!("Не удалось найти хост", "Host not found"),
        TrackerFailure::Connect => tr!("Нет соединения с сервером", "Could not connect to server"),
        TrackerFailure::Http(code) => return format!("HTTP {code}"),
        TrackerFailure::Rejected => tr!("Трекер отклонил запрос", "Tracker rejected request"),
        TrackerFailure::Html => tr!("Сервер вернул веб-страницу", "Server returned a web page"),
        TrackerFailure::InvalidResponse => tr!("Некорректный ответ", "Invalid response"),
        TrackerFailure::Udp => tr!("Ошибка обмена по UDP", "UDP exchange failed"),
    }
    .into()
}

pub fn diagnosis(s: &Status, a: &Activity) -> &'static str {
    if s.paused {
        return tr!("Раздача на паузе", "Seeding paused");
    }
    if s.error.is_some() {
        return tr!(
            "Ошибка торрента — см. строку в списке",
            "Torrent error — see the queue"
        );
    }
    if s.upload_bps > 0 {
        return tr!("Идёт отдача данных", "Uploading data");
    }
    if s.progress_bytes == 0 {
        return tr!(
            "Нет проверенных данных для отдачи",
            "No verified data to upload"
        );
    }
    if a.read_errors > 0 && s.uploaded_bytes == 0 {
        return tr!(
            "Ошибка чтения блоков. Проверьте доступ к файлам",
            "Could not read blocks. Check file permissions"
        );
    }
    if s.peers == 0 {
        if a.candidates == 0 {
            if a.trackers
                .iter()
                .any(|t| matches!(t, TrackerState::Failed(_)))
            {
                return tr!(
                    "Пиры не найдены. Проверьте ошибки во вкладке «Трекеры»",
                    "No peers found. Check the Trackers tab for errors"
                );
            }
            return tr!("Пиры пока не найдены", "No peers found yet");
        }
        if a.incoming + a.outgoing == 0 {
            if a.handshake_failures > 0 {
                return tr!(
                    "Не удалось согласовать соединение BitTorrent",
                    "BitTorrent handshake failed"
                );
            }
            if a.dial_failures > 0 {
                return tr!(
                    "Адреса есть, но подключиться к пирам пока не удалось",
                    "Peer addresses found, but no connections yet"
                );
            }
            return tr!(
                "Подключаемся к найденным пирам",
                "Connecting to discovered peers"
            );
        }
        if a.requests == 0 {
            if a.disconnected_seeds == a.incoming + a.outgoing {
                return tr!(
                    "Подключались только сиды. Им не нужны данные",
                    "Only seeds connected. They already have the data"
                );
            }
            if a.interested == 0 {
                return tr!(
                    "Пиры отключились, не проявив интереса к данным",
                    "Peers disconnected without showing interest"
                );
            }
            return tr!(
                "Пиры проявили интерес, но не запросили блоки",
                "Interested peers requested no blocks"
            );
        }
        return tr!(
            "Пиры подключались, сейчас соединений нет",
            "Peers connected earlier. No active connections"
        );
    }
    if s.peers == s.seeds {
        return tr!(
            "Подключены только сиды. У них уже есть все части",
            "Only seeds connected. They have every piece"
        );
    }
    if a.demand == 0 {
        return tr!(
            "Подключённые пиры не запрашивают данные",
            "Connected peers are not requesting data"
        );
    }
    if a.unchoked == 0 {
        return tr!(
            "Пиры ждут свободного слота отдачи",
            "Peers are waiting for an upload slot"
        );
    }
    if a.requests > 0 && a.rejected == a.requests {
        return tr!(
            "Все запросы отклонены. Проверьте доступность частей и слотов",
            "All requests rejected. Check available pieces and slots"
        );
    }
    tr!(
        "Слот открыт. Ожидаем запросы блоков",
        "Slot open. Waiting for block requests"
    )
}
