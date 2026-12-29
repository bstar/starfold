//! STAR/FOLD's theme: the shared one, plus the roles a file manager needs.
//!
//! The shared built-in theme files are STAR/CORE's and are shared with
//! STAR/AMP and STAR/CORD. None of them says anything about a directory
//! listing, and they should not have to: a theme is eight colours and a
//! base16 scheme, and everything else is derived from those. So `[fold]` is
//! derived here, out of the same palette the core resolved, and a file that
//! *does* state a `[fold]` table has the last word.
//!
//! Derivation rather than a table of literals is what keeps a theme honest,
//! as STAR/CORD's `[chat]` table puts it: one rule per role, run over sixteen
//! palettes and asserted legible by a test, is a few hundred colours that
//! are all correct.

mod playtronics;

use std::ops::Deref;

use serde::{Deserialize, Serialize};
use starcore::theme::color::Rgb;
use starcore::theme::{pick, Registry, Resolve, Theme as Core, ThemeFile};

/// Optional native palette roles, expressed as the same hex colors as the
/// rest of a theme. This keeps light wells independent of raised frame faces.
#[cfg(feature = "terminal-graphics")]
#[derive(Default, Deserialize)]
#[serde(default)]
struct GraphicalColors {
    bg: Option<Rgb>,
    inset_bg: Option<Rgb>,
    fg: Option<Rgb>,
    muted: Option<Rgb>,
    accent: Option<Rgb>,
    selected: Option<Rgb>,
    border: Option<Rgb>,
    error: Option<Rgb>,
    /// A period desktop's chrome in place of the rack's: `warp`, `nextstep`.
    chrome: Option<super::desk::Chrome>,
}
#[cfg(feature = "terminal-graphics")]
impl GraphicalColors {
    fn apply(
        self,
        mut palette: starcore::native_surface::style::Palette,
    ) -> starcore::native_surface::style::Palette {
        let rgb = |c: Rgb| [c.r, c.g, c.b];
        for (target, value) in [
            (&mut palette.bg, self.bg),
            (&mut palette.fg, self.fg),
            (&mut palette.muted, self.muted),
            (&mut palette.accent, self.accent),
            (&mut palette.selected, self.selected),
            (&mut palette.border, self.border),
            (&mut palette.error, self.error),
        ] {
            if let Some(value) = value {
                *target = rgb(value);
            }
        }
        if let Some(value) = self.inset_bg {
            palette.inset_bg = Some(rgb(value));
        }
        palette
    }
}

/// The `[fold]` table, as a theme file may state it.
///
/// Every field optional: a theme states the two it cares about and lets the
/// rest fall out of its palette.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FoldColors {
    pub dir_fg: Option<Rgb>,
    pub symlink_fg: Option<Rgb>,
    pub exec_fg: Option<Rgb>,
    pub hidden_fg: Option<Rgb>,
    pub marked_fg: Option<Rgb>,
    pub marked_bg: Option<Rgb>,
    pub crumb_fg: Option<Rgb>,
    pub crumb_active_fg: Option<Rgb>,
    pub size_fg: Option<Rgb>,
    pub time_fg: Option<Rgb>,
    pub kind_fg: Option<Rgb>,
    pub progress_fg: Option<Rgb>,
    pub progress_bg: Option<Rgb>,
    pub conflict_fg: Option<Rgb>,
    pub error_fg: Option<Rgb>,
}

/// The same roles, resolved.
#[derive(Debug, Clone)]
pub struct Fold {
    /// A directory's name, and a symlink to one.
    pub dir_fg: Rgb,
    pub symlink_fg: Rgb,
    pub exec_fg: Rgb,
    /// A dotfile, when hidden files are shown at all.
    pub hidden_fg: Rgb,
    /// The mark glyph and the row of a marked entry.
    pub marked_fg: Rgb,
    pub marked_bg: Rgb,
    /// A folded level's line, and the active level's rule.
    pub crumb_fg: Rgb,
    pub crumb_active_fg: Rgb,
    /// The size, time and kind columns: metadata, quieter than the name.
    pub size_fg: Rgb,
    pub time_fg: Rgb,
    pub kind_fg: Rgb,
    /// The running operation's bar.
    pub progress_fg: Rgb,
    pub progress_bg: Rgb,
    /// A queued operation that is waiting on a conflict answer.
    pub conflict_fg: Rgb,
    /// A listing that could not be read, an operation that failed.
    pub error_fg: Rgb,
}

/// WCAG AA for normal text. Anything carrying words clears this against
/// whatever it is drawn on.
const TEXT_CONTRAST: f64 = 4.5;

/// WCAG AA for a graphical mark: the progress bar, a mark glyph.
const MARK_CONTRAST: f64 = 3.0;

/// How far a marked row's background is pulled from the panel toward the
/// accent. Low: the name still has to be read on it.
const TINT: f64 = 0.20;

/// What the file said, or what the palette implies held to a contrast floor.
///
/// The floor is only ever applied to a *derived* colour. A theme that names a
/// role names it.
fn stated_or(stated: Option<Rgb>, derived: Rgb, against: Rgb, target: f64) -> Rgb {
    stated.unwrap_or_else(|| derived.ensure_contrast(against, target))
}

impl Fold {
    fn derive(core: &Core, f: &FoldColors, b16: Option<&starcore::theme::schema::Base16>) -> Self {
        let bg = core.panel_bg;

        // Every role names the base16 slot it comes from. The spec's own
        // meanings: 08 red, 09 orange, 0A yellow, 0B green, 0C cyan, 0D blue,
        // 0E magenta. Directories are blue because every `ls --color` since
        // 1996 has drawn them blue, and a file manager that chose otherwise
        // would be arguing with the reader's reflexes.
        let dir_fg = stated_or(
            f.dir_fg,
            pick(None, b16.map(|b| b.base0D), core.accent),
            bg,
            TEXT_CONTRAST,
        );
        let marked_base = pick(f.marked_fg, b16.map(|b| b.base0A), core.warn);
        // A marked row's tint, checked against the panel rather than against
        // `fg` -- see STAR/CORD's `spoiler_bg`, which this is copied from.
        // The tint carries no letters of its own (the marked glyph does, and
        // is checked against *this* colour below), so what has to hold is
        // that a marked row can be told apart from an unmarked one, not that
        // some particular foreground reads on it -- a weak accent, as
        // winamp-classic's is, would otherwise leave a 20% mix a hair from
        // invisible.
        let marked_bg = stated_or(f.marked_bg, bg.mix(core.accent, TINT), bg, MARK_CONTRAST);
        let marked_fg = stated_or(f.marked_fg, marked_base, marked_bg, TEXT_CONTRAST);
        let progress_bg = stated_or(f.progress_bg, bg.mix(core.fg, 0.15), bg, 1.0);

        Self {
            dir_fg,
            symlink_fg: stated_or(
                f.symlink_fg,
                pick(None, b16.map(|b| b.base0C), core.accent),
                bg,
                TEXT_CONTRAST,
            ),
            exec_fg: stated_or(
                f.exec_fg,
                pick(None, b16.map(|b| b.base0B), core.ok),
                bg,
                TEXT_CONTRAST,
            ),
            hidden_fg: stated_or(f.hidden_fg, core.dim, bg, TEXT_CONTRAST),
            marked_fg,
            marked_bg,
            crumb_fg: stated_or(f.crumb_fg, core.dim, bg, TEXT_CONTRAST),
            crumb_active_fg: stated_or(f.crumb_active_fg, core.header_fg, bg, TEXT_CONTRAST),
            size_fg: stated_or(f.size_fg, core.row_meta_fg, bg, TEXT_CONTRAST),
            time_fg: stated_or(f.time_fg, core.row_meta_fg, bg, TEXT_CONTRAST),
            kind_fg: stated_or(f.kind_fg, core.dim, bg, TEXT_CONTRAST),
            progress_fg: stated_or(f.progress_fg, core.accent, progress_bg, MARK_CONTRAST),
            progress_bg,
            conflict_fg: stated_or(
                f.conflict_fg,
                pick(None, b16.map(|b| b.base09), core.warn),
                bg,
                TEXT_CONTRAST,
            ),
            error_fg: stated_or(
                f.error_fg,
                pick(None, b16.map(|b| b.base08), core.error),
                bg,
                TEXT_CONTRAST,
            ),
        }
    }

    /// The roles that carry words, and what each is drawn on. The legibility
    /// test walks this; naming it here is what stops a new role being added
    /// without one.
    #[cfg(test)]
    fn text_roles(&self, panel_bg: Rgb) -> Vec<(&'static str, Rgb, Rgb)> {
        vec![
            ("dir_fg", self.dir_fg, panel_bg),
            ("symlink_fg", self.symlink_fg, panel_bg),
            ("exec_fg", self.exec_fg, panel_bg),
            ("hidden_fg", self.hidden_fg, panel_bg),
            ("marked_fg", self.marked_fg, self.marked_bg),
            ("crumb_fg", self.crumb_fg, panel_bg),
            ("crumb_active_fg", self.crumb_active_fg, panel_bg),
            ("size_fg", self.size_fg, panel_bg),
            ("time_fg", self.time_fg, panel_bg),
            ("kind_fg", self.kind_fg, panel_bg),
            ("conflict_fg", self.conflict_fg, panel_bg),
            ("error_fg", self.error_fg, panel_bg),
        ]
    }

    /// Roles that carry no letters: the progress bar's fill against its own
    /// track, and the marked row's tint against the plain panel, which has to
    /// be told apart from an unmarked row at a glance.
    #[cfg(test)]
    fn mark_roles(&self, panel_bg: Rgb) -> Vec<(&'static str, Rgb, Rgb)> {
        vec![
            ("progress_fg", self.progress_fg, self.progress_bg),
            ("marked_bg", self.marked_bg, panel_bg),
        ]
    }
}

/// The theme STAR/FOLD draws with: the shared one, plus `[fold]`.
///
/// `Deref` rather than a hundred delegating accessors, so `theme.accent` and
/// `theme.fold.dir_fg` read the same way and every STAR/CORE widget takes
/// `&*theme`.
#[derive(Debug, Clone)]
pub struct Theme {
    pub(crate) workspace_accent: Option<Rgb>,
    core: Core,
    pub fold: Fold,
    pub(crate) graphical_rows: bool,
    #[cfg(feature = "terminal-graphics")]
    graphical_core: Core,
    #[cfg(feature = "terminal-graphics")]
    graphical_palette: starcore::native_surface::style::Palette,
    /// `[graphical] selected`, only when the theme file states it.
    #[cfg(feature = "terminal-graphics")]
    graphical_selection: Option<Rgb>,
    /// `[graphical] chrome`, for the same reason.
    #[cfg(feature = "terminal-graphics")]
    graphical_chrome: Option<super::desk::Chrome>,
    #[cfg(feature = "terminal-graphics")]
    graphical_fold: Fold,
    #[cfg(feature = "terminal-graphics")]
    cell_fold: Fold,
    #[cfg(feature = "terminal-graphics")]
    pub(crate) rack: super::rack::Colors,
}

impl Theme {
    pub fn outline(&self) -> bool {
        #[cfg(feature = "terminal-graphics")]
        return self.rack.chrome == Some(super::desk::Chrome::Outline);
        #[cfg(not(feature = "terminal-graphics"))]
        false
    }

    /// Whether graphical mode draws desktop chrome.
    pub fn desktop_chrome(&self) -> bool {
        #[cfg(feature = "terminal-graphics")]
        return self.rack.chrome.is_some();
        #[cfg(not(feature = "terminal-graphics"))]
        false
    }

    #[cfg(feature = "terminal-graphics")]
    pub fn set_graphical_palette(&mut self, palette: crate::config::GraphicalPalette) {
        use starcore::native_surface::style::REFERENCE_PALETTE;
        let palette = match palette {
            crate::config::GraphicalPalette::Classic => REFERENCE_PALETTE,
            crate::config::GraphicalPalette::Theme => self.graphical_palette,
        };
        if self.rack.style().palette != palette {
            let square = self.rack.square;
            self.rack = super::rack::Colors::from_palette(palette);
            self.rack.square = square;
            if palette == self.graphical_palette {
                self.rack.selection = self.graphical_selection;
                self.rack.chrome = self.graphical_chrome;
            }
            self.graphical_core = self.core.clone();
            self.rack.apply(&mut self.graphical_core);
            self.graphical_fold = Fold::derive(&self.graphical_core, &FoldColors::default(), None);
            if self.graphical_rows {
                self.fold = self.graphical_fold.clone();
            }
        }
    }

    #[cfg(feature = "terminal-graphics")]
    pub fn set_graphical(&mut self, graphical: bool) {
        if self.graphical_rows != graphical {
            self.fold = if graphical {
                &self.graphical_fold
            } else {
                &self.cell_fold
            }
            .clone();
            self.graphical_rows = graphical;
        }
    }
    pub fn file_cursor_bg(&self) -> Rgb {
        if self.graphical_rows {
            self.panel_bg.mix(self.accent, 0.28)
        } else {
            self.row_cursor_bg.ensure_contrast(self.panel_bg, 3.0)
        }
    }

    pub fn file_marked_bg(&self) -> Rgb {
        if self.graphical_rows {
            self.panel_bg.mix(self.accent, 0.14)
        } else {
            self.fold.marked_bg
        }
    }
}

impl Deref for Theme {
    type Target = Core;

    fn deref(&self) -> &Core {
        #[cfg(feature = "terminal-graphics")]
        if self.graphical_rows {
            return &self.graphical_core;
        }
        &self.core
    }
}

impl Resolve for Theme {
    fn resolve(file: &ThemeFile) -> Self {
        if file.meta.id == "system"
            && (file.meta.name.eq_ignore_ascii_case("playtronics") || playtronics::system_active())
        {
            if let Ok(outline) = ThemeFile::parse(include_str!("../../themes/playtronics.toml")) {
                return playtronics::resolve(&outline, playtronics::current());
            }
        }
        if file.meta.id == "playtronics" {
            return playtronics::resolve(file, playtronics::current());
        }
        Self::resolve_file(file)
    }

    fn core(&self) -> &Core {
        &self.core
    }
}

impl Theme {
    pub fn playtronics_changed(&self) -> bool {
        self.workspace_accent.is_some_and(|accent| accent != playtronics::current())
    }

    fn resolve_file(file: &ThemeFile) -> Self {
        let core = Core::resolve(file);
        // A malformed `[fold]` table costs the table, not the theme.
        let stated: FoldColors = file.table("fold").unwrap_or_else(|e| {
            tracing::warn!("{}: the [fold] table was ignored: {e}", core.id);
            FoldColors::default()
        });
        let fold = Fold::derive(&core, &stated, file.base16.as_ref());
        #[cfg(feature = "terminal-graphics")]
        let stated_graphical = file
            .table::<GraphicalColors>("graphical")
            .unwrap_or_else(|error| {
                tracing::warn!("{}: the [graphical] table was ignored: {error}", core.id);
                GraphicalColors::default()
            });
        #[cfg(feature = "terminal-graphics")]
        let graphical_selection = stated_graphical.selected;
        #[cfg(feature = "terminal-graphics")]
        let graphical_chrome = stated_graphical.chrome;
        #[cfg(feature = "terminal-graphics")]
        let graphical_palette = stated_graphical.apply(super::rack::Colors::palette(&core));
        #[cfg(feature = "terminal-graphics")]
        let mut rack = super::rack::Colors::from_palette(graphical_palette);
        #[cfg(feature = "terminal-graphics")]
        {
            rack.selection = graphical_selection;
            rack.chrome = graphical_chrome;
        }
        #[cfg(feature = "terminal-graphics")]
        let mut graphical_core = core.clone();
        #[cfg(feature = "terminal-graphics")]
        rack.apply(&mut graphical_core);
        #[cfg(feature = "terminal-graphics")]
        let graphical_fold = Fold::derive(
            &graphical_core,
            &FoldColors {
                dir_fg: stated.dir_fg.or(Some(graphical_core.accent)),
                crumb_active_fg: stated.crumb_active_fg.or(Some(graphical_core.accent)),
                ..stated
            },
            file.base16.as_ref(),
        );
        Self {
            #[cfg(feature = "terminal-graphics")]
            cell_fold: fold.clone(),
            workspace_accent: None,
            #[cfg(feature = "terminal-graphics")]
            graphical_palette,
            #[cfg(feature = "terminal-graphics")]
            graphical_selection,
            #[cfg(feature = "terminal-graphics")]
            graphical_chrome,
            #[cfg(feature = "terminal-graphics")]
            graphical_core,
            #[cfg(feature = "terminal-graphics")]
            graphical_fold,
            #[cfg(feature = "terminal-graphics")]
            rack,
            core,
            fold,
            graphical_rows: false,
        }
    }
}

/// Where the themes come from: the same directory as the rest of STAR/FOLD's
/// files, spelled with STAR/CORE's `Paths` because that is what [`Registry`]
/// takes.
pub const THEME_PATHS: starcore::paths::Paths = crate::paths::PATHS;

pub const EXTRA_THEMES: &[starcore::theme::Builtin] = &[
    starcore::theme::Builtin {
        id: "playtronics",
        toml: include_str!("../../themes/playtronics.toml"),
    },
    starcore::theme::Builtin {
        id: "gruvbox-light",
        toml: include_str!("../../themes/gruvbox-light.toml"),
    },
    starcore::theme::Builtin {
        id: "gruvbox-light-soft",
        toml: include_str!("../../themes/gruvbox-light-soft.toml"),
    },
    starcore::theme::Builtin {
        id: "dos-shell",
        toml: include_str!("../../themes/dos-shell.toml"),
    },
    starcore::theme::Builtin {
        id: "norton-commander",
        toml: include_str!("../../themes/norton-commander.toml"),
    },
    starcore::theme::Builtin {
        id: "windows-311",
        toml: include_str!("../../themes/windows-311.toml"),
    },
];
static THEMES: std::sync::LazyLock<Vec<starcore::theme::Builtin>> =
    std::sync::LazyLock::new(|| {
        starcore::theme::BUILTINS
            .iter()
            .chain(EXTRA_THEMES)
            .map(|b| starcore::theme::Builtin {
                id: b.id,
                toml: b.toml,
            })
            .collect()
    });
pub fn registry() -> Registry<Theme> {
    Registry::new(THEME_PATHS).with_builtins(&THEMES)
}

/// A resolved built-in, for the tests in every other module that need
/// something to draw with.
#[cfg(test)]
pub mod tests_support {
    use super::{Resolve as _, Theme, ThemeFile};

    pub fn theme(id: &str) -> Theme {
        let builtin = starcore::theme::builtin::BUILTINS
            .iter()
            .chain(super::EXTRA_THEMES)
            .find(|b| b.id == id)
            .unwrap_or_else(|| panic!("no built-in theme {id}"));
        Theme::resolve(&ThemeFile::parse(builtin.toml).expect("a built-in parses"))
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::theme;
    use super::*;
    use starcore::theme::builtin::BUILTINS;

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn rack_themes_keep_text_legible_and_restore_cell_colors() {
        for builtin in BUILTINS.iter().chain(EXTRA_THEMES) {
            let mut theme = theme(builtin.id);
            let before = (theme.panel_bg, theme.accent, theme.fold.dir_fg);
            theme.set_graphical(true);
            for fg in [
                theme.fg,
                theme.dim,
                theme.accent,
                theme.empty_fg,
                theme.fold.dir_fg,
            ] {
                assert!(
                    fg.contrast(theme.panel_bg) >= 4.49,
                    "{}: {fg:?}",
                    builtin.id
                );
            }
            theme.set_graphical(false);
            assert_eq!((theme.panel_bg, theme.accent, theme.fold.dir_fg), before);
        }
    }

    #[test]
    fn fold_themes_are_selectable_and_match_their_ids() {
        let registry = registry();
        for b in EXTRA_THEMES {
            let theme = registry.load(b.id).unwrap();
            assert_eq!(theme.core().id, b.id);
            assert!(registry.selectable().iter().any(|id| id == b.id));
        }
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn native_palette_overrides_survive_switching_classic_on_and_off() {
        for b in EXTRA_THEMES {
            let mut theme = theme(b.id);
            let wanted = theme.rack.style().palette;
            theme.set_graphical_palette(crate::config::GraphicalPalette::Classic);
            theme.set_graphical_palette(crate::config::GraphicalPalette::Theme);
            assert_eq!(theme.rack.style().palette, wanted);
        }
        let mut windows = theme("windows-311");
        windows.set_graphical(true);
        assert_eq!(windows.panel_bg, Rgb::new(255, 255, 255));
        assert_eq!(windows.rack.frame, Rgb::new(192, 192, 192));
    }

    #[test]
    fn every_builtin_resolves_with_a_fold_table() {
        for b in BUILTINS.iter().chain(EXTRA_THEMES) {
            let t = Theme::resolve(&ThemeFile::parse(b.toml).unwrap());
            assert_ne!(t.fold.dir_fg, t.panel_bg, "{}: directories vanish", b.id);
        }
    }

    /// The test the whole derivation exists to pass.
    ///
    /// Sixteen palettes, fourteen roles, and nobody looking at any of them.
    /// A rule that produces an unreadable colour on one scheme in sixteen is
    /// the normal outcome of writing rules for colours, and this is what
    /// catches it. A failure here is fixed in [`Fold::derive`], never by
    /// special-casing the theme that tripped it.
    #[test]
    fn every_builtin_fold_role_is_legible() {
        for b in BUILTINS.iter().chain(EXTRA_THEMES) {
            assert_legible(b.id, &theme(b.id));
        }

        // And the desktop's own palette, where there is one -- the one theme
        // nobody here chose, and exactly the case a rule written against
        // sixteen known palettes can fail on. Skipped rather than faked where
        // no desktop theme is set, because a synthesised one would be a
        // seventeenth builtin with a misleading name.
        if let Some((file, _)) = starcore::theme::system::theme() {
            assert_legible("system", &Theme::resolve(&file));
        }
    }

    #[test]
    fn system_playtronics_keeps_outline_and_semantic_colors() {
        let mut source = ThemeFile::parse(include_str!("../../themes/playtronics.toml")).unwrap();
        source.meta.id = "system".into();
        source.meta.name = "playtronics".into();
        let theme = Theme::resolve(&source);
        assert_eq!(theme.core.id, "playtronics");
        #[cfg(feature = "terminal-graphics")]
        assert!(theme.rack.desk().unwrap().outline());
        assert_legible("system", &theme);
    }

    fn assert_legible(id: &str, t: &Theme) {
        for (role, fg, bg) in t.fold.text_roles(t.panel_bg) {
            let c = bg.contrast(fg);
            assert!(
                c >= TEXT_CONTRAST,
                "{id}: {role} is {c:.2}:1 against its background"
            );
        }
        for (role, fg, bg) in t.fold.mark_roles(t.panel_bg) {
            let c = bg.contrast(fg);
            assert!(
                c >= MARK_CONTRAST,
                "{id}: {role} is {c:.2}:1 against its background"
            );
        }
    }

    /// A file that states a role gets that role, unchanged, whatever the
    /// derivation would have produced. Themes are allowed to be exact.
    #[test]
    fn a_stated_role_wins() {
        let f = ThemeFile::parse(
            r##"
            [meta]
            name = "Stated"
            variant = "dark"
            [app]
            bg = "#000000"
            fg = "#ffffff"
            [fold]
            dir_fg = "#ff0000"
            "##,
        )
        .unwrap();
        let t = Theme::resolve(&f);
        assert_eq!(t.fold.dir_fg, Rgb::new(0xff, 0, 0));
    }

    /// A `[fold]` table that is not a `[fold]` table costs the table and
    /// nothing else. The core tables still fail loudly; this one is
    /// decoration over a working palette.
    #[test]
    fn a_malformed_fold_table_does_not_lose_the_theme() {
        let f = ThemeFile::parse(
            r##"
            [meta]
            name = "Broken"
            variant = "dark"
            [app]
            bg = "#101010"
            fg = "#e0e0e0"
            [fold]
            dir_fg = "not a colour"
            "##,
        )
        .unwrap();
        let t = Theme::resolve(&f);
        assert_eq!(t.bg, Rgb::new(0x10, 0x10, 0x10));
        assert!(t.panel_bg.contrast(t.fold.dir_fg) >= TEXT_CONTRAST);
    }

    /// `[fold]` is TOML written by a person, so every field it can state has
    /// to survive being read back exactly.
    #[test]
    fn the_fold_table_round_trips_through_serde() {
        let stated = FoldColors {
            dir_fg: Some(Rgb::new(0x11, 0x22, 0x33)),
            symlink_fg: Some(Rgb::new(0x44, 0x55, 0x66)),
            exec_fg: None,
            hidden_fg: Some(Rgb::new(0x77, 0x88, 0x99)),
            marked_fg: None,
            marked_bg: Some(Rgb::new(0xaa, 0xbb, 0xcc)),
            crumb_fg: None,
            crumb_active_fg: None,
            size_fg: Some(Rgb::new(0x01, 0x02, 0x03)),
            time_fg: None,
            kind_fg: None,
            progress_fg: Some(Rgb::new(0x0a, 0x0b, 0x0c)),
            progress_bg: None,
            conflict_fg: Some(Rgb::new(0x1a, 0x2b, 0x3c)),
            error_fg: Some(Rgb::new(0xff, 0x00, 0xff)),
        };
        let text = toml::to_string(&stated).expect("a fold table serialises");
        let back: FoldColors = toml::from_str(&text).expect("it parses back");
        assert_eq!(back.dir_fg, stated.dir_fg);
        assert_eq!(back.symlink_fg, stated.symlink_fg);
        assert_eq!(back.exec_fg, stated.exec_fg);
        assert_eq!(back.hidden_fg, stated.hidden_fg);
        assert_eq!(back.marked_fg, stated.marked_fg);
        assert_eq!(back.marked_bg, stated.marked_bg);
        assert_eq!(back.crumb_fg, stated.crumb_fg);
        assert_eq!(back.crumb_active_fg, stated.crumb_active_fg);
        assert_eq!(back.size_fg, stated.size_fg);
        assert_eq!(back.time_fg, stated.time_fg);
        assert_eq!(back.kind_fg, stated.kind_fg);
        assert_eq!(back.progress_fg, stated.progress_fg);
        assert_eq!(back.progress_bg, stated.progress_bg);
        assert_eq!(back.conflict_fg, stated.conflict_fg);
        assert_eq!(back.error_fg, stated.error_fg);

        // And through a whole theme file, by round-tripping the resolved
        // table verbatim: what a person wrote in `[fold]` is what they get
        // back, not a derivation over it.
        let file = ThemeFile::parse(
            r##"
            [meta]
            name = "Round Trip"
            variant = "dark"
            [app]
            bg = "#101010"
            fg = "#e0e0e0"
            [fold]
            dir_fg = "#112233"
            "##,
        )
        .unwrap();
        let t = Theme::resolve(&file);
        assert_eq!(t.fold.dir_fg, Rgb::new(0x11, 0x22, 0x33));
    }
}
