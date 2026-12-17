//! Finding apps: cards, the front page and the page for one app.

use super::*;
use iced::widget::column;

impl Rustyard {
    /// The single Install / Update / Open control for an application.
    pub(super) fn action<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let id = app.id().to_string();
        if let Some(state) = self.busy.get(app.id()) {
            return muted(*state).size(13).into();
        }
        if app.manifest.kind != Kind::Application {
            return badge(app.manifest.kind.label(), Tone::Neutral);
        }
        if self.receipt(&id).is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                return button(text("Update").size(13))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(Message::Install(vec![id], Intent::Update))
                    .into();
            }
            return button(text("Open").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Launch(id))
                .into();
        }
        let available = app.supports(self.host.platform.os) || matches!(self.plans.get(&id), Some(Ok(_)));
        if !available {
            return faint(format!("Not for {}", self.host.platform.os.label()))
                .size(12)
                .into();
        }
        button(text("Install").size(13).font(style::SEMIBOLD))
            .padding([6, 16])
            .style(style::secondary)
            .on_press(Message::Install(vec![id], Intent::Copy))
            .into()
    }

    pub(super) fn platforms<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let here = self.host.platform.os;
        let mut r = row![].spacing(8);
        for os in Os::ALL {
            let label = os.label();
            r = r.push(if app.supports(os) {
                if os == here {
                    text(label).size(11).style(|t: &Theme| text::Style {
                        color: Some(style::accent(t)),
                    })
                } else {
                    muted(label).size(11)
                }
            } else {
                faint(label).size(11)
            });
        }
        r.into()
    }

    pub(super) fn card<'a>(&'a self, app: &'a App, replaces: Option<(String, Relation)>) -> Element<'a, Message> {
        let replaces = replaces.or_else(|| {
            app.manifest
                .alternatives_to
                .first()
                .map(|a| (self.index.incumbent_name(a.name()).to_string(), a.relation()))
        });
        let mut title = row![text(app.manifest.name.clone()).size(15).font(style::BOLD)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some((name, rel)) = replaces {
            title = title.push(
                muted(match rel {
                    Relation::Direct => format!("replaces {name}"),
                    Relation::Partial => format!("alternative to {name}"),
                })
                .size(12),
            );
        }
        if app.manifest.kind != Kind::Application {
            title = title.push(badge(app.manifest.kind.label(), Tone::Neutral));
        }
        if self.receipt(app.id()).is_some() {
            title = title.push(badge("Installed", Tone::Patina));
        }
        let mut desc = app.description().to_string();
        if desc.chars().count() > 140 {
            desc = desc.chars().take(139).collect::<String>() + "…";
        }
        // A quiet list row: name, what it replaces, one line of description
        // and the star count. Platforms and versions live on the app's page.
        let info = row![
            self.tile(app.id(), &app.manifest.name, 40.0),
            column![title, muted(desc).size(13)].spacing(3).width(FILL)
        ]
        .spacing(14)
        .align_y(Alignment::Center);
        // The whole row opens the app; the action button inside takes its
        // own clicks first.
        button(
            row![info, self.stars(app.meta.stars), self.action(app)]
                .spacing(20)
                .align_y(Alignment::Center),
        )
        .padding([10, 12])
        .width(FILL)
        .style(style::row)
        .on_press(Message::Open(app.id().to_string()))
        .into()
    }

    pub(super) fn stars<'a>(&self, n: u64) -> Element<'a, Message> {
        faint(format!("★ {}", short_number(n))).size(12).into()
    }

    pub(super) fn local_swaps(&self) -> Option<Element<'_, Message>> {
        let os = self.host.platform.os;
        let entries: Vec<(&str, &App, Relation, bool)> = self
            .found
            .as_ref()?
            .iter()
            .filter_map(|f| {
                f.alternatives.iter().find_map(|(id, rel, note)| {
                    let app = self.index.app(id)?;
                    (app.manifest.kind == Kind::Application && app.supports(os)).then_some((
                        f.incumbent.as_str(),
                        app,
                        *rel,
                        note.is_some(),
                    ))
                })
            })
            .collect();
        if entries.is_empty() {
            return None;
        }
        let todo: Vec<String> = entries
            .iter()
            // Partial ones, and those with a caveat, deserve a look one by one.
            .filter(|(_, a, rel, caveat)| *rel == Relation::Direct && !caveat && self.replaceable(a))
            .map(|(_, a, ..)| a.id().to_string())
            .filter(|id| self.receipt(id).is_none() && !self.busy.contains_key(id.as_str()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let n = todo.len();
        // Sidebar and page padding take about 320 px; each card wants 240.
        let cols = (((self.width - 320.0).min(1000.0) / 240.0) as usize).clamp(1, 4);
        // Two rows here; the full list is on Oxidize.
        let shown = (cols * 2).min(entries.len());
        let mut head = row![
            column![
                label("On this computer"),
                muted(format!("{} tools you use have a Rust alternative.", entries.len())).size(13)
            ]
            .spacing(4)
            .width(FILL)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if entries.len() > shown {
            head = head.push(
                button(text(format!("See all {}", entries.len())).size(13))
                    .padding([7, 14])
                    .style(style::secondary)
                    .on_press(Message::Nav(Page::Oxidize)),
            );
        }
        if n > 0 {
            head = head.push(
                button(text(format!("Replace all ({n})")).size(13).font(style::SEMIBOLD))
                    .padding([7, 16])
                    .style(style::primary)
                    .on_press(Message::Install(todo, Intent::Replace)),
            );
        }
        let card = |(inc, app, rel, _): &(&str, &App, Relation, bool)| -> Element<'_, Message> {
            let id = app.id().to_string();
            let control: Element<'_, Message> = if let Some(state) = self.busy.get(app.id()) {
                muted(*state).size(12).into()
            } else if self.receipt(&id).is_some_and(|r| !r.replaces.is_empty()) {
                badge("Replaced", Tone::Patina)
            } else if !self.replaceable(app) && self.receipt(&id).is_some() {
                badge("Installed", Tone::Patina)
            } else if !self.replaceable(app) {
                // A windowed program has no name in the terminal to take over.
                button(text("Install").size(12).font(style::SEMIBOLD))
                    .padding([5, 10])
                    .style(style::secondary)
                    .on_press(Message::Install(vec![id.clone()], Intent::Copy))
                    .into()
            } else {
                // Soft, not orange: a filled button on every card drowns
                // out "Replace all", the one primary action of this section.
                button(text("Replace").size(12).font(style::SEMIBOLD))
                    .padding([5, 10])
                    .style(style::secondary)
                    .on_press(Message::Install(vec![id.clone()], Intent::Replace))
                    .into()
            };
            // The whole card opens the app; the control sits top-right.
            let head = row![
                self.tile(app.id(), &app.manifest.name, 36.0),
                column![
                    rich_text![span::<(), _>(inc.to_string()).strikethrough(true)]
                        .size(12)
                        .style(|t: &Theme| text::Style {
                            color: Some(style::faint(t)),
                        }),
                    text(app.manifest.name.clone()).size(15).font(style::BOLD),
                ]
                .spacing(2)
                .width(FILL),
                control,
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            // The relation runs under the logo, across the card's full width.
            let body = column![head, relation(*rel, true),].spacing(12);
            button(body)
                .padding(14)
                .width(FILL)
                .style(style::swap)
                .on_press(Message::Open(id))
                .into()
        };
        let mut grid = column![].spacing(10);
        for chunk in entries[..shown].chunks(cols) {
            let mut r = row![].spacing(10);
            for e in chunk {
                r = r.push(card(e));
            }
            for _ in chunk.len()..cols {
                r = r.push(Space::new().width(FILL));
            }
            grid = grid.push(r);
        }
        Some(column![head, grid].spacing(16).into())
    }

    /// Featured swaps: what people replace most, each a shortcut to the
    /// alternative's page.
    pub(super) fn swaps(&self) -> Element<'_, Message> {
        let mut r = row![].spacing(12);
        for id in FEATURED {
            let Some(inc) = self.index.incumbent(id) else { continue };
            let Some((app, rel, _)) = self.index.alternatives_for(inc).into_iter().next() else {
                continue;
            };
            let card = column![
                rich_text![span::<(), _>(inc.name.clone()).strikethrough(true)]
                    .size(13)
                    .style(|t: &Theme| text::Style {
                        color: Some(style::faint(t)),
                    }),
                text(app.manifest.name.clone()).size(20).font(style::BOLD),
                relation(rel, true),
            ]
            .spacing(6);
            r = r.push(
                button(card)
                    .width(FILL)
                    .padding(18)
                    .style(style::swap)
                    .on_press(Message::Open(app.id().to_string())),
            );
        }
        r.into()
    }

    pub(super) fn discover(&self) -> Element<'_, Message> {
        let hits = search::search(&self.index, &self.query, Some(self.host.platform.os));
        let search_box = text_input("Search for software you use: VS Code, grep, tmux…", &self.query)
            .on_input(Message::Query)
            .padding([14, 18])
            .size(16)
            .style(style::search);
        let mut col = column![
            Space::new().height(12),
            // "Rust" in the logo orange, its "R" being the Rust logo, as
            // tall as "ust" and on the same baseline (see HEADLINE_LOGO).
            row![
                headline_word("There’s a", None),
                row![
                    container(
                        img::Image::new(RUST_LOGO.clone())
                            .width(HEADLINE_LOGO)
                            .height(HEADLINE_LOGO)
                    )
                    .padding(iced::Padding {
                        top: HEADLINE_LOGO_TOP,
                        ..iced::Padding::ZERO
                    }),
                    headline_word("ust", Some(iced::color!(0xfd5501))),
                ]
                .spacing(1),
                headline_word("alternative for that.", None),
            ]
            .spacing(11)
            .align_y(Alignment::Start)
            .wrap(),
            Space::new().height(10),
            search_box,
        ]
        .spacing(10);
        if self.query.is_empty() {
            col = col.push(self.own_update_row().map(panel));
        }
        if self.start_menu == Some(Own::Missing) && !self.config.start_menu_answered && self.query.is_empty() {
            col = col.push(panel(
                row![
                    muted("Add Rustyard to the Start menu, so you can search for it?")
                        .size(13)
                        .width(FILL),
                    button(text("Not now").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::SkipStartMenu),
                    button(text("Add").size(13).font(style::SEMIBOLD))
                        .padding([6, 14])
                        .style(style::primary)
                        .on_press(Message::StartMenu(true)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ));
        }
        if self.query.is_empty() {
            col = col.push(Space::new().height(24));
            col = match self.local_swaps() {
                Some(local) => col.push(local),
                None => col.push(label("Popular swaps")).push(self.swaps()),
            };
        }
        let count = hits.len();
        let header = if self.query.is_empty() {
            label(&format!("All applications · {count}"))
        } else if hits.is_empty() {
            muted(format!(
                "Nothing found for “{}”. Try what the software does, like “search” or “terminal”.",
                self.query
            ))
            .size(13)
        } else {
            label(&format!("{count} results for “{}”", self.query))
        };
        col = col.push(Space::new().height(24)).push(header);
        let cards =
            Column::with_children(hits.into_iter().take(self.shown).map(|h| self.card(h.app, h.replaces))).spacing(2);
        col = col.push(cards);
        if count > self.shown {
            col = col.push(
                container(
                    button(text(format!("Show all {count}")).size(13))
                        .padding([7, 16])
                        .style(style::secondary)
                        .on_press(Message::More),
                )
                .center_x(FILL)
                .padding([8, 0]),
            );
        }
        col.into()
    }

    pub(super) fn detail_view(&self, id: &str) -> Element<'_, Message> {
        let back = button(text("← Back").size(13))
            .style(style::link)
            .padding(0)
            .on_press(Message::Back);
        let Some(app) = self.index.app(id) else {
            return column![back, muted("This application is no longer in the registry.")]
                .spacing(16)
                .into();
        };
        let receipt = self.receipt(id);
        let mut actions = row![].spacing(8).align_y(Alignment::Center);
        let offer = !self.busy.contains_key(id)
            && app.manifest.kind == Kind::Application
            && app.supports(self.host.platform.os)
            && self.replaceable(app);
        if offer {
            actions = actions.push(
                button(
                    text(format!("Replace {}", self.old_names(id).join(", ")))
                        .size(14)
                        .font(style::SEMIBOLD),
                )
                .padding([9, 20])
                .style(style::primary)
                .on_press(Message::Install(vec![id.into()], Intent::Replace)),
            );
        }
        actions = actions.push(if offer && receipt.is_none() {
            button(text("Install copy").size(14).font(style::SEMIBOLD))
                .padding([9, 20])
                .style(style::secondary)
                .on_press(Message::Install(vec![id.into()], Intent::Copy))
                .into()
        } else {
            self.action(app)
        });
        if receipt.is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                actions = actions.push(
                    button(text("Open").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::Launch(id.into())),
                );
            }
            if !self.busy.contains_key(id) {
                actions = actions.push(
                    button(text("Uninstall").size(13))
                        .padding([6, 14])
                        .style(style::danger)
                        .on_press(Message::AskUninstall(id.into())),
                );
            }
        }
        actions = actions.push(
            button(text("Repository").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Url(app.manifest.repository.clone())),
        );
        if let Some(h) = &app.meta.homepage {
            actions = actions.push(
                button(text("Website").size(13))
                    .padding([6, 14])
                    .style(style::secondary)
                    .on_press(Message::Url(h.clone())),
            );
        }

        let mut kind_row = row![badge(app.manifest.kind.label(), Tone::Neutral)].spacing(6);
        if let Some(c) = &app.manifest.category {
            kind_row = kind_row.push(faint("·").size(12));
            kind_row = kind_row.push(badge(c.clone(), Tone::Neutral));
        }
        if app.meta.archived {
            kind_row = kind_row.push(badge("Archived", Tone::Warn));
        }
        let header = row![
            self.tile(app.id(), &app.manifest.name, 72.0),
            column![
                text(app.manifest.name.clone()).size(28).font(style::BOLD),
                kind_row,
                muted(app.description()).size(14)
            ]
            .spacing(6)
            .width(FILL),
        ]
        .spacing(18)
        .align_y(Alignment::Center);

        let fact = |k: &'static str, v: String| row![faint(k).size(12).width(120), text(v).size(13)].spacing(8);
        let facts = column![
            fact(
                "Latest version",
                app.meta
                    .latest_version
                    .as_deref()
                    .map(version::display)
                    .unwrap_or("–")
                    .to_string()
            ),
            fact(
                "Installed",
                receipt
                    .map(|r| version::display(&r.version).to_string())
                    .unwrap_or_else(|| "No".into())
            ),
            fact("License", app.meta.license.clone().unwrap_or_else(|| "–".into())),
            fact("GitHub stars", short_number(app.meta.stars)),
            fact("Rust share", format!("{}% of the code", app.meta.rust_percent)),
            fact(
                "Last activity",
                app.meta
                    .pushed_at
                    .as_deref()
                    .map(|d| d.get(..10).unwrap_or(d))
                    .unwrap_or("–")
                    .to_string()
            ),
        ]
        .spacing(6);
        let platforms = column![faint("Platforms").size(12), self.platforms(app)].spacing(6);

        let mut replaces = column![label("Replaces")].spacing(10);
        if app.manifest.alternatives_to.is_empty() {
            replaces = replaces.push(muted("No mapping listed.").size(13));
        }
        for alt in &app.manifest.alternatives_to {
            let mut c = column![
                row![
                    text(self.index.incumbent_name(alt.name()).to_string())
                        .size(14)
                        .font(style::SEMIBOLD),
                    relation(alt.relation(), false)
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            ]
            .spacing(3);
            if let Some(n) = alt.notes() {
                c = c.push(muted(n.to_string()).size(13));
            }
            replaces = replaces.push(c);
        }

        let mut col = column![
            back,
            header,
            actions,
            receipt.filter(|r| !r.replaces.is_empty()).map(|r| self.replaced(r)),
            Space::new().height(4),
            panel(row![facts.width(FILL), platforms.width(FILL)].spacing(24)),
            panel(replaces),
        ]
        .spacing(16);

        let tech_toggle = button(
            text(if self.show_tech {
                "Hide technical details"
            } else {
                "Show technical details"
            })
            .size(13),
        )
        .style(style::link)
        .padding(0)
        .on_press(Message::ToggleTech);
        col = col.push(tech_toggle);
        if self.show_tech {
            col = col.push(self.technical(app, receipt));
        }
        col.push(
            faint("Rustyard checks where software comes from, not what it does. Being open source or written in Rust does not make software safe.")
                .size(11),
        )
        .into()
    }

    pub(super) fn technical<'a>(&'a self, app: &'a App, receipt: Option<&'a Receipt>) -> Element<'a, Message> {
        let mono = |s: String| text(s).size(12).font(style::MONO);
        let mut c = column![].spacing(4);
        match self.plans.get(app.id()) {
            None => c = c.push(muted("Working out how to install on this computer…").size(12)),
            Some(Err(e)) => c = c.push(mono(format!("install: {e}"))),
            Some(Ok(p)) => {
                c = c.push(mono(format!("method:       {}", p.method_label())));
                match &p.action {
                    Action::Download {
                        url, file_name, size, ..
                    } => {
                        c = c.push(mono(format!("asset:        {file_name} ({size} bytes)")));
                        c = c.push(mono(format!("source:       {url}")));
                    }
                    Action::Package { manager, package } => {
                        let cmd = manager
                            .command(true, package)
                            .map(|c| c.display())
                            .unwrap_or_else(|e| e.to_string());
                        c = c.push(mono(format!("command:      {cmd}")));
                    }
                }
                c = c.push(mono(format!("verification: {}", p.verification.label())));
                for n in &p.notes {
                    c = c.push(mono(format!("note:         {n}")));
                }
            }
        }
        c = c.push(mono(format!("platform:     {}", self.host.platform)));
        if let Some(cr) = &app.meta.crate_name {
            c = c.push(mono(format!("crate:        {cr}")));
        }
        if let Some(r) = receipt {
            c = c.push(mono(format!("installed as: {}", r.method.label())));
            c = c.push(mono(format!("verified:     {}", r.verification.label())));
            for f in r.files.iter().chain(&r.executables) {
                c = c.push(mono(format!("owns:         {}", f.display())));
            }
        }
        container(c).padding(14).width(FILL).style(style::code).into()
    }
}
