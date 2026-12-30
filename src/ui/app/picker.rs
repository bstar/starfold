//! Portal sessions have no workspace controls. Navigation never implies consent.
use super::*;
use starcore::crossterm::event::KeyModifiers;

#[cfg(feature = "terminal-graphics")]
mod native;

#[derive(Default)]
pub(super) struct Picker {
    #[cfg(feature = "terminal-graphics")]
    native: native::Native,
    output: PathBuf,
    name: Option<TextInput>,
    directory: bool,
    multiple: bool,
    first: usize,
    error: Option<&'static str>,
}

impl Picker {
    pub(super) fn from_env() -> Option<Self> {
        Some(Self {
            output: crate::picker_output()?,
            name: std::env::var_os("PT_SAVE_NAME")
                .map(|s| TextInput::single().with_text(s.into_string().unwrap_or_default())),
            directory: std::env::var_os("PT_PICK_DIRECTORY").is_some(),
            multiple: std::env::var_os("PT_PICK_MULTIPLE").is_some(),
            ..Self::default()
        })
    }

    fn submit(&self, dir: &Path, mut files: Vec<PathBuf>) -> Result<(), &'static str> {
        if !dir.is_dir() {
            return Err("Folder unavailable");
        }
        if let Some(name) = &self.name {
            let name = name.text();
            if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
                return Err("Enter a valid filename");
            }
            let path = dir.join(name);
            match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) => return Err("Name already exists. Choose another."),
                Err(_) => return Err("Cannot check destination"),
            }
            files = vec![path];
        } else if self.directory {
            files = vec![dir.to_owned()];
        } else if files.is_empty() || files.iter().any(|p| !p.is_file()) {
            return Err("Select a file");
        }
        let mut result = String::new();
        for path in files {
            let text = path.to_str().ok_or("Unsupported path")?;
            if !path.is_absolute() || text.contains(['\n', '\r']) {
                return Err("Unsupported path");
            }
            result.push_str(text);
            result.push('\n');
        }
        starcore::fs::write_private(&self.output, result.as_bytes())
            .map_err(|_| "Cannot return selection")
    }
}

impl App {
    fn confirm_picker(&mut self) {
        self.refresh();
        let picker = self.picker.as_mut().unwrap();
        let mut files = vec![];
        if picker.multiple {
            files.extend(self.core.state().selection.paths().map(Path::to_owned));
        }
        if files.is_empty() {
            files.extend(self.view.cursor_path.clone());
        }
        match picker.submit(&self.view.active_dir, files) {
            Ok(()) => self.quit = true,
            Err(message) => picker.error = Some(message),
        }
    }

    fn picker_enter(&mut self) {
        let folder = self
            .core
            .state()
            .cursor_entry()
            .is_some_and(|e| e.kind == EntryKind::Dir || e.link_kind == Some(EntryKind::Dir));
        if folder {
            self.core.send(Command::Enter);
        }
    }

    pub(super) fn picker_key(&mut self, event: KeyEvent) {
        self.refresh();
        self.repaint = true;
        let picker = self.picker.as_mut().unwrap();
        picker.error = None;
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        match event.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Enter if ctrl => self.confirm_picker(),
            KeyCode::Enter => self.picker_enter(),
            KeyCode::Right if picker.name.is_none() => self.picker_enter(),
            KeyCode::Left
                if picker.name.is_none() || event.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.core.send(Command::Back)
            }
            KeyCode::Up => self.core.send(Command::CursorBy(-1)),
            KeyCode::Down => self.core.send(Command::CursorBy(1)),
            KeyCode::Char(' ') if picker.multiple => self.core.send(Command::ToggleMark),
            KeyCode::Backspace if picker.name.is_none() => self.core.send(Command::Back),
            _ => {
                if let Some(name) = &mut picker.name {
                    if ctrl && event.code == KeyCode::Char('u') {
                        name.clear();
                    } else {
                        name.handle(event);
                    }
                }
            }
        }
    }

    pub(super) fn picker_paste(&mut self, text: &str) -> bool {
        let Some(picker) = &mut self.picker else {
            return false;
        };
        if let Some(name) = &mut picker.name {
            picker.error = None;
            name.paste(text);
            self.repaint = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::fake;

    fn fixture(name: Option<&str>) -> (App, fake::Fake) {
        let cfg = Config::default();
        let (core, fake) = fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.picker = Some(Picker {
            output: fake.home().join("selection"),
            name: name.map(|s| TextInput::single().with_text(s)),
            ..Picker::default()
        });
        app.layout.preview_open = false;
        fake.pump();
        (app, fake)
    }

    #[test]
    fn navigation_and_mode_keys_do_not_confirm_or_change_views() {
        let (mut app, fake) = fixture(None);
        for code in [KeyCode::Char('c'), KeyCode::Char('v'), KeyCode::Enter] {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
            fake.pump();
            app.tick();
            assert!(!app.layout.preview_open && !app.core.state().commander);
            assert!(!app.quit);
        }
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.quit);
        assert!(!fake.home().join("selection").exists());
    }

    #[test]
    fn save_rejects_existing_and_invalid_names_without_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("selection");
        std::fs::write(dir.path().join("taken"), "original").unwrap();
        for name in [
            "",
            ".",
            "..",
            "/tmp/file",
            "../escape",
            "two\nlines",
            "taken",
        ] {
            let picker = Picker {
                output: output.clone(),
                name: Some(TextInput::single().with_text(name)),
                ..Picker::default()
            };
            assert!(picker.submit(dir.path(), vec![]).is_err());
            assert!(!output.exists());
        }
    }

    proptest::proptest! {
        #[test]
        fn save_returns_only_one_child_of_the_current_folder(name in ".{0,64}") {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("selection");
            let picker = Picker { output:output.clone(),name:Some(TextInput::single().with_text(&name)),..Picker::default() };
            if picker.submit(dir.path(),vec![]).is_ok() {
                let result = std::fs::read_to_string(output).unwrap();
                proptest::prop_assert_eq!(result.lines().count(), 1);
                let path = Path::new(result.strip_suffix('\n').unwrap());
                proptest::prop_assert_eq!(path.parent(), Some(dir.path()));
                proptest::prop_assert_eq!(path.file_name().unwrap(), std::ffi::OsStr::new(&name));
            }
        }
    }

    #[cfg(feature = "native-window")]
    #[test]
    fn folder_click_keeps_the_row_still_and_only_a_double_click_enters() {
        use starcore::native_surface::Cursor;
        use starcore::terminal_graphics::{
            protocol::{Input, Viewport},
            session::Controller,
        };
        let (mut app, fake) = fixture(None);
        app.picker.as_mut().unwrap().directory = true;
        app.enable_graphical();
        let view = Viewport {
            width: 640,
            height: 274,
            columns: 64,
            rows: 14,
            ..Viewport::default()
        };
        Controller::scene(&mut app, view);
        assert_eq!(app.picker_cursor([30, 110]), Some(Cursor::Pointer));
        assert_eq!(app.picker_cursor([590, 25]), Some(Cursor::Pointer));
        assert_eq!(app.picker_cursor([3, 60]), None);
        let row = app.view.rows.position("projects").unwrap();
        let pixel = [80, 110 + 30 * row as u32];
        let click = |app: &mut App| {
            app.picker_pointer("down", 0, [0, 0], Some(pixel));
            app.picker_pointer("up", 0, [0, 0], Some(pixel));
        };
        click(&mut app);
        Controller::scene(&mut app, view);
        assert_eq!(
            app.view.cursor_path.as_deref(),
            Some(fake.home().join("projects").as_path())
        );
        assert_eq!(app.picker.as_ref().unwrap().first, 0);
        assert_eq!(app.view.active_dir, fake.home());
        Controller::input(&mut app, Input::CancelPointer);
        click(&mut app);
        Controller::scene(&mut app, view);
        assert_eq!(app.view.active_dir, fake.home());
        click(&mut app);
        fake.pump();
        app.tick();
        Controller::scene(&mut app, view);
        assert_eq!(app.view.active_dir, fake.home().join("projects"));
        assert!(!app.quit && !fake.home().join("selection").exists());
        app.confirm_picker();
        assert_eq!(
            std::fs::read_to_string(fake.home().join("selection")).unwrap(),
            format!("{}/projects\n", fake.home().display())
        );
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn native_selector_resizes_without_cell_content() {
        use starcore::terminal_graphics::{
            protocol::{Component, Viewport},
            session::Controller,
        };
        let (mut app, _fake) = fixture(Some("Example document.pdf"));
        app.enable_graphical();
        for (width, height) in [(180, 100), (300, 214), (640, 420), (960, 600), (3840, 2160)] {
            let viewport = Viewport {
                width,
                height,
                ..Viewport::default()
            };
            let scene = Controller::scene(&mut app, viewport);
            let Component::Surface { surface, .. } = &scene.components[0] else {
                panic!("missing surface")
            };
            surface.validate().unwrap();
            assert!(scene.spans.is_empty());
            if width == 960 {
                let image =
                    starcore::terminal_graphics::renderer::render_reference(&scene).unwrap();
                assert_eq!(image.dimensions(), (width, height));
                if let Some(path) = std::env::var_os("STARFOLD_SELECTOR_CAPTURE") {
                    image.save(path).unwrap();
                }
            }
        }
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn graphical_save_button_returns_the_edited_destination() {
        use starcore::terminal_graphics::{
            protocol::{Input, Viewport},
            session::Controller,
        };
        let (mut app, fake) = fixture(Some("download.pdf"));
        app.enable_graphical();
        let viewport = Viewport {
            columns: 60,
            rows: 21,
            ..Viewport::default()
        };
        let scene = Controller::scene(&mut app, viewport);
        assert!(scene.spans.is_empty());
        let starcore::terminal_graphics::protocol::Component::Surface { surface, .. } =
            &scene.components[0]
        else {
            panic!("missing native chooser")
        };
        surface.validate().unwrap();
        let text = format!("{:?}", surface.nodes);
        assert!(
            text.contains("Save") && text.contains("Cancel") && text.contains("download.pdf"),
            "{text}"
        );
        assert!(!text.contains("PREVIEW") && !text.contains("Commander"));
        Controller::input(
            &mut app,
            Input::Key {
                code: "char:u".into(),
                modifiers: KeyModifiers::CONTROL.bits(),
            },
        );
        Controller::input(
            &mut app,
            Input::Paste {
                text: "new file.pdf".into(),
            },
        );
        Controller::scene(&mut app, viewport);
        Controller::input(
            &mut app,
            Input::Pointer {
                action: "down".into(),
                button: 0,
                x: 55,
                y: 20,
                pixel: Some([1138, 774]),
                modifiers: 0,
            },
        );
        assert!(app.quit);
        assert_eq!(
            std::fs::read_to_string(fake.home().join("selection")).unwrap(),
            format!("{}/new file.pdf\n", fake.home().display())
        );
        assert!(!fake.home().join("new file.pdf").exists());
    }
}
