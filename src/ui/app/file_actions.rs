//! Semantic file actions and incremental preview navigation.
use super::*;
use crate::fold::create::Kind as CreateKind;
use crate::ui::overlays;
use std::path::Path;
impl App {
    pub(super) fn request_delete(&mut self, sources: Vec<PathBuf>, keyboard: bool) {
        if sources.iter().any(|p| crate::fold::location::is_archive(p)) {
            self.overlays.open_confirm(Confirm {
                title: "remove from ZIP".into(),
                body: vec!["Stage removal? The archive changes only when you save.".into()],
                yes: "remove",
                no: "keep",
                pending: Pending::QueueDelete(sources),
            });
            return;
        }
        let auto = matches!(self.cfg.ops.trash, crate::fold::TrashMode::Auto);
        let disabled_drive = if auto && !sources.is_empty() {
            let state = self.core.state();
            let drives: Vec<_> = sources
                .iter()
                .filter_map(|source| {
                    state
                        .places
                        .locations
                        .iter()
                        .filter(|location| source.starts_with(&location.path))
                        .max_by_key(|location| location.path.components().count())
                        .filter(|location| {
                            location
                                .info
                                .as_ref()
                                .is_some_and(|info| info.trash_disabled)
                        })
                        .map(trash_warning::DriveKey::from_location)
                })
                .collect();
            (drives.len() == sources.len() && drives.iter().all(|drive| drive == &drives[0]))
                .then(|| drives[0].clone())
        } else {
            None
        };
        if let Some(drive) = disabled_drive {
            if self.suppressed_trash_warnings.contains(&drive) {
                if keyboard {
                    self.overlays
                        .open_confirm(Confirm::queue_delete(sources, true));
                } else if self.cfg.ops.confirm_delete {
                    self.overlays
                        .open_confirm(Confirm::delete_permanently(sources));
                } else {
                    self.core
                        .send(Command::QueuePermanentDeleteSources(sources));
                }
            } else {
                self.overlays
                    .open_trash_warning(trash_warning::Prompt::new(sources, drive));
            }
        } else {
            let permanent = matches!(self.cfg.ops.trash, crate::fold::TrashMode::Never)
                || (auto && !self.view.trash_available);
            if keyboard {
                self.overlays
                    .open_confirm(Confirm::queue_delete(sources, permanent));
            } else if permanent && self.cfg.ops.confirm_delete {
                self.overlays
                    .open_confirm(Confirm::delete_permanently(sources));
            } else {
                self.core.send(Command::QueueDeleteSources(sources));
            }
        }
        self.repaint = true;
    }

    pub(super) fn open_actions_modal(&mut self) {
        self.open_file_menu(0, 0);
        if let (Some(regions), Some(Overlay::Context(menu))) =
            (self.layout.last.as_ref(), self.overlays.current_mut())
        {
            menu.center_in(regions.area);
        }
    }

    pub(super) fn open_directory_menu(&mut self, x: u16, y: u16) {
        let dir = self.view.active_dir.clone();
        self.overlays.open_context(
            overlays::context::Target {
                clicked: dir.clone(),
                directory: true,
                sources: vec![],
                destination: dir.clone(),
                create_dir: dir,
                editable: false,
                archive_writable: None,
            },
            (x, y),
        );
        self.repaint = true;
    }

    pub(super) fn request_pdf_pages(&mut self, direction: i32) {
        use crate::fold::preview::model::Content;
        let Some(Preview::Document(d)) = self.view.preview.as_deref() else {
            return;
        };
        if d.extension.is_some() {
            return;
        }
        let Content::Pages(pages) = &d.content else {
            return;
        };
        let visible = self
            .layout
            .last
            .as_ref()
            .map(|r| panels::preview::content_rect(r.rect_of(ModuleId::Preview)).height as usize)
            .unwrap_or(10);
        let width = self
            .layout
            .last
            .as_ref()
            .map(|r| panels::preview::content_rect(r.rect_of(ModuleId::Preview)).width)
            .unwrap_or(80);
        let total = panels::preview::lines(self.view.preview.as_deref().unwrap(), width).len();
        let page = if direction < 0 && self.preview_scroll < 3 {
            pages
                .first()
                .and_then(|p| (p.number > 1).then(|| p.number.saturating_sub(3).max(1)))
        } else if direction > 0 && self.preview_scroll.saturating_add(visible + 3) >= total {
            d.next_page
        } else {
            None
        };
        let Some(page) = page else {
            return;
        };
        let generation = self.core.state().preview_generation;
        if self.pdf_requested == Some((generation, page)) {
            return;
        }
        self.pdf_requested = Some((generation, page));
        let path = self
            .core
            .state()
            .preview
            .as_ref()
            .map(|(path, _)| path.clone());
        if let Some(path) = path {
            self.core.send(Command::PreviewPage {
                path,
                generation,
                page,
            });
        }
    }

    pub(super) fn open_file_menu(&mut self, x: u16, y: u16) {
        let state = self.core.state();
        let create_dir = self.view.active_dir.clone();
        let target = if let Some(entry) = state.cursor_entry() {
            let sources = if state.selection.is_marked(&entry.path) {
                state.selection.paths().map(Path::to_path_buf).collect()
            } else {
                vec![entry.path.clone()]
            };
            let destination = if self.commander {
                self.panes[1 - self.active_pane].dir.clone()
            } else {
                create_dir.clone()
            };
            overlays::context::Target {
                clicked: entry.path.clone(),
                directory: entry.is_dir_like(),
                sources,
                destination,
                create_dir: create_dir.clone(),
                editable: crate::ui::editor::is_editable(entry),
                archive_writable: state.listings.get(&create_dir).map(|l| l.archive_writable),
            }
        } else {
            drop(state);
            self.open_directory_menu(x, y);
            return;
        };
        drop(state);
        self.overlays.open_context(target, (x, y));
        self.repaint = true;
    }
    pub(super) fn context_action(
        &mut self,
        target: overlays::context::Target,
        action: overlays::context::Action,
    ) {
        use overlays::context::{Action as A, Request};
        if matches!(
            action,
            A::ArchiveSave | A::ArchiveDiscard | A::ArchiveSaveAs
        ) {
            if let Some(id) = self.parked_archive_editor() {
                self.change_tab(Command::SwitchTab(id));
                self.layout.focus_set(ModuleId::Preview);
                self.note = Some((
                    "Save or discard and exit this tab’s archive editor first".into(),
                    NoteLevel::Warning,
                    Instant::now(),
                ));
                return;
            }
            if self
                .editor
                .as_ref()
                .is_some_and(|e| e.origin.is_some() && e.interacted)
            {
                self.note = Some((
                    "Save or discard and exit the editor first".into(),
                    NoteLevel::Warning,
                    Instant::now(),
                ));
                self.layout.focus_set(ModuleId::Preview);
                return;
            }
            if self.editor_transition(preview_extensions::EditorTransition::Context(
                target.clone(),
                action,
            )) {
                return;
            }
            if self.editor.as_ref().is_some_and(|e| e.origin.is_some()) {
                self.finish_archive_editor();
            }
            self.core.send(Command::SyncArchiveEdits);
            self.core.send(Command::ClosePreview);
        }
        match action {
            A::Trash | A::Undo => {
                let mode = if action == A::Trash {
                    crate::fold::recovery::Mode::Trash
                } else {
                    crate::fold::recovery::Mode::Undo
                };
                self.overlays.open_recovery(mode);
                self.core.send(Command::LoadRecovery(mode));
            }
            A::Tabs => self.open_tab_picker(None),
            A::NextTheme => self.act(Action::NextTheme),
            A::PrevTheme => self.act(Action::PrevTheme),
            A::TogglePresentation => self.act(Action::TogglePresentation),
            A::Open => {
                let current_matches = self
                    .core
                    .state()
                    .cursor_entry()
                    .is_some_and(|e| e.path == target.clicked);
                if target.directory {
                    self.core.send(Command::Push(target.clicked));
                } else if crate::fold::archive::Format::from_path(&target.clicked).is_some() {
                    if let Ok(location) = crate::fold::location::Location::from_key(&target.clicked)
                        .and_then(|l| l.enter_archive())
                    {
                        self.core.send(Command::Push(location.key()));
                    }
                } else if current_matches {
                    self.activate_entry();
                } else {
                    self.core.send(Command::OpenExternal(target.clicked));
                }
            }
            A::Preview => {
                self.layout.focus_set(ModuleId::Preview);
                self.core.send(Command::Preview(target.clicked));
            }
            A::Edit => self.start_editor(target.clicked),
            A::Mark => self.core.send(Command::ToggleMarkPath(target.clicked)),
            A::CopyCurrentPath => {
                let path = crate::fold::location::display(&target.create_dir);
                match self.copy_ui_text(&path) {
                    Ok(message) => {
                        self.note = Some((
                            format!("current path {message}"),
                            NoteLevel::Info,
                            Instant::now(),
                        ));
                    }
                    Err(error) => {
                        self.note = Some((
                            format!("could not copy path: {error}"),
                            NoteLevel::Warning,
                            Instant::now(),
                        ));
                    }
                }
            }
            A::CopyToClipboard => {
                let count = target.sources.len();
                self.note = Some(match self.copy_files_to_clipboard(&target.sources) {
                    Ok(message) => (
                        format!(
                            "{count} {} {message}",
                            if count == 1 { "item" } else { "items" }
                        ),
                        NoteLevel::Info,
                        Instant::now(),
                    ),
                    Err(error) => (
                        format!("could not copy to clipboard: {error}"),
                        NoteLevel::Warning,
                        Instant::now(),
                    ),
                });
            }
            A::Rename => self.overlays.open_rename(target.clicked),
            A::CreateFile => self
                .overlays
                .open_create(target.create_dir, CreateKind::File),
            A::CreateDirectory => self
                .overlays
                .open_create(target.create_dir, CreateKind::Directory),
            A::Delete => self.request_delete(target.sources, false),
            A::Copy | A::Move => self.overlays.open_destination(Request {
                archive_options: Default::default(),
                kind: if action == A::Copy {
                    OpKind::Copy
                } else {
                    OpKind::Move
                },
                sources: target.sources,
                destination: target.destination,
            }),
            A::Compress => {
                let name = if target.sources.len() == 1 {
                    target
                        .clicked
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    "Archive".into()
                };
                let destination = target
                    .clicked
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(format!("{name}.zip"));
                self.overlays.open_destination(Request {
                    archive_options: Default::default(),
                    kind: OpKind::Compress(crate::fold::archive::Format::Zip),
                    sources: target.sources,
                    destination,
                });
            }
            A::ArchiveSave | A::ArchiveDiscard | A::ArchiveTest => {
                self.core.send(Command::QueueOperation {
                    kind: match action {
                        A::ArchiveSave => OpKind::ArchiveSave,
                        A::ArchiveDiscard => OpKind::ArchiveDiscard,
                        _ => OpKind::ArchiveTest,
                    },
                    sources: vec![target.create_dir],
                    dest: None,
                })
            }
            A::ArchiveSaveAs => {
                let mut destination = crate::fold::location::Location::from_key(&target.create_dir)
                    .ok()
                    .and_then(|l| {
                        if let crate::fold::location::Location::Archive { source, .. } = l {
                            Some(source.file.with_file_name(format!(
                                    "copy-{}",
                                    source
                                        .nested
                                        .last()
                                        .map(|m| m.name.as_path())
                                        .unwrap_or(&source.file)
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                )))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                if target.archive_writable == Some(false) {
                    destination.set_extension("zip");
                }
                self.overlays.open_destination(Request {
                    archive_options: Default::default(),
                    kind: OpKind::ArchiveSave,
                    sources: vec![target.create_dir],
                    destination,
                });
            }
            A::ArchiveUnlock => self.overlays.open_destination(Request {
                archive_options: Default::default(),
                kind: OpKind::ArchiveTest,
                sources: vec![],
                destination: target.create_dir,
            }),
            A::Extract => {
                // Each archive has its own atomic destination and queue row.
                if target.sources.len() == 1 {
                    self.overlays.open_destination(Request {
                        archive_options: Default::default(),
                        kind: OpKind::Extract,
                        destination: crate::fold::archive::destination(&target.clicked),
                        sources: target.sources,
                    });
                } else {
                    self.overlays.open_destination(Request {
                        archive_options: Default::default(),
                        kind: OpKind::Extract,
                        destination: target.destination,
                        sources: target.sources,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use starcore::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_name(app: &mut App, name: &str) {
        for ch in name.chars() {
            app.key(key(KeyCode::Char(ch)));
        }
        app.key(key(KeyCode::Enter));
    }

    fn choose_create(app: &mut App, action: overlays::context::Action) {
        app.open_actions_modal();
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected the file actions menu")
        };
        let steps = if menu.target.sources.is_empty() {
            1
        } else {
            8 + usize::from(menu.target.editable)
        };
        for _ in 0..steps {
            app.key(key(KeyCode::Down));
        }
        app.key(key(KeyCode::Right));
        if action == overlays::context::Action::CreateDirectory {
            app.key(key(KeyCode::Down));
        }
        app.key(key(KeyCode::Enter));
        assert!(matches!(app.overlays.current(), Some(Overlay::Create(_))));
    }

    fn app() -> (App, crate::ui::fake::Fake) {
        let cfg = crate::config::Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            PathBuf::from("/nonexistent/config.toml"),
            None,
            starcore::graphics::Graphics::disabled(),
        );
        fake.pump();
        app.tick();
        (app, fake)
    }
    fn cursor(app: &mut App, name: &str) {
        app.refresh();
        let index = app
            .view
            .rows
            .iter()
            .position(|r| r.name.trim_end_matches('/') == name)
            .unwrap();
        app.core.send(Command::CursorTo(index));
        app.refresh();
    }

    #[test]
    fn new_file_is_created_by_worker_and_selected_in_fold() {
        let (mut app, fake) = app();
        choose_create(&mut app, overlays::context::Action::CreateFile);
        type_name(&mut app, "new note.txt");
        let path = fake.fixture.path("new note.txt");
        assert!(!path.exists(), "creation should wait for the IO worker");
        fake.pump();
        app.tick();
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        assert_eq!(app.view.cursor_path.as_ref(), Some(&path));
        assert!(app.view.rows.iter().any(|row| row.name == "new note.txt"));

        choose_create(&mut app, overlays::context::Action::CreateFile);
        type_name(&mut app, "new note.txt");
        fake.pump();
        app.tick();
        assert!(app.note.as_ref().unwrap().0.contains("File exists"));
        assert_eq!(std::fs::read(&path).unwrap(), b"");
    }

    #[test]
    fn new_hidden_file_becomes_visible_and_selected() {
        let (mut app, fake) = app();
        choose_create(&mut app, overlays::context::Action::CreateFile);
        type_name(&mut app, ".new-hidden");
        fake.pump();
        app.tick();
        assert!(app.view.show_hidden);
        assert_eq!(app.view.cursor_path, Some(fake.fixture.path(".new-hidden")));
    }

    #[test]
    fn new_directory_from_empty_commander_pane_is_enterable() {
        let (mut app, fake) = app();
        app.key(key(KeyCode::Char('v')));
        app.refresh();
        cursor(&mut app, "empty");
        app.key(key(KeyCode::Enter));
        fake.pump();
        app.tick();
        assert!(app.view.rows.is_empty());

        app.open_file_menu(2, 2);
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected an empty-directory menu")
        };
        assert_eq!(
            menu.actions,
            vec![
                overlays::context::Action::CopyCurrentPath,
                overlays::context::Action::CreateFile,
                overlays::context::Action::CreateDirectory,
                overlays::context::Action::Tabs
            ]
        );
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Right));
        app.key(key(KeyCode::Enter));
        assert!(matches!(app.overlays.current(), Some(Overlay::Create(_))));
        type_name(&mut app, "inside.txt");
        fake.pump();
        app.tick();
        assert!(fake.fixture.path("empty/inside.txt").is_file());
        choose_create(&mut app, overlays::context::Action::CreateDirectory);
        type_name(&mut app, "nested");
        let path = fake.fixture.path("empty/nested");
        assert!(!path.exists());
        fake.pump();
        app.tick();
        assert!(path.is_dir());
        assert_eq!(app.view.cursor_path.as_ref(), Some(&path));
        app.key(key(KeyCode::Enter));
        fake.pump();
        app.tick();
        assert_eq!(app.view.active_dir, path);
    }

    #[test]
    fn commander_creation_selects_item_in_requesting_pane_after_focus_switch() {
        let (mut app, fake) = app();
        app.key(key(KeyCode::Char('v')));
        app.refresh();
        let source_dir = app.view.active_dir.clone();
        choose_create(&mut app, overlays::context::Action::CreateDirectory);
        type_name(&mut app, "from left");
        app.key(key(KeyCode::BackTab));
        let right_dir = app.view.active_dir.clone();
        fake.pump();
        app.tick();
        assert!(source_dir.join("from left").is_dir());
        assert_eq!(app.view.active_dir, right_dir);
        app.key(key(KeyCode::Tab));
        app.refresh();
        assert_eq!(app.view.cursor_path, Some(source_dir.join("from left")));
    }
    #[test]
    fn context_target_does_not_capture_unrelated_marks() {
        let (mut app, fake) = app();
        cursor(&mut app, "blob.bin");
        app.core.send(Command::ToggleMark);
        cursor(&mut app, "notes.txt");
        app.open_file_menu(2, 2);
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!()
        };
        assert_eq!(menu.target.sources, vec![fake.fixture.path("notes.txt")]);
        assert!(fake
            .state()
            .selection
            .is_marked(&fake.fixture.path("blob.bin")));
    }
    #[test]
    fn edit_is_available_for_text_but_not_binary() {
        let (mut app, _fake) = app();
        cursor(&mut app, "notes.txt");
        app.open_actions_modal();
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected actions menu")
        };
        assert!(menu.actions.contains(&overlays::context::Action::Edit));
        app.key(key(KeyCode::Esc));

        cursor(&mut app, "blob.bin");
        app.open_actions_modal();
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected actions menu")
        };
        assert!(!menu.actions.contains(&overlays::context::Action::Edit));
    }

    #[test]
    fn copy_current_path_is_available_with_a_file_highlighted() {
        let (mut app, fake) = app();
        cursor(&mut app, "blob.bin");
        app.open_actions_modal();
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected actions menu")
        };
        assert!(menu
            .actions
            .contains(&overlays::context::Action::CopyCurrentPath));
        assert_eq!(menu.target.clicked, fake.fixture.path("blob.bin"));
        assert_eq!(menu.target.create_dir, fake.home());
    }

    #[test]
    fn confirmed_permanent_delete_does_not_retry_the_broken_trash() {
        let (mut app, fake) = app();
        let path = fake.fixture.path("blob.bin");
        app.on_confirmed(Pending::DeletePermanently(vec![path]));
        assert_eq!(
            app.core.state().queue.iter().last().unwrap().kind,
            OpKind::Delete(crate::fold::ops::DeleteHow::Permanent)
        );
    }

    #[test]
    fn disabled_trash_warning_can_be_cancelled_or_suppressed_for_this_drive() {
        use crate::fold::places::{Location, LocationInfo, LocationKind};

        let (mut app, fake) = app();
        let path = fake.fixture.path("blob.bin");
        let mount = fake.home().to_path_buf();
        fake.state_mut().places.locations.push(Location {
            name: "Archive".into(),
            path: mount.clone(),
            kind: LocationKind::Device,
            unmount_source: None,
            info: Some(LocationInfo {
                source: "/dev/sdb1".into(),
                trash_disabled: true,
                ..LocationInfo::default()
            }),
        });
        for keyboard in [true, false] {
            app.request_delete(vec![path.clone()], keyboard);
            assert!(matches!(
                app.overlays.current(),
                Some(Overlay::TrashWarning(_))
            ));
            assert!(app.core.state().queue.iter().next().is_none());
            app.key(key(KeyCode::Esc));
        }

        app.request_delete(vec![path.clone()], true);
        app.key(key(KeyCode::Char('d')));
        assert!(app.suppressed_trash_warnings.is_empty());
        assert_eq!(
            app.core.state().queue.iter().last().unwrap().kind,
            OpKind::Delete(crate::fold::ops::DeleteHow::Permanent)
        );

        app.request_delete(vec![path.clone()], true);
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::TrashWarning(_))
        ));
        app.key(key(KeyCode::Char('s')));
        assert_eq!(app.suppressed_trash_warnings.len(), 1);
        assert_eq!(
            app.core.state().queue.iter().last().unwrap().kind,
            OpKind::Delete(crate::fold::ops::DeleteHow::Permanent)
        );

        app.request_delete(vec![path.clone()], true);
        assert!(
            matches!(app.overlays.current(), Some(Overlay::Confirm(c)) if matches!(&c.pending, Pending::DeletePermanently(paths) if paths == &vec![path.clone()]))
        );
        app.key(key(KeyCode::Esc));
        app.request_delete(vec![path.clone()], false);
        assert!(matches!(app.overlays.current(), Some(Overlay::Confirm(_))));
        app.key(key(KeyCode::Esc));

        app.cfg.ops.confirm_delete = false;
        app.request_delete(vec![path.clone()], false);
        assert!(!app.overlays.is_open());
        assert_eq!(
            app.core.state().queue.iter().last().unwrap().kind,
            OpKind::Delete(crate::fold::ops::DeleteHow::Permanent)
        );

        let other = tempfile::tempdir().unwrap();
        fake.state_mut().places.locations.push(Location {
            name: "Other".into(),
            path: other.path().to_path_buf(),
            kind: LocationKind::Device,
            unmount_source: None,
            info: Some(LocationInfo {
                source: "/dev/sdc1".into(),
                trash_disabled: true,
                ..LocationInfo::default()
            }),
        });
        app.request_delete(vec![other.path().join("image.png")], false);
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::TrashWarning(_))
        ));

        let (fresh, _) = self::app();
        assert!(fresh.suppressed_trash_warnings.is_empty());
    }
    #[test]
    fn compression_is_visible_in_operations_before_it_runs() {
        let (mut app, fake) = app();
        let source = fake.fixture.path("blob.bin");
        app.after_overlay_answer(Answer::Operation(overlays::context::Request {
            archive_options: Default::default(),
            kind: OpKind::Compress(crate::fold::archive::Format::Zip),
            sources: vec![source],
            destination: fake.fixture.path("test.zip"),
        }));
        app.refresh();
        assert_eq!(app.view.ops.len(), 1);
        assert!(!fake.fixture.path("test.zip").exists());
        app.core.send(Command::Run);
        fake.pump();
        assert!(fake.fixture.path("test.zip").exists());
        assert_eq!(
            fake.state().queue.iter().next().unwrap().status,
            crate::fold::ops::OpStatus::Done
        );
    }
    #[test]
    fn comic_reader_navigates_without_moving_browser_and_keeps_archive_browse() {
        use std::io::Write;
        let (mut app, fake) = app();
        let path = fake.fixture.path("book.cbz");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let pixels = std::fs::read(fake.fixture.path("pictures/harbour.png")).unwrap();
        for page in [10, 2, 1] {
            zip.start_file(
                format!("page{page}.png"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(&pixels).unwrap();
        }
        zip.finish().unwrap();
        app.core.send(Command::Reload);
        fake.pump();
        app.refresh();
        cursor(&mut app, "book.cbz");
        app.key(key(KeyCode::Enter));
        fake.pump();
        app.refresh();
        assert_eq!(app.layout.focus(), ModuleId::Preview);
        let cursor_before = app.view.cursor_path.clone();
        for (input, page, file) in [
            (KeyCode::Char('n'), 2, "page2.png"),
            (KeyCode::PageDown, 3, "page10.png"),
            (KeyCode::Home, 1, "page1.png"),
        ] {
            app.key(key(input));
            fake.pump();
            app.refresh();
            let Some(Preview::Document(d)) = app.view.preview.as_deref() else {
                panic!("missing comic preview")
            };
            assert_eq!(d.kind, "Comic book", "{:?}", d.notice);
            assert_eq!(d.image_page, Some(page));
            assert_eq!(d.total_pages, Some(3));
            assert!(d.image.is_some());
            assert!(d
                .fields
                .iter()
                .any(|field| field.label == "View" && field.value.ends_with(file)));
            assert_eq!(app.view.cursor_path, cursor_before);
        }
        app.word_click(panels::Word::ComicNext);
        fake.pump();
        app.refresh();
        assert!(
            matches!(app.view.preview.as_deref(), Some(Preview::Document(d)) if d.image_page == Some(2))
        );
        for (width, height) in [(60, 21), (100, 30)] {
            let area = Rect::new(0, 0, width, height);
            let mut buffer = Buffer::empty(area);
            app.draw(area, &mut buffer);
            let frame: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(frame.contains("prev"));
            assert!(frame.contains("next"));
            assert!(frame.contains("Comic book") || frame.contains("Page 2 / 3"));
        }
        #[cfg(feature = "terminal-graphics")]
        {
            use starcore::terminal_graphics::{
                protocol::{Component, Viewport},
                session::Controller,
            };
            app.enable_graphical();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let scene = Controller::scene(&mut app, Viewport::default());
                if scene
                    .components
                    .iter()
                    .any(|component| matches!(component, Component::Image { png: Some(_), .. }))
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "native comic raster never became ready"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        app.word_click(panels::Word::BrowseArchive);
        fake.pump();
        app.refresh();
        assert_ne!(app.view.active_dir, fake.home());
    }

    #[test]
    fn pdf_extension_renders_and_navigates_without_changing_browser_cursor() {
        let (mut app, fake) = app();
        let path = fake.fixture.path("book.pdf");
        crate::fold::testing::write_pdf(&path, 4);
        app.core.send(Command::Reload);
        fake.pump();
        app.tick();
        cursor(&mut app, "book.pdf");
        app.core.send(Command::Preview(path));
        fake.pump();
        app.refresh();
        app.key(KeyEvent::new(
            KeyCode::Char('2'),
            starcore::crossterm::event::KeyModifiers::ALT,
        ));
        assert_eq!(app.layout.focus(), ModuleId::Preview);
        let cursor_before = app.view.cursor_path.clone();
        let Some(Preview::Document(d)) = app.view.preview.as_deref() else {
            panic!()
        };
        assert!(d.image.is_some());
        assert_eq!(d.image_page, Some(1));
        app.key(KeyEvent::new(
            KeyCode::Char('n'),
            starcore::crossterm::event::KeyModifiers::NONE,
        ));
        fake.pump();
        app.refresh();
        let Some(Preview::Document(d)) = app.view.preview.as_deref() else {
            panic!()
        };
        assert_eq!(d.image_page, Some(2));
        assert_eq!(app.view.cursor_path, cursor_before);
        app.key(KeyEvent::new(
            KeyCode::Char('t'),
            starcore::crossterm::event::KeyModifiers::NONE,
        ));
        fake.pump();
        app.refresh();
        let Some(Preview::Document(d)) = app.view.preview.as_deref() else {
            panic!()
        };
        assert!(d.image.is_none());
        assert!(
            panels::preview::lines(app.view.preview.as_deref().unwrap(), 80)
                .iter()
                .any(|line| line.contains("Page 2 contents"))
        );
    }
}
