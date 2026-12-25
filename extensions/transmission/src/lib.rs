use serde_json::{Value, json};

fn row(t: &Value) -> Value {
    let left = t["size"]
        .as_u64()
        .unwrap_or_default()
        .saturating_sub(t["done"].as_u64().unwrap_or_default());
    let rate = t["down"].as_u64().unwrap_or_default();
    let status = if t["queued"] == true {
        3
    } else if t["paused"] == true {
        0
    } else if t["finished"] == true {
        6
    } else {
        4
    };
    json!({
        "id":t["id"], "name":t["name"],"hashString":t["hash"],"downloadDir":t["folder"],
        "totalSize":t["size"],"leftUntilDone":left,"rateDownload":rate,"rateUpload":t["up"],
        "status":status,"isFinished":status==0 && left==0 && t["pending"]!=true,
        "queuePosition":t["position"],"metadataPercentComplete":if t["pending"]==true {0}else{1},
        "seedRatioMode":if t["limits"]["ratio"].is_null(){2}else{1},
        "seedIdleMode":if t["limits"]["idle"].is_null(){2}else{1},
        "seedRatioLimit":t["limits"]["ratio"].as_f64().unwrap_or_default(),
        "seedIdleLimit":t["limits"]["idle"].as_u64().unwrap_or_default(),
        "secondsSeeding":t["seeded"],
        "errorString":t["error"].as_str().unwrap_or(""),
        "error":if t["error"].is_null(){0}else{3},
        "eta":if left==0 {0} else if rate==0 {-1} else {left.div_ceil(rate) as i64},
        "downloadedEver":t["received"],"uploadedEver":t["sent"],"labels":t["labels"],
        "fileCount":t["files"],"file-count":t["files"]
    })
}

fn matches_id(t: &Value, id: &Value) -> bool {
    id.as_u64().is_some_and(|id| Some(id) == t["id"].as_u64())
        || id.as_str().is_some_and(|h| {
            !h.is_empty() && h.eq_ignore_ascii_case(t["hash"].as_str().unwrap_or_default())
        })
}

fn command(method: &str, args: &Value, rows: &[Value]) -> Result<Value, &'static str> {
    if method == "torrent-add" {
        return Ok(json!({
            "op":"add","metainfo":args["metainfo"],"magnet":args["filename"],
            "directory":args["download-dir"],
            "paused":args.get("paused").cloned().unwrap_or(json!(false)),
            "labels":args.get("labels").cloned().unwrap_or(json!([]))
        }));
    }
    let ids = &args["ids"];
    let targets = ids
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(ids));
    if targets.is_empty() || targets.len() > 1024 {
        return Err("explicit torrent IDs required");
    }
    let mut resolved = Vec::new();
    for target in targets {
        let t = rows
            .iter()
            .find(|t| matches_id(t, target))
            .ok_or("unknown torrent")?;
        if !resolved.contains(&&t["id"]) {
            resolved.push(&t["id"])
        }
    }
    Ok(match method {
        "torrent-start" => json!({"op":"resume","ids":resolved}),
        "torrent-stop" => json!({"op":"pause","ids":resolved}),
        "torrent-remove" => {
            let delete = args
                .get("delete-local-data")
                .map(|v| v.as_bool().ok_or("invalid delete flag"))
                .transpose()?
                .unwrap_or(false);
            json!({"op":"remove","ids":resolved,"delete":delete})
        }
        "torrent-set" => {
            let fields = args.as_object().ok_or("expected arguments")?;
            if fields.len() < 2
                || fields.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "ids"
                            | "labels"
                            | "seedRatioMode"
                            | "seedIdleMode"
                            | "seedRatioLimit"
                            | "seedIdleLimit"
                    )
                })
            {
                return Err("unsupported torrent setting");
            }
            json!({"op":"set","ids":resolved,"labels":args["labels"],
                "ratio_mode":args["seedRatioMode"],"ratio":args["seedRatioLimit"],
                "idle_mode":args["seedIdleMode"],"idle":args["seedIdleLimit"]})
        }
        "queue-move-top" | "queue-move-bottom" | "queue-move-up" | "queue-move-down" => json!({
            "op":"move","ids":resolved,"direction":method.trim_start_matches("queue-move-")
        }),
        _ => return Err("unsupported method"),
    })
}

fn respond(input: &Value) -> Value {
    let request = &input["request"];
    let rows = input["torrents"].as_array().unwrap();
    let args = &request["arguments"];
    let mut result = "success";
    let arguments = match request["method"].as_str() {
        Some("session-get") => {
            json!({"version":"4.0.6 (Z-Torrent)","rpc-version":17,"download-dir":input["directory"],"download-queue-enabled":input["slots"]!=0,"download-queue-size":input["slots"]})
        }
        Some("session-stats") => {
            let active = rows.iter().filter(|t| t["paused"] == false).count();
            let speed = |key: &str| rows.iter().filter_map(|t| t[key].as_u64()).sum::<u64>();
            json!({"torrentCount":rows.len(),"activeTorrentCount":active,"pausedTorrentCount":rows.len()-active,"downloadSpeed":speed("down"),"uploadSpeed":speed("up")})
        }
        Some("torrent-get") => {
            let torrents: Vec<_> = rows
                .iter()
                .filter(|t| {
                    let matches = |id: &Value| matches_id(t, id);
                    match &args["ids"] {
                        Value::Null => true,
                        Value::Array(ids) => ids.iter().any(matches),
                        id => matches(id),
                    }
                })
                .map(|t| {
                    let mut out = row(t);
                    if let Some(fields) = args["fields"].as_array() {
                        out.as_object_mut()
                            .unwrap()
                            .retain(|k, _| fields.iter().any(|f| f == k.as_str()));
                    }
                    out
                })
                .collect();
            json!({"torrents":torrents})
        }
        Some(
            method @ ("torrent-add" | "torrent-set" | "torrent-remove" | "torrent-start"
            | "torrent-stop" | "queue-move-top" | "queue-move-bottom" | "queue-move-up"
            | "queue-move-down"),
        ) => {
            if let Some(response) = input.get("response") {
                if let Some(error) = response["error"].as_str() {
                    result = error;
                    json!({})
                } else if method == "torrent-add" {
                    let t = &response["torrent"];
                    let key = if response["duplicate"] == true {
                        "torrent-duplicate"
                    } else {
                        "torrent-added"
                    };
                    json!({(key):{"id":t["id"],"hashString":t["hash"],"name":t["name"]}})
                } else {
                    json!({})
                }
            } else if input["writable"] != true {
                result = "extension writes disabled";
                json!({})
            } else {
                match command(method, args, rows) {
                    Ok(action) => return json!({"$command":action}),
                    Err(error) => {
                        result = error;
                        json!({})
                    }
                }
            }
        }
        _ => {
            result = "unsupported method";
            json!({})
        }
    };
    let mut reply = json!({"result":result,"arguments":arguments});
    if let Some(tag) = request.get("tag") {
        reply["tag"] = tag.clone();
    }
    reply
}

ztorrent_extension_sdk::extension!(respond);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_paused_completion() {
        let t = json!({"size":100,"done":35,"down":10,"paused":false,"finished":false});
        assert_eq!(row(&t)["eta"], 7);
        assert_eq!(row(&t)["leftUntilDone"], 65);
        assert_eq!(row(&t)["status"], 4);
        let mut done = json!({"size":100,"done":100,"paused":false,"finished":true});
        assert_eq!(row(&done)["status"], 6);
        assert_eq!(row(&done)["isFinished"], false);
        done["paused"] = json!(true);
        assert_eq!(row(&done)["isFinished"], true);
    }

    #[test]
    fn filters_and_correlates() {
        let input = json!({"request":{"method":"torrent-get","tag":9,
            "arguments":{"ids":[5,"ABC"],"fields":["name"]}},
            "torrents":[{"id":2,"name":"skip"},{"id":5,"name":"a"},{"hash":"abc","name":"b"}]});
        assert_eq!(
            respond(&input),
            json!({"result":"success","tag":9,
            "arguments":{"torrents":[{"name":"a"},{"name":"b"}]}})
        );
    }
}
