//! What is installed and what can be updated.

use super::*;
use iced::widget::column;

impl Rustyard {
    /// One line about a newer Rustyard, with the step to take.
    pub(super) fn own_update_row(&self) -> Option<Element<'_, Message>> {
        let act = |label: &'static str, m: Option<Message>| {
            button(text(label).size(13))
                .padding([6, 14])
                .style(style::primary)
                .on_press_maybe(m)
        };
        let (what, button) = if self.own_update == OwnUpdate::Done {
            let what = "Rustyard is updated. Restart it to use the new version.".to_string();
            (
                what,
                Some(act("Restart", self.busy.is_empty().then_some(Message::Restart))),
            )
        } else {
            let new = version::display(&self.own_release()?.version);
            match self.own_managed() {
                Some(why) => (format!("Rustyard {new} is out. {why}"), None),
                None if self.own_update == OwnUpdate::Running => {
                    (format!("Rustyard {new} is out."), Some(act("Updating…", None)))
                }
                None => (
                    format!("Rustyard {new} is out. You have {VERSION}."),
                    Some(act("Update", Some(Message::UpdateSelf))),
                ),
            }
        };
        Some(
            row![muted(what).size(13).width(FILL), button]
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
        )
    }

    /// What an app replaced, and the way back.
    pub(super) fn replaced<'a>(&self, r: &'a Receipt) -> Element<'a, Message> {
        let names = |mode| {
            let v: Vec<&str> = r
                .replaces
                .iter()
                .filter(|t| t.mode == mode)
                .map(|t| t.command.as_str())
                .collect();
            (!v.is_empty()).then(|| v.join(", "))
        };
        let mut line = row![].spacing(8).align_y(Alignment::Center);
        if let Some(n) = names(NameMode::Redirect) {
            line = line.push(muted(format!("Replaces {n}: the old name opens {}.", r.name)).size(12));
        }
        if let Some(n) = names(NameMode::Retire) {
            line = line.push(muted(format!("Replaces {n}: the old name is retired.")).size(12));
        }
        if !self.busy.contains_key(&r.id) {
            line = line.push(
                button(text("Undo").size(12))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Restore(r.id.clone())),
            );
        }
        line.into()
    }

    pub(super) fn installed(&self) -> Element<'_, Message> {
        let mut col = column![heading(
            "Installed",
            "Applications Rustyard installed and keeps track of."
        )]
        .spacing(16);
        if self.receipts.is_empty() {
            return col
                .push(muted("Nothing installed yet. Find something on Discover.").size(14))
                .push(
                    button(text("Go to Discover").size(13))
                        .padding([6, 14])
                        .style(style::primary)
                        .on_press(Message::Nav(Page::Discover)),
                )
                .into();
        }
        let mut list = Vec::new();
        for r in &self.receipts {
            let busy = self.busy.get(&r.id);
            let mut actions = row![].spacing(8).align_y(Alignment::Center);
            match busy {
                Some(s) => actions = actions.push(muted(*s).size(13)),
                None => {
                    if !matches!(r.method, Method::Package { .. }) {
                        let id = r.id.clone();
                        actions = actions.push(
                            checkbox(self.config.auto_update.contains(&r.id))
                                .label("Auto-update")
                                .text_size(12)
                                .on_toggle(move |on| Message::AutoUpdate(id.clone(), on)),
                        );
                    }
                    actions = actions
                        .push(
                            button(text("Open").size(13))
                                .padding([6, 14])
                                .style(style::secondary)
                                .on_press(Message::Launch(r.id.clone())),
                        )
                        .push(
                            button(text("Uninstall").size(13))
                                .padding([6, 10])
                                .style(style::danger)
                                .on_press(Message::AskUninstall(r.id.clone())),
                        );
                }
            }
            let tone = if r.verification.is_verified() {
                Tone::Patina
            } else {
                Tone::Warn
            };
            let info = mouse_area(
                row![
                    self.tile(&r.id, &r.name, 40.0),
                    column![
                        row![
                            text(r.name.clone()).size(15).font(style::BOLD),
                            muted(version::display(&r.version).to_string()).size(13)
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        row![muted(r.method.label()).size(12), badge(r.verification.label(), tone)]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        (!r.replaces.is_empty()).then(|| self.replaced(r)),
                    ]
                    .spacing(4)
                    .width(FILL)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .interaction(mouse::Interaction::Pointer)
            .on_press(Message::Open(r.id.clone()));
            list.push(row![info, actions].spacing(12).align_y(Alignment::Center).into());
        }
        col = col.push(group(list));
        if !pathenv::bin_on_path(&self.paths) && self.receipts.iter().any(|r| !r.executables.is_empty()) {
            col = col.push(
                row![
                    muted(format!(
                        "Terminal programs are in {}, which is not on your PATH.",
                        self.paths.bin.display()
                    ))
                    .size(13)
                    .width(FILL),
                    button(text("Add to PATH").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::AddPath)
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
            if let Some(s) = &self.path_status {
                col = col.push(muted(s.clone()).size(12));
            }
        }
        col.into()
    }

    pub(super) fn updates_view(&self) -> Element<'_, Message> {
        let updates = self.updates();
        let check = button(
            text(if self.syncing {
                "Checking…"
            } else {
                "Check for updates"
            })
            .size(13),
        )
        .padding([6, 14])
        .style(style::secondary)
        .on_press_maybe((!self.syncing).then_some(Message::Sync));
        let mut top = row![
            heading("Updates", "New versions of applications Rustyard installed."),
            Space::new().width(FILL),
            check
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !updates.is_empty() {
            let ids: Vec<String> = updates.iter().map(|u| u.id.clone()).collect();
            top = top.push(
                button(text("Update all").size(13))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(Message::Install(ids, Intent::Update)),
            );
        }
        let mut col = column![top, faint(format!("Registry {}.", self.sync_status)).size(12)].spacing(16);
        let own = self.own_update_row();
        if updates.is_empty() && own.is_none() {
            col = col.push(panel(muted("Everything is up to date.").size(14)));
        }
        col = col.push(own.map(panel));
        let mut rows = Vec::new();
        for u in updates {
            let Some(app) = self.index.app(&u.id) else { continue };
            rows.push(
                row![
                    self.tile(&u.id, &u.name, 40.0),
                    column![
                        text(u.name.clone()).size(15).font(style::BOLD),
                        muted(format!(
                            "{} → {}",
                            version::display(&u.installed),
                            version::display(&u.latest)
                        ))
                        .size(13)
                    ]
                    .spacing(3)
                    .width(FILL),
                    self.action(app),
                ]
                .spacing(14)
                .align_y(Alignment::Center)
                .into(),
            );
        }
        if !rows.is_empty() {
            col = col.push(group(rows));
        }
        col.push(
            faint("Applications installed through a package manager are updated by that package manager.").size(12),
        )
        .into()
    }
}
