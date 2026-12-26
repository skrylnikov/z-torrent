//! Only the native manager can apply these bounded, explicitly configured actions.
//! Wasm panels receive a status snapshot and cannot issue mutations.
use super::*;
use std::{io::Read, time::SystemTime};
use tokio::sync::Mutex;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Automation {
    Cleaner,
    Watch,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub ratio_enabled: bool,
    pub ratio: u32, // hundredths
    pub hours_enabled: bool,
    pub hours: u32,
    pub any: bool,
    pub files: bool,
}
impl Default for Rule {
    fn default() -> Self {
        Self {
            ratio_enabled: true,
            ratio: 200,
            hours_enabled: false,
            hours: 168,
            any: false,
            files: false,
        }
    }
}
impl Rule {
    pub fn valid(self) -> bool {
        (self.ratio_enabled || self.hours_enabled)
            && (1..=1000000).contains(&self.ratio)
            && (1..=876000).contains(&self.hours)
    }
    fn matches(self, job: &serde_json::Value) -> bool {
        if !self.valid()
            || job["finished"] != true
            || !job["error"].is_null()
            || job["size"].as_u64().unwrap_or_default() == 0
            || job["done"] != job["size"]
        {
            return false;
        }
        let down = job["received"].as_u64().unwrap_or_default() as u128;
        let up = job["sent"].as_u64().unwrap_or_default() as u128;
        let ratio = self
            .ratio_enabled
            .then_some(down > 0 && up * 100 >= down * self.ratio as u128);
        let time = self
            .hours_enabled
            .then_some(job["seeded"].as_u64().unwrap_or_default() >= self.hours as u64 * 3600);
        let mut checks = [ratio, time].into_iter().flatten();
        if self.any {
            checks.any(|b| b)
        } else {
            checks.all(|b| b)
        }
    }
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub rule: Rule,
    pub automatic: bool,
    pub folder: Option<PathBuf>,
    #[serde(skip_deserializing, default)]
    pub processed: u64,
    #[serde(skip_deserializing, default)]
    pub recent: Vec<String>,
    #[serde(skip)]
    pub warning: Option<String>,
}

impl Options {
    fn record(&mut self, name: String) {
        self.processed += 1;
        self.recent.insert(0, name);
        self.recent.truncate(10);
    }
}

#[derive(Default)]
struct Scanner {
    seen: BTreeMap<PathBuf, (u64, SystemTime)>,
}

impl Scanner {
    fn next(
        &mut self,
        folder: &Path,
        ledger: &Path,
    ) -> Result<Option<(PathBuf, String, Vec<u8>)>, Error> {
        if folder.canonicalize()? != folder {
            return Err(Error::msg("Watch folder changed"));
        }
        fs::create_dir_all(ledger)?;
        self.seen
            .retain(|p, _| p.parent() == Some(folder) && p.exists());
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("torrent"))
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let stat = fs::symlink_metadata(&path)?;
            if !stat.is_file() {
                continue;
            }
            let stamp = (stat.len(), stat.modified()?);
            if self.seen.get(&path) == Some(&stamp) {
                continue;
            }
            if stamp.1.elapsed().unwrap_or_default() < Duration::from_secs(2) {
                continue;
            }
            self.seen.insert(path.clone(), stamp);
            if stamp.0 == 0 || stamp.0 > 64 << 20 {
                return Err(Error::msg("Expected a .torrent file up to 64 MiB"));
            }
            let mut data = Vec::new();
            fs::File::open(&path)?
                .take((64 << 20) + 1)
                .read_to_end(&mut data)?;
            if data.len() as u64 != stamp.0 || fs::symlink_metadata(&path)?.modified()? != stamp.1 {
                self.seen.remove(&path);
                continue;
            }
            let hash = digest(&data);
            if !ledger.join(&hash).try_exists()? {
                return Ok(Some((path, hash, data)));
            }
        }
        Ok(None)
    }
}

impl Manager {
    pub(super) fn snapshot(&self, client: &Client, p: &Package) -> Vec<serde_json::Value> {
        let mut rows = crate::bridge::queue::Queue::default().rows(client);
        if p.automation == Some(Automation::Cleaner) {
            for row in &mut rows {
                row["eligible"] = p.options.rule.matches(row).into();
            }
        }
        rows
    }

    pub async fn background(manager: Arc<Mutex<Self>>, client: Arc<Client>) {
        let mut scanners = BTreeMap::<String, Scanner>::new();
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let (dir, tasks) = {
                let m = manager.lock().await;
                let tasks = m
                    .installed
                    .packages
                    .iter()
                    .filter_map(|(id, p)| {
                        if !m.running(id, p) {
                            return None;
                        }
                        let kind = p.automation?;
                        match kind {
                            Automation::Watch if p.options.folder.is_none() => return None,
                            Automation::Cleaner if !p.options.automatic => return None,
                            _ => (),
                        }
                        Some((id.clone(), p.digest.clone(), kind, p.options.clone()))
                    })
                    .collect::<Vec<_>>();
                (m.dir.clone(), tasks)
            };
            scanners.retain(|id, _| tasks.iter().any(|t| &t.0 == id));
            for (id, hash, kind, options) in tasks {
                let current = |m: &Self| {
                    m.installed.packages.get(&id).is_some_and(|p| {
                        m.running(&id, p) && p.digest == hash && p.options == options
                    })
                };
                let result: Result<Option<String>, Error> = async {
                    match kind {
                        Automation::Cleaner => {
                            for job in client.torrents() {
                                let row = crate::bridge::queue::row(&job)?;
                                if !options.rule.matches(&row) {
                                    continue;
                                }
                                let m = manager.lock().await;
                                if !current(&m) {
                                    break;
                                }
                                if options.rule.files {
                                    job.remove_with_files().await?;
                                } else {
                                    job.remove().await?;
                                }
                                return Ok(Some(row["name"].as_str().unwrap_or_default().into()));
                            }
                        }
                        Automation::Watch => {
                            let folder = options.folder.clone().unwrap();
                            let ledger = dir.join(format!("watch-{hash}"));
                            let mut scanner = scanners.remove(&id).unwrap_or_default();
                            let store = ledger.clone();
                            let (scanner, next) = tokio::task::spawn_blocking(move || {
                                let next = scanner.next(&folder, &store);
                                (scanner, next)
                            })
                            .await?;
                            scanners.insert(id.clone(), scanner);
                            if let Some((path, key, data)) = next? {
                                if !current(&*manager.lock().await) {
                                    scanners.remove(&id);
                                    return Ok(None);
                                }
                                client.add(data.as_slice()).await?;
                                write(&ledger.join(key), b"", false)?;
                                return Ok(Some(
                                    path.file_name().unwrap().to_string_lossy().into_owned(),
                                ));
                            }
                        }
                    }
                    Ok(None)
                }
                .await;
                let mut m = manager.lock().await;
                if !current(&m) {
                    continue;
                }
                let status = &mut m.installed.packages.get_mut(&id).unwrap().options;
                match result {
                    Ok(Some(name)) => {
                        status.record(name);
                        status.warning = None;
                    }
                    Ok(None) => (),
                    Err(e) => status.warning = Some(e.to_string()),
                }
            }
        }
    }
}

#[test]
fn cleaner_requires_complete_and_matching() {
    let mut row = serde_json::json!({"finished":true,"done":20,"size":20,"sent":40,"received":20,"seeded":604800});
    let mut rule = Rule {
        hours_enabled: true,
        ..Rule::default()
    };
    assert!(rule.matches(&row));
    row["sent"] = 39.into();
    assert!(!rule.matches(&row));
    rule.any = true;
    assert!(rule.matches(&row));
    rule.hours_enabled = false;
    rule.ratio = 195;
    assert!(rule.matches(&row));
    row["received"] = 0.into();
    assert!(!rule.matches(&row));
    rule.hours_enabled = true;
    rule.hours = 1;
    row["done"] = 19.into();
    assert!(!rule.matches(&row));
    rule.hours_enabled = false;
    rule.ratio_enabled = false;
    assert!(!rule.valid());
}
