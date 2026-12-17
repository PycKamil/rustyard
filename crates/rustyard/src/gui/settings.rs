//! Settings.

use super::*;
use iced::widget::column;

impl Rustyard {
    pub(super) fn settings(&self) -> Element<'_, Message> {
        // System / Dark / Light as one segmented control.
        let segment = |label: &'static str, c: ThemeChoice| {
            button(text(label).size(13))
                .padding([5, 14])
                .style(style::segment(self.config.theme == c))
                .on_press(Message::SetTheme(c))
        };
        let segments = container(
            row![
                segment("System", ThemeChoice::System),
                segment("Dark", ThemeChoice::Dark),
                segment("Light", ThemeChoice::Light)
            ]
            .spacing(2),
        )
        .padding(3)
        .style(style::segments);
        // One setting: what it is on the left, its control on the right.
        let setting = |title: String, notes: Vec<text::Text<'static>>, control: Option<Element<'static, Message>>| {
            let mut info = column![text(title).size(14)].spacing(3).width(FILL);
            for n in notes {
                info = info.push(n);
            }
            let mut r = row![info].spacing(16).align_y(Alignment::Center);
            if let Some(c) = control {
                r = r.push(c);
            }
            Element::from(r)
        };
        // Homebrew formulae and casks are two managers with one name.
        let mut labels: Vec<&str> = self.host.managers.iter().map(|m| m.label()).collect();
        labels.dedup();
        let managers = if labels.is_empty() {
            "none".to_string()
        } else {
            labels.join(", ")
        };
        let path_control: Element<'static, Message> = if pathenv::bin_on_path(&self.paths) {
            badge("On PATH", Tone::Patina)
        } else {
            button(text("Add to PATH").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::AddPath)
                .into()
        };
        let mut path_notes = vec![faint(self.paths.bin.display().to_string()).size(12).font(style::MONO)];
        if let Some(s) = &self.path_status {
            path_notes.push(muted(s.clone()).size(12));
        }
        let start_menu = self.start_menu.map(|state| {
            let (what, label, on) = match state {
                Own::Missing | Own::Broken => ("Rustyard is not in the Start menu.", "Add to Start menu", true),
                Own::Here => ("Rustyard is in the Start menu.", "Remove", false),
                Own::Elsewhere => ("The Start menu opens another copy of Rustyard.", "Use this copy", true),
            };
            setting(
                "Start menu".into(),
                vec![muted(what).size(12)],
                Some(
                    button(text(label).size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::StartMenu(on))
                        .into(),
                ),
            )
        });
        let mut installation = vec![
            setting(
                "Use package managers on this computer".into(),
                vec![
                    muted(format!(
                        "When no direct download fits. Found: {managers}. Rustyard never installs a package manager."
                    ))
                    .size(12),
                ],
                Some(
                    checkbox(self.config.use_package_managers)
                        .on_toggle(Message::UsePackageManagers)
                        .into(),
                ),
            ),
            setting("Install location".into(), path_notes, Some(path_control)),
        ];
        installation.extend(start_menu);
        let auto_update: Element<'static, Message> = match self.own_managed() {
            Some(why) => setting("Updates".into(), vec![muted(why).size(12)], None),
            None => setting(
                "Update Rustyard automatically".into(),
                vec![muted("Installs new versions of Rustyard when they come out.").size(12)],
                Some(
                    checkbox(self.config.auto_update.contains(self_update::ID))
                        .on_toggle(|on| Message::AutoUpdate(self_update::ID.into(), on))
                        .into(),
                ),
            ),
        };
        column![
            heading(
                "Settings",
                "Rustyard has no accounts, no telemetry and no background service."
            ),
            Space::new().height(4),
            label("Appearance"),
            group(vec![setting("Theme".into(), vec![], Some(segments.into()))]),
            Space::new().height(4),
            label("Installation"),
            group(installation),
            Space::new().height(4),
            label("Registry"),
            group(vec![setting(
                format!("{} applications", self.index.apps.len()),
                vec![
                    muted(format!(
                        "{}, generated {}",
                        capitalize(&self.sync_status),
                        self.index.generated_at.get(..10).unwrap_or("–")
                    ))
                    .size(12),
                    faint(self.config.registry_url.clone()).size(11).font(style::MONO),
                ],
                Some(
                    button(text(if self.syncing { "Syncing…" } else { "Sync now" }).size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press_maybe((!self.syncing).then_some(Message::Sync))
                        .into()
                ),
            )]),
            Space::new().height(4),
            label("About"),
            group(vec![
                setting(
                format!("Rustyard {VERSION}"),
                vec![
                    muted(format!("MIT license · {}", self.host.platform)).size(12),
                    faint(self.paths.data.display().to_string()).size(11).font(style::MONO),
                    // CC-BY asks for credit where the logo is distributed.
                    faint(
                        "Rust logo © Rust Foundation, CC-BY 4.0, from rust-lang/rust-artwork (converted to PNG and recoloured). \
                         Rustyard is not affiliated with or endorsed by the Rust Foundation."
                    )
                    .size(11),
                ],
                None,
            ),
                auto_update,
            ]),
        ]
        .spacing(12)
        .into()
    }
}
