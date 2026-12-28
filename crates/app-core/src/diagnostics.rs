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
    if s.queued {
        return tr!(ru, "В очереди на загрузку", "Queued for download");
    }
    if s.paused {
        return tr!(ru, "Торрент на паузе", "Torrent paused");
    }
    if s.error.is_some() {
        return tr!(
            ru,
            "Ошибка торрента — см. строку в списке",
            "Torrent error — see the queue"
        );
    }
    if s.download_bps > 0 {
        return tr!(ru, "Идёт загрузка данных", "Downloading data");
    }
    if s.upload_bps > 0 {
        return tr!(ru, "Идёт отдача данных", "Uploading data");
    }
    if !s.finished && s.peers > 0 {
        return tr!(ru, "Ждём блоки от пиров", "Waiting for blocks from peers");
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

pub fn bytes(n: u64, ru: bool) -> String {
    if n == 0 {
        return tr!(ru, "0 Б", "0 B").into();
    }
    let mut value = n as f64;
    for unit in [
        tr!(ru, "Б", "B"),
        tr!(ru, "КиБ", "KiB"),
        tr!(ru, "МиБ", "MiB"),
        tr!(ru, "ГиБ", "GiB"),
        tr!(ru, "ТиБ", "TiB"),
    ] {
        if value < 1024. || unit == tr!(ru, "ТиБ", "TiB") {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}

pub fn network_facts(a: &Activity, ru: bool) -> Vec<(&'static str, String)> {
    let [wake, route] = a.network_restarts;
    let mut rows = vec![
        (
            tr!(ru, "За сеанс", "This session"),
            tf!(
                ru,
                "Входящих {} · Исходящих {} · Адресов сейчас {}",
                "Incoming {} · Outgoing {} · Current addresses {}",
                a.incoming,
                a.outgoing,
                a.candidates
            ),
        ),
        (
            tr!(ru, "Неудачи", "Failures"),
            tf!(
                ru,
                "Подключение {} · BitTorrent {} · Чтение {}",
                "Connect {} · BitTorrent {} · Read {}",
                a.dial_failures,
                a.handshake_failures,
                a.read_errors
            ),
        ),
        (
            tr!(ru, "Запросы", "Requests"),
            tf!(
                ru,
                "Ждут данные {} · Слотов открыто {} · Запросов {} · Отклонено {}",
                "Waiting {} · Open slots {} · Requests {} · Rejected {}",
                a.demand,
                a.unchoked,
                a.requests,
                a.rejected
            ),
        ),
        (
            tr!(ru, "Перезапуски", "Restarts"),
            if ru {
                format!("После паузы {wake} · Смена сети {route}")
            } else {
                format!("After pause {wake} · Network change {route}")
            },
        ),
    ];
    let unit = tr!(ru, "с", "s");
    let peers = tr!(ru, "Сейчас/всего", "Active/total");
    for t in &a.transports {
        let name = match t.transport {
            "tcp" => "TCP",
            "utp" => "µTP",
            _ => "WebRTC",
        };
        rows.push((
            name,
            format!(
                "{peers} {}/{} · ↓ {} ({}/{unit}) · ↑ {} ({}/{unit})",
                t.active,
                t.connections,
                bytes(t.downloaded, ru),
                bytes(t.download_bps, ru),
                bytes(t.uploaded, ru),
                bytes(t.upload_bps, ru)
            ),
        ));
        if t.attempts > 0 {
            let time = t.average_ms.map_or_else(
                || "—".to_owned(),
                |ms| format!("{ms} {}", tr!(ru, "мс", "ms")),
            );
            rows.push((
                match t.transport {
                    "tcp" => tr!(ru, "TCP · старт", "TCP dial"),
                    "utp" => tr!(ru, "µTP · старт", "µTP dial"),
                    _ => "WebRTC BT",
                },
                tf!(
                    ru,
                    "Попыток {} · Успех {} · Ошибок {} · Отмен {} · Среднее {}",
                    "Attempts {} · Success {} · Failed {} · Cancelled {} · Average {}",
                    t.attempts,
                    t.successes,
                    t.failures,
                    t.cancelled,
                    time
                ),
            ));
        }
    }
    rows
}
