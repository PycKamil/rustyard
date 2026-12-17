//! Questions that need an answer before anything happens.

use super::*;
use iced::widget::column;

impl Rustyard {
    /// The two ways to replace, and everything to know before choosing.
    pub(super) fn mode_choice<'a>(
        &'a self,
        ids: Vec<&str>,
        mode: NameMode,
        blocked: &Option<String>,
    ) -> Element<'a, Message> {
        let (redirect, retire) = match ids.as_slice() {
            [id] => {
                let old = self.old_names(id).join(", ");
                let new = self.index.app(id).map_or(*id, |a| a.manifest.name.as_str());
                (
                    format!("Typing {old} opens {new}"),
                    format!("Retire {old} and use only {new}"),
                )
            }
            _ => (
                "The old names open the new apps".into(),
                "Retire the old names and use only the new ones".into(),
            ),
        };
        let option = |label: String, value| {
            radio(label, value, Some(mode), Message::SetMode)
                .size(16)
                .text_size(13)
                .style(|t: &Theme, status| radio::Style {
                    dot_color: style::accent(t),
                    border_color: style::accent(t),
                    ..radio::default(t, status)
                })
        };
        let mut col = column![
            option(redirect, NameMode::Redirect),
            option(retire, NameMode::Retire),
            muted(
                "For commands you type in a terminal. The old program stays installed, and programs that use it keep \
                 working. The new app may take different options. You can undo this at any time."
            )
            .size(12),
        ]
        .spacing(8);
        let warn = |s: String| {
            text(s).size(12).style(|t: &Theme| text::Style {
                color: Some(t.palette().warning),
            })
        };
        // What an alternative cannot do.
        for id in ids {
            let names = self.old_names(id);
            for f in self.found.iter().flatten() {
                if f.commands.iter().any(|c| names.contains(c))
                    && let Some((_, rel, note)) = f.alternatives.iter().find(|(a, ..)| a == id)
                    && (*rel == Relation::Partial || note.is_some())
                {
                    let why = note
                        .as_deref()
                        .unwrap_or("It covers only part of what the old program does.");
                    col = col.push(warn(format!("{}: {why}", f.incumbent)));
                }
            }
        }
        if let Some(why) = blocked {
            col = col.push(warn(why.clone())).push(
                button(text("Copy the command").size(12))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Copy(replace::ALLOW_COMMAND.into())),
            );
        }
        col.into()
    }

    pub(super) fn dialog_view(&self, d: &Dialog) -> Element<'_, Message> {
        match d {
            Dialog::Install {
                plans,
                update,
                add_path,
                replace,
                blocked,
            } => {
                let verb = match (update, replace) {
                    (true, _) => "Update",
                    (_, Some(_)) => "Replace",
                    _ => "Install",
                };
                let title = if let (Some(_), [p]) = (replace, plans.as_slice()) {
                    format!("Replace {} with {}?", self.old_names(&p.id).join(", "), p.name)
                } else if replace.is_some() {
                    format!("Replace with {} applications?", plans.len())
                } else if plans.len() == 1 {
                    format!("{verb} {} {}?", plans[0].name, version::display(&plans[0].version))
                } else {
                    format!("{verb} {} applications?", plans.len())
                };
                let mut col = column![text(title).size(20).font(style::BOLD)].spacing(14);
                for p in plans {
                    let tone = if p.verification.is_verified() {
                        Tone::Patina
                    } else {
                        Tone::Warn
                    };
                    let mut c = column![
                        row![
                            text(p.name.clone()).size(14).font(style::SEMIBOLD),
                            badge(p.verification.label(), tone)
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        muted(p.summary()).size(13),
                    ]
                    .spacing(4);
                    if !p.verification.is_verified() {
                        c = c.push(text(p.verification.explain()).size(12).style(|t: &Theme| text::Style {
                            color: Some(t.palette().warning),
                        }));
                    }
                    for n in &p.notes {
                        c = c.push(muted(n.clone()).size(12));
                    }
                    if p.elevated {
                        c = c.push(text("Your system will ask for an administrator password.").size(12));
                    }
                    col = col.push(c);
                }
                if let Some(mode) = replace {
                    let auto = plans.iter().filter(|p| p.is_automatic()).map(|p| p.id.as_str());
                    col = col.push(self.mode_choice(auto.collect(), *mode, blocked));
                    for p in plans.iter().filter(|p| !p.is_automatic()) {
                        col = col.push(
                            muted(format!(
                                "{} has its own installer, so the old name is left alone.",
                                p.name
                            ))
                            .size(12),
                        );
                    }
                }
                if !pathenv::bin_on_path(&self.paths) {
                    col = col.push(
                        checkbox(*add_path)
                            .label(format!(
                                "Let terminals find installed programs (adds {} to your PATH)",
                                self.paths.bin.display()
                            ))
                            .text_size(13)
                            .on_toggle(Message::SetAddPath),
                    );
                }
                col.push(
                    row![
                        Space::new().width(FILL),
                        button(text("Cancel").size(13))
                            .padding([6, 14])
                            .style(style::secondary)
                            .on_press(Message::Cancel),
                        replace.map(|_| {
                            button(text("Install copy").size(13))
                                .padding([6, 14])
                                .style(style::secondary)
                                .on_press(Message::ConfirmCopy)
                        }),
                        button(text(verb).size(13))
                            .padding([6, 18])
                            .style(style::primary)
                            .on_press(Message::Confirm),
                    ]
                    .spacing(8),
                )
                .into()
            }
            Dialog::Replace { id, mode, blocked } => column![
                text(format!(
                    "Replace {} with {}?",
                    self.old_names(id).join(", "),
                    self.receipt(id).map_or(id.as_str(), |r| r.name.as_str())
                ))
                .size(20)
                .font(style::BOLD),
                self.mode_choice(vec![id], *mode, blocked),
                row![
                    Space::new().width(FILL),
                    button(text("Cancel").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::Cancel),
                    button(text("Replace").size(13))
                        .padding([6, 18])
                        .style(style::primary)
                        .on_press(Message::Confirm),
                ]
                .spacing(8),
            ]
            .spacing(14)
            .into(),
            Dialog::Uninstall(r) => {
                let what = match &r.method {
                    Method::Package { manager, package } => format!("Rustyard will ask {} to remove `{package}`.", manager.label()),
                    Method::Assisted { .. } => {
                        "Rustyard will delete the installer it downloaded. Remove the application itself where your system lists its apps; on Windows, Rustyard opens that page for you.".into()
                    }
                    Method::Managed { .. } => format!(
                        "Rustyard will delete the {} files and folders it installed. Your settings and data are not touched.",
                        r.files.len() + r.executables.len()
                    ),
                };
                column![
                    text(format!("Uninstall {}?", r.name)).size(20).font(style::BOLD),
                    muted(what).size(13),
                    row![
                        Space::new().width(FILL),
                        button(text("Cancel").size(13))
                            .padding([6, 14])
                            .style(style::secondary)
                            .on_press(Message::Cancel),
                        button(text("Uninstall").size(13))
                            .padding([6, 18])
                            .style(style::danger)
                            .on_press(Message::Confirm),
                    ]
                    .spacing(8),
                ]
                .spacing(14)
                .into()
            }
        }
    }
}
