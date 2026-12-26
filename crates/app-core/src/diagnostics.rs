use ztorrent_rust::{Activity, Status, TrackerFailure, TrackerState};

pub fn tracker_failure(error: TrackerFailure, ru: bool) -> String {
    match error {
        TrackerFailure::Timeout => tr!(ru, "Истекло время ожидания", "Request timed out"),
        TrackerFailure::Resolve => tr!(ru, "Не удалось найти хост", "Host not found"),
        TrackerFailure::Connect => tr!(
            ru,
            "Нет соединения с сервером",
            "Could not connect to server"
        ),
        TrackerFailure::Http(code) => return format!("HTTP {code}"),
        TrackerFailure::Rejected => tr!(ru, "Трекер отклонил запрос", "Tracker rejected request"),
        TrackerFailure::Html => tr!(
            ru,
            "Сервер вернул веб-страницу",
            "Server returned a web page"
        ),
        TrackerFailure::InvalidResponse => tr!(ru, "Некорректный ответ", "Invalid response"),
        TrackerFailure::Udp => tr!(ru, "Ошибка обмена по UDP", "UDP exchange failed"),
    }
    .into()
}

pub fn diagnosis(s: &Status, a: &Activity, ru: bool) -> &'static str {
    if s.paused {
        return tr!(ru, "Раздача на паузе", "Seeding paused");
    }
    if s.error.is_some() {
        return tr!(
            ru,
            "Ошибка торрента — см. строку в списке",
            "Torrent error — see the queue"
        );
    }
    if s.upload_bps > 0 {
        return tr!(ru, "Идёт отдача данных", "Uploading data");
    }
    if s.progress_bytes == 0 {
        return tr!(
            ru,
            "Нет проверенных данных для отдачи",
            "No verified data to upload"
        );
    }
    if a.read_errors > 0 && s.uploaded_bytes == 0 {
        return tr!(
            ru,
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
                    ru,
                    "Пиры не найдены. Проверьте ошибки во вкладке «Трекеры»",
                    "No peers found. Check the Trackers tab for errors"
                );
            }
            return tr!(ru, "Пиры пока не найдены", "No peers found yet");
        }
        if a.incoming + a.outgoing == 0 {
            if a.handshake_failures > 0 {
                return tr!(
                    ru,
                    "Не удалось согласовать соединение BitTorrent",
                    "BitTorrent handshake failed"
                );
            }
            if a.dial_failures > 0 {
                return tr!(
                    ru,
                    "Адреса есть, но подключиться к пирам пока не удалось",
                    "Peer addresses found, but no connections yet"
                );
            }
            return tr!(
                ru,
                "Подключаемся к найденным пирам",
                "Connecting to discovered peers"
            );
        }
        if a.requests == 0 {
            if a.disconnected_seeds == a.incoming + a.outgoing {
                return tr!(
                    ru,
                    "Подключались только сиды. Им не нужны данные",
                    "Only seeds connected. They already have the data"
                );
            }
            if a.interested == 0 {
                return tr!(
                    ru,
                    "Пиры отключились, не проявив интереса к данным",
                    "Peers disconnected without showing interest"
                );
            }
            return tr!(
                ru,
                "Пиры проявили интерес, но не запросили блоки",
                "Interested peers requested no blocks"
            );
        }
        return tr!(
            ru,
            "Пиры подключались, сейчас соединений нет",
            "Peers connected earlier. No active connections"
        );
    }
    if s.peers == s.seeds {
        return tr!(
            ru,
            "Подключены только сиды. У них уже есть все части",
            "Only seeds connected. They have every piece"
        );
    }
    if a.demand == 0 {
        return tr!(
            ru,
            "Подключённые пиры не запрашивают данные",
            "Connected peers are not requesting data"
        );
    }
    if a.unchoked == 0 {
        return tr!(
            ru,
            "Пиры ждут свободного слота отдачи",
            "Peers are waiting for an upload slot"
        );
    }
    if a.requests > 0 && a.rejected == a.requests {
        return tr!(
            ru,
            "Все запросы отклонены. Проверьте доступность частей и слотов",
            "All requests rejected. Check available pieces and slots"
        );
    }
    tr!(
        ru,
        "Слот открыт. Ожидаем запросы блоков",
        "Slot open. Waiting for block requests"
    )
}
