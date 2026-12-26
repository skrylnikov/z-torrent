use super::*;

impl Manager {
    pub fn new(root: &Path) -> Self {
        let dir = root.join("extensions");
        let external = env::var_os("ZT_EXTENSION_HOST").is_some();
        let mut manager = Self {
            worker: None,
            player: Arc::default(),
            dir,
            installed: Installed::default(),
            active: BTreeMap::new(),
            failures: BTreeMap::new(),
            external,
            error: None,
        };
        let path = manager.dir.join("manager.json");
        if !external && path.exists() {
            match fs::read(path)
                .map_err(Error::from)
                .and_then(|b| Ok(serde_json::from_slice::<Installed>(&b)?))
            {
                Ok(mut state) => {
                    for (id, p) in state.packages.iter_mut().filter(|(_, p)| p.panel) {
                        // Only upgrade the original built-in declarations cached before dedicated icons existed.
                        for section in &mut p.sidebar {
                            use sidebar::Icon::*;
                            section.icon = match (id.as_str(), section.id.as_str(), section.icon) {
                                ("dev.ztorrent.cleaner", "cleaner", List) => BrushCleaning,
                                ("dev.ztorrent.dashboard", "dashboard", Chart) => LayoutDashboard,
                                ("dev.ztorrent.disk", "disk", Folder) => ChartPie,
                                ("dev.ztorrent.ratio", "ratio", Chart) => TrendingUp,
                                ("dev.ztorrent.watch", "watch", Folder) => FolderInput,
                                (_, _, icon) => icon,
                            };
                        }
                        p.port = 0;
                        p.password.clear();
                    }
                    manager.installed = state;
                }
                Err(e) => manager.error = Some(e.to_string()),
            }
        }
        manager
    }

    pub(super) fn running(&self, id: &str, p: &Package) -> bool {
        if p.panel {
            p.enabled && !self.failures.contains_key(id)
        } else {
            self.active.get(id).is_some_and(Host::is_running)
        }
    }

    pub fn sidebar(&self) -> Vec<Slot> {
        self.installed
            .packages
            .iter()
            .filter(|(id, p)| self.running(id, p))
            .flat_map(|(id, p)| {
                p.sidebar.iter().map(move |section| Slot {
                    package: id.clone(),
                    section: section.clone(),
                })
            })
            .collect()
    }

    pub fn view(&self) -> View {
        let packages = self
            .installed
            .packages
            .iter()
            .map(|(id, p)| {
                let running = self.running(id, p);
                Entry {
                    id: id.clone(),
                    automation: p.automation,
                    options: p.options.clone(),
                    route: p.route.clone(),
                    port: p.port,
                    writable: p.writable,
                    delete: p.delete,
                    running,
                    media: p.media,
                    panel: p.panel,
                    enabled: p.enabled,
                    can_write: p.permissions.iter().any(|s| s == "torrents.write"),
                    can_delete: p.permissions.iter().any(|s| s == "files.delete"),
                    error: self
                        .failures
                        .get(id)
                        .cloned()
                        .or_else(|| p.options.warning.clone())
                        .or_else(|| (p.enabled && !running).then(|| "Host stopped".into())),
                }
            })
            .collect();
        View {
            catalog: crate::catalog(),
            external: self.external,
            runtime: self.installed.runtime.is_some(),
            packages,
            sidebar: self.sidebar(),
            error: self.error.clone(),
        }
    }

    pub(super) fn commit(&mut self, next: Installed) -> Result<(), Error> {
        write(
            &self.dir.join("manager.json"),
            &serde_json::to_vec_pretty(&next)?,
            false,
        )?;
        self.installed = next;
        Ok(())
    }
}
