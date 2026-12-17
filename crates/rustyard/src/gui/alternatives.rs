//! Rust alternatives to what is on this computer, and how to port a program.

use super::*;
use iced::widget::column;

impl Rustyard {
    pub(super) fn port_view(&self) -> Element<'_, Message> {
        let code = |lines: &[&str]| -> Element<'_, Message> {
            container(
                Column::with_children(
                    lines
                        .iter()
                        .map(|l| text(l.to_string()).size(12).font(style::MONO).into()),
                )
                .spacing(2),
            )
            .padding(14)
            .width(FILL)
            .style(style::code)
            .into()
        };
        let step = |n: &str, title: &'static str, body: &'static str| {
            row![
                container(text(n.to_string()).size(12).font(style::SEMIBOLD))
                    .padding([2, 8])
                    .style(style::tile),
                column![text(title).size(15).font(style::BOLD), muted(body).size(13)]
                    .spacing(3)
                    .width(FILL),
            ]
            .spacing(12)
        };
        let link = |label: &'static str, url: &'static str| {
            button(text(label).size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Url(url.into()))
        };
        column![
            heading(
                "Oxidize your app",
                "Rewrite a tool you made in Rust, then put it in front of everyone looking for a faster one."
            ),
            label("1 · Port it to Rust"),
            muted("Rust Anything is a third-party, open-source (MIT) tool. It records how your current program behaves, replays the same inputs against the Rust port and shows where the two differ, so you can rewrite piece by piece. It runs locally with no account. Rustyard does not vouch for it; read what it does before running it.")
                .size(13),
            code(&["cargo install rust-anything", "rust-anything doctor", "rust-anything analyze ."]),
            muted("`analyze` ranks what to port first. Your coding agent writes the Rust; `diff` and `gate` check it against the recording. A pass covers only the inputs that were tested.").size(13),
            row![link("Rust Anything on GitHub", RUST_ANYTHING)].spacing(8),
            Space::new().height(12),
            label("2 · List it on Rustyard"),
            step("1", "Publish releases", "A public GitHub repository, mostly Rust, with prebuilt downloads (zip or tar.gz per platform) on each release. Add a SHA-256 checksum file so installs show as verified."),
            step("2", "Write a manifest", "A few lines of TOML in registry/apps/<id>.toml. No scripts: Rustyard only downloads and unpacks."),
            code(&[
                "name = \"mytool\"",
                "repository = \"https://github.com/you/mytool\"",
                "category = \"terminal\"",
                "alternatives_to = [\"grep\"]",
            ]),
            step("3", "Check it locally", "The registry tool resolves your latest release on all six platforms and tells you what is missing."),
            code(&["rustyard-registry validate registry"]),
            step("4", "Open a pull request", "Once merged, the daily registry build picks it up and every Rustyard sees it on the next sync."),
            row![link("Contribution guide", CONTRIBUTING)].spacing(8),
        ]
        .spacing(12)
        .into()
    }

    pub(super) fn oxidize_view(&self) -> Element<'_, Message> {
        let scanned = self.found.is_some();
        let mut top = row![
            heading(
                "Oxidize your stack",
                "Programs on this computer that have a Rust alternative."
            ),
            Space::new().width(FILL),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if scanned {
            top = top.push(
                button(text("Scan again").size(13))
                    .padding([7, 14])
                    .style(style::secondary)
                    .on_press(Message::Scan),
            );
        }
        let note = faint(
            "The scan checks programs on your PATH and in your app menu, and runs only on this computer. \
             Replacing changes what the old name opens; the old program stays installed.",
        )
        .size(12);
        let legend = row![relation(Relation::Direct, false), relation(Relation::Partial, false)]
            .spacing(24)
            .wrap();
        let mut col = column![top, note, legend].spacing(12);
        let Some(found) = &self.found else {
            return col
                .push(Space::new().height(8))
                .push(panel(
                    row![
                        muted("Find the programs you use that have a Rust alternative.")
                            .size(14)
                            .width(FILL),
                        button(text("Scan this computer").size(13).font(style::SEMIBOLD))
                            .padding([7, 16])
                            .style(style::primary)
                            .on_press(Message::Scan),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                ))
                .into();
        };
        if found.is_empty() {
            return col
                .push(panel(
                    muted("None of the programs the registry knows about are on this computer.").size(14),
                ))
                .into();
        }
        let os = self.host.platform.os;
        for f in found {
            let mut rows = column![];
            for (i, (id, rel, notes)) in f.alternatives.iter().enumerate() {
                let Some(app) = self.index.app(id) else { continue };
                let installed = self.receipt(id).is_some();
                let available = app.supports(os) && app.manifest.kind == Kind::Application;
                let picked = self.picked.contains(id);
                // Left: the pick. Right: state for what cannot be picked.
                let pick: Element<'_, Message> = if available && !installed {
                    let id2 = id.clone();
                    checkbox(picked)
                        .on_toggle(move |on| Message::Pick(id2.clone(), on))
                        .into()
                } else {
                    Space::new().width(16).into()
                };
                let mut desc = app.description().to_string();
                if desc.chars().count() > 110 {
                    desc = desc.chars().take(109).collect::<String>() + "…";
                }
                let mut info = column![
                    row![
                        text(app.manifest.name.clone()).size(14).font(style::BOLD),
                        relation_tag(*rel),
                        faint(format!("★ {}", short_number(app.meta.stars))).size(12),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    muted(desc).size(13),
                ]
                .spacing(3)
                .width(FILL);
                if let Some(n) = notes {
                    info = info.push(faint(n.clone()).size(12));
                }
                let trailing: Element<'_, Message> = if installed {
                    badge("Installed", Tone::Patina)
                } else if !available {
                    faint(format!("Not for {}", os.label())).size(12).into()
                } else {
                    button(text("Details").size(12))
                        .padding([4, 8])
                        .style(style::quiet)
                        .on_press(Message::Open(id.clone()))
                        .into()
                };
                let line = row![pick, self.tile(id, &app.manifest.name, 36.0), info, trailing]
                    .spacing(14)
                    .align_y(Alignment::Center);
                // Clicking a row ticks it; one already installed opens its page.
                let press = if installed || !available {
                    Message::Open(id.clone())
                } else {
                    Message::Pick(id.clone(), !picked)
                };
                if i > 0 {
                    rows = rows.push(
                        container(container(Space::new()).width(FILL).height(1).style(style::divider)).padding([0, 12]),
                    );
                }
                rows = rows.push(
                    button(line)
                        .width(FILL)
                        .padding([12, 12])
                        .style(style::pick_row)
                        .on_press(press),
                );
            }
            col = col.push(Space::new().height(8)).push(
                row![
                    text(f.incumbent.clone()).size(15).font(style::SEMIBOLD),
                    faint(f.path.clone()).size(11).font(style::MONO),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
            col = col.push(container(rows).padding(6).width(FILL).style(style::card));
        }
        // Room under the last card for the floating bar.
        col.push(Space::new().height(72)).into()
    }

    /// Picked alternatives on Oxidize that are not installed yet.
    pub(super) fn picked_ids(&self) -> Vec<String> {
        self.picked
            .iter()
            .filter(|id| self.receipt(id).is_none())
            .cloned()
            .collect()
    }

    /// The bar pinned to the bottom of Oxidize once something is picked,
    /// so picks can be acted on without scrolling to the end.
    pub(super) fn oxidize_bar(&self) -> Option<Element<'_, Message>> {
        if self.page != Page::Oxidize || self.detail.is_some() || self.found.as_ref().is_none_or(|f| f.is_empty()) {
            return None;
        }
        let ids = self.picked_ids();
        let n = ids.len();
        if n == 0 {
            return None;
        }
        let choice = |intent| Some(Message::Install(ids.clone(), intent));
        let summary = if n == 1 {
            text("1 alternative picked").size(13).font(style::SEMIBOLD)
        } else {
            text(format!("{n} alternatives picked")).size(13).font(style::SEMIBOLD)
        };
        Some(
            container(
                row![
                    summary.width(FILL),
                    button(text("Install copy").size(13))
                        .padding([7, 14])
                        .style(style::secondary)
                        .on_press_maybe(choice(Intent::Copy)),
                    button(text("Replace").size(13).font(style::SEMIBOLD))
                        .padding([7, 18])
                        .style(style::primary)
                        .on_press_maybe(choice(Intent::Replace)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([10, 12])
            .max_width(640)
            .style(style::bar)
            .into(),
        )
    }
}
