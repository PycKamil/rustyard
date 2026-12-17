//! What happens when the user does something, and the work behind it.

use super::*;

impl Rustyard {
    /// Install or update approved plans in the background.
    pub(super) fn run_plans(
        &mut self,
        plans: Vec<Plan>,
        update: bool,
        add_path: bool,
        replace: Option<NameMode>,
    ) -> Task<Message> {
        let label = if update { "Updating…" } else { "Installing…" };
        let jobs: Vec<(Plan, App)> = plans
            .into_iter()
            .filter_map(|p| self.index.app(&p.id).cloned().map(|a| (p, a)))
            .collect();
        let names: Vec<Vec<String>> = jobs.iter().map(|(p, _)| self.old_names(&p.id)).collect();
        for (p, _) in &jobs {
            self.busy.insert(p.id.clone(), label);
        }
        let (host, paths) = (self.host.clone(), self.paths.clone());
        work(
            move || {
                let results: Vec<_> = jobs
                    .iter()
                    .map(|(plan, app)| {
                        let r = install::execute(plan, app, &host, &paths, false, &mut |_| {});
                        (plan.id.clone(), r.map_err(|e| e.to_string()))
                    })
                    .collect();
                let wants_path = add_path
                    && results
                        .iter()
                        .any(|(_, r)| r.as_ref().is_ok_and(|r| !r.executables.is_empty()));
                let path = wants_path.then(|| pathenv::add_bin_to_path(&paths).map_err(|e| e.to_string()));
                let mut renamed = Vec::new();
                if let Some(mode) = replace {
                    for (((plan, app), names), (_, result)) in jobs.iter().zip(&names).zip(&results) {
                        if result.is_ok() && plan.is_automatic() && !names.is_empty() {
                            let r = replace::apply(&paths, app, names, mode).map_err(|e| e.to_string());
                            // Several apps can hit the same obstacle; say it once.
                            if !renamed.contains(&r) {
                                renamed.push(r);
                            }
                        }
                    }
                }
                (results, path, renamed)
            },
            |(results, path, renamed)| Message::Done(results, path, renamed),
        )
    }

    /// Start updates for apps with auto-update on. Plans that cannot run
    /// unattended are left for the user on the Updates page.
    pub(super) fn auto_update(&mut self) -> Task<Message> {
        let apps: Vec<App> = self
            .pending
            .iter()
            .filter(|u| self.config.auto_update.contains(&u.id) && !self.busy.contains_key(&u.id))
            .filter_map(|u| self.index.app(&u.id).cloned())
            .collect();
        if apps.is_empty() {
            return Task::none();
        }
        for a in &apps {
            self.busy.insert(a.id().to_string(), "Preparing…");
        }
        let (host, config) = (self.host.clone(), self.config.clone());
        work(
            move || {
                apps.iter()
                    .map(|a| install::plan(a, &host, &config).map_err(|e| format!("{}: {e}", a.manifest.name)))
                    .collect()
            },
            Message::AutoPlans,
        )
    }

    pub(super) fn update_self(&mut self) -> Task<Message> {
        let (Some(release), Some(exe)) = (self.own_release().cloned(), self.exe.clone()) else {
            return Task::none();
        };
        if self.own_update != OwnUpdate::Idle {
            return Task::none();
        }
        self.own_update = OwnUpdate::Running;
        let (paths, platform) = (self.paths.clone(), self.host.platform);
        work(
            move || self_update::update(&release, platform, &exe, &paths, &mut |_| {}).map_err(|e| e.to_string()),
            Message::SelfUpdated,
        )
    }

    /// Everything the user lets update on its own.
    pub(super) fn auto_updates(&mut self) -> Task<Message> {
        let own = if self.config.auto_update.contains(self_update::ID) && self.own_managed().is_none() {
            self.update_self()
        } else {
            Task::none()
        };
        Task::batch([own, self.auto_update()])
    }

    /// Remember the answer, so the offer is made once.
    pub(super) fn answer_start_menu(&mut self) {
        self.config.start_menu_answered = true;
        if let Err(e) = self.config.save(&self.paths) {
            self.notify(format!("Could not save settings: {e}"), true);
        }
    }

    pub(super) fn notify(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = Some((msg.into(), error));
    }

    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Nav(p) => {
                self.page = p;
                self.shown = PAGE;
                self.detail = None;
            }
            Message::More => self.shown = usize::MAX,
            Message::Resized(w) => self.width = w,
            Message::AutoUpdate(id, on) => {
                if on {
                    self.config.auto_update.insert(id);
                } else {
                    self.config.auto_update.remove(&id);
                }
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
                if on {
                    return self.auto_updates();
                }
            }
            Message::AutoPlans(plans) => {
                self.busy.retain(|_, s| *s != "Preparing…");
                let (ready, held): (Vec<Plan>, Vec<Plan>) =
                    plans.into_iter().filter_map(Result::ok).partition(install::unattended);
                if !held.is_empty() {
                    let names: Vec<&str> = held.iter().map(|p| p.name.as_str()).collect();
                    self.notify(
                        format!(
                            "{} can’t update on its own (not a verified portable download). Update it from Updates.",
                            names.join(", ")
                        ),
                        false,
                    );
                }
                if !ready.is_empty() {
                    return self.run_plans(ready, true, false, None);
                }
            }
            Message::Query(q) => {
                self.query = q;
                self.shown = PAGE;
                self.detail = None;
                self.page = Page::Discover;
            }
            Message::Open(id) => {
                self.detail = Some(id.clone());
                self.show_tech = false;
                if !self.plans.contains_key(&id)
                    && let Some(app) = self.index.app(&id).cloned()
                {
                    let (host, config) = (self.host.clone(), self.config.clone());
                    return work(
                        move || install::plan(&app, &host, &config).map_err(|e| e.to_string()),
                        move |r| Message::Planned(id.clone(), r),
                    );
                }
            }
            Message::Back => self.detail = None,
            Message::ToggleTech => self.show_tech = !self.show_tech,
            Message::Planned(id, plan) => {
                self.plans.insert(id, plan);
            }
            Message::Install(ids, intent) => {
                if let (Intent::Replace, [id]) = (intent, ids.as_slice())
                    && self.receipt(id).is_some()
                {
                    let id = id.clone();
                    return work(replace::blocked, move |b| Message::ReplaceReady(id.clone(), b));
                }
                let apps: Vec<App> = ids
                    .iter()
                    .filter(|id| !self.busy.contains_key(id.as_str()))
                    .filter_map(|id| self.index.app(id).cloned())
                    .collect();
                if apps.is_empty() {
                    return Task::none();
                }
                for a in &apps {
                    self.busy.insert(a.id().to_string(), "Preparing…");
                }
                let (host, config) = (self.host.clone(), self.config.clone());
                return work(
                    move || {
                        let plans = apps
                            .iter()
                            .map(|a| install::plan(a, &host, &config).map_err(|e| format!("{}: {e}", a.manifest.name)))
                            .collect();
                        let blocked = (intent == Intent::Replace).then(replace::blocked).flatten();
                        (plans, blocked)
                    },
                    move |(plans, blocked)| Message::PlansReady(plans, intent, blocked),
                );
            }
            Message::ReplaceReady(id, blocked) => {
                self.dialog = Some(Dialog::Replace {
                    id,
                    mode: NameMode::default(),
                    blocked,
                });
            }
            Message::SetMode(m) => match &mut self.dialog {
                Some(Dialog::Install { replace, .. }) => *replace = Some(m),
                Some(Dialog::Replace { mode, .. }) => *mode = m,
                _ => {}
            },
            Message::ConfirmCopy => {
                if let Some(Dialog::Install { replace, .. }) = &mut self.dialog {
                    *replace = None;
                }
                return self.update(Message::Confirm);
            }
            Message::Restore(id) => {
                let paths = self.paths.clone();
                self.busy.insert(id.clone(), "Restoring…");
                return work(
                    move || {
                        let r = replace::restore(&paths, &id).map_err(|e| e.to_string());
                        (id, r)
                    },
                    |(id, r)| Message::Renamed(id, r),
                );
            }
            Message::Renamed(id, r) => {
                self.busy.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                match r {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
            }
            Message::Copy(s) => return iced::clipboard::write(s),
            Message::PlansReady(plans, intent, blocked) => {
                let mut ok = Vec::new();
                let mut errors = Vec::new();
                for p in plans {
                    match p {
                        Ok(p) => ok.push(p),
                        Err(e) => errors.push(e),
                    }
                }
                self.busy.retain(|_, s| *s != "Preparing…");
                if !errors.is_empty() {
                    self.notify(errors.join("\n"), true);
                }
                if !ok.is_empty() {
                    // An app with its own installer finishes outside Rustyard,
                    // so there is nothing yet for the old name to open.
                    // Nor does an app found only in the app menu have an old name.
                    let replace = intent == Intent::Replace
                        && ok.iter().any(|p| p.is_automatic() && !self.old_names(&p.id).is_empty());
                    self.dialog = Some(Dialog::Install {
                        plans: ok,
                        update: intent == Intent::Update,
                        add_path: !pathenv::bin_on_path(&self.paths),
                        replace: replace.then(NameMode::default),
                        blocked,
                    });
                }
            }
            Message::Cancel => self.dialog = None,
            Message::SetAddPath(on) => {
                if let Some(Dialog::Install { add_path, .. }) = &mut self.dialog {
                    *add_path = on;
                }
            }
            Message::Confirm => match self.dialog.take() {
                Some(Dialog::Install {
                    plans,
                    update,
                    add_path,
                    replace,
                    ..
                }) => {
                    return self.run_plans(plans, update, add_path, replace);
                }
                Some(Dialog::Replace { id, mode, .. }) => {
                    let Some(app) = self.index.app(&id).cloned() else {
                        return Task::none();
                    };
                    self.busy.insert(id.clone(), "Replacing…");
                    let (paths, names) = (self.paths.clone(), self.old_names(&id));
                    return work(
                        move || replace::apply(&paths, &app, &names, mode).map_err(|e| e.to_string()),
                        move |r| Message::Renamed(id.clone(), r),
                    );
                }
                Some(Dialog::Uninstall(r)) => {
                    self.busy.insert(r.id.clone(), "Removing…");
                    let paths = self.paths.clone();
                    let id = r.id.clone();
                    return work(
                        move || {
                            install::uninstall(&r, &paths, false)
                                .map(|out| {
                                    let mut msg = format!("{} was uninstalled.", r.name);
                                    if let Some(m) = out.message {
                                        msg = format!("{msg} {m}");
                                    }
                                    for k in out.kept {
                                        msg = format!(
                                            "{msg} Left in place, because it is not Rustyard's: {}",
                                            k.display()
                                        );
                                    }
                                    msg
                                })
                                .map_err(|e| e.to_string())
                        },
                        move |res| Message::Uninstalled(id.clone(), res),
                    );
                }
                None => {}
            },
            Message::Done(results, path, renamed) => {
                let mut lines = Vec::new();
                let mut failed = false;
                for (id, r) in results {
                    self.busy.remove(&id);
                    self.plans.remove(&id);
                    match r {
                        Ok(r) => lines.push(match r.method {
                            Method::Assisted { .. } => {
                                format!("{}: finish the installation in the installer window.", r.name)
                            }
                            _ => {
                                let mut line = format!(
                                    "{} {} is installed. {}.",
                                    r.name,
                                    version::display(&r.version),
                                    r.verification.label()
                                );
                                let cmd = r
                                    .executables
                                    .first()
                                    .and_then(|e| e.file_stem())
                                    .map(|s| s.to_string_lossy().into_owned());
                                if let (false, Some(cmd)) = (r.gui, cmd) {
                                    line.push_str(&format!(" Open a new terminal and run `{cmd}`."));
                                }
                                line
                            }
                        }),
                        Err(e) => {
                            failed = true;
                            lines.push(e);
                        }
                    }
                }
                match path {
                    Some(Ok(_)) => lines.push("Terminal programs are now on your PATH.".into()),
                    Some(Err(e)) => {
                        failed = true;
                        lines.push(format!("Could not add Rustyard to your PATH: {e}"));
                    }
                    None => {}
                }
                for r in renamed {
                    failed |= r.is_err();
                    lines.push(r.unwrap_or_else(|e| e));
                }
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                self.notify(lines.join("\n"), failed);
            }
            Message::AskUninstall(id) => {
                if let Some(r) = self.receipt(&id).cloned() {
                    self.dialog = Some(Dialog::Uninstall(Box::new(r)));
                }
            }
            Message::Uninstalled(id, res) => {
                self.busy.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                match res {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
            }
            Message::Launch(id) => {
                if let Some(r) = self.receipt(&id)
                    && let Err(e) = install::launch(r, self.index.app(&id))
                {
                    self.notify(e.to_string(), true);
                }
            }
            Message::Url(u) => {
                if !open_url(&u) {
                    self.notify(
                        format!("No browser opened the link, so it was copied instead: {u}. Check your default browser in system settings."),
                        true,
                    );
                    return iced::clipboard::write(u);
                }
            }
            Message::Sync => {
                if self.syncing {
                    return Task::none();
                }
                self.syncing = true;
                self.sync_status = "checking…".into();
                let (paths, url, index) = (self.paths.clone(), self.config.registry_url.clone(), self.index.clone());
                return work(
                    move || match registry::sync(&paths, &url, &index) {
                        Ok(registry::SyncOutcome::Updated(i)) => Ok(Some(i)),
                        Ok(registry::SyncOutcome::Unchanged) => Ok(None),
                        Err(e) => Err(e.to_string()),
                    },
                    Message::Synced,
                );
            }
            Message::Synced(r) => {
                self.syncing = false;
                match r {
                    Ok(Some(i)) => {
                        self.index = i;
                        self.refresh_updates();
                        self.plans.clear();
                        self.sync_status = "updated".into();
                        return Task::batch([self.load_icons(), self.auto_updates()]);
                    }
                    Ok(None) => {
                        self.sync_status = "up to date".into();
                        return self.auto_updates();
                    }
                    Err(_) => self.sync_status = "offline, using cached".into(),
                }
            }
            Message::Scan => {
                let index = self.index.clone();
                return work(
                    move || {
                        oxidize::scan(&index)
                            .into_iter()
                            .map(|f| Found {
                                incumbent: f.incumbent.name.clone(),
                                path: f.found_at.display().to_string(),
                                commands: f.commands.clone(),
                                alternatives: f
                                    .alternatives
                                    .iter()
                                    .map(|(a, rel, n)| (a.id().to_string(), *rel, n.map(str::to_string)))
                                    .collect(),
                            })
                            .collect()
                    },
                    Message::Scanned,
                );
            }
            Message::Scanned(found) => self.found = Some(found),
            Message::Pick(id, on) => {
                if on {
                    self.picked.insert(id);
                } else {
                    self.picked.remove(&id);
                }
            }
            Message::SetTheme(t) => {
                self.config.theme = t;
                let _ = self.config.save(&self.paths);
            }
            Message::UsePackageManagers(on) => {
                self.config.use_package_managers = on;
                self.plans.clear();
                let _ = self.config.save(&self.paths);
            }
            Message::StartMenu(on) => {
                let paths = self.paths.clone();
                self.answer_start_menu();
                return work(
                    move || {
                        if on {
                            start_menu::add_own(&paths)
                        } else {
                            start_menu::remove_own(&paths)
                        }
                        .map(|()| start_menu::own_state(&paths))
                        .map_err(|e| e.to_string())
                    },
                    Message::StartMenuDone,
                );
            }
            Message::SkipStartMenu => self.answer_start_menu(),
            Message::UpdateSelf => return self.update_self(),
            Message::SelfUpdated(r) => match r {
                Ok(()) => self.own_update = OwnUpdate::Done,
                Err(e) => {
                    self.own_update = OwnUpdate::Idle;
                    self.notify(format!("Rustyard was not updated: {e}"), true);
                }
            },
            Message::Restart => {
                let started = self.exe.as_ref().map(|exe| std::process::Command::new(exe).spawn());
                match started {
                    Some(Ok(_)) => return iced::exit(),
                    _ => self.notify("Rustyard could not restart. Close it and open it again.", true),
                }
            }
            Message::StartMenuDone(r) => match r {
                Ok(state) => {
                    self.start_menu = Some(state);
                    let done = if state == Own::Missing {
                        "Rustyard is no longer in the Start menu."
                    } else {
                        "Rustyard is in the Start menu. Search for it there."
                    };
                    self.notify(done, false);
                }
                Err(e) => self.notify(e, true),
            },
            Message::AddPath => {
                let paths = self.paths.clone();
                return work(
                    move || pathenv::add_bin_to_path(&paths).map_err(|e| e.to_string()),
                    Message::PathAdded,
                );
            }
            Message::PathAdded(r) => {
                self.path_status = Some(match r {
                    Ok(m) | Err(m) => m,
                })
            }
            Message::SystemTheme(mode) => self.system_dark = mode != Mode::Light,
            Message::Dismiss => self.notice = None,
            Message::Window(op) => return chrome::apply(op),
            Message::Icons(list) => self.icons.extend(list),
        }
        Task::none()
    }
}
