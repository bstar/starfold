//! Portal sessions have no workspace controls. Navigation never implies consent.
use super::*;
use starcore::crossterm::event::KeyModifiers;

#[derive(Default)]
pub(super) struct Picker {
    output: PathBuf,
    name: Option<TextInput>,
    directory: bool,
    multiple: bool,
    area: Rect,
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

    fn buttons(&self) -> [Rect; 2] {
        let w = 10.min(self.area.width / 2);
        let y = self.area.bottom().saturating_sub(1);
        [2, 1].map(|i| Rect::new(self.area.right() - i * w, y, w, 1))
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

    pub(super) fn picker_mouse(&mut self, event: MouseEvent) {
        let picker = self.picker.as_mut().unwrap();
        let point = (event.column, event.row).into();
        if picker.area.width < 20 || picker.area.height < 4 || !picker.area.contains(point) {
            return;
        }
        self.repaint = true;
        match event.kind {
            MouseEventKind::ScrollDown => self.core.send(Command::CursorBy(3)),
            MouseEventKind::ScrollUp => self.core.send(Command::CursorBy(-3)),
            MouseEventKind::Down(MouseButton::Left) => {
                picker.error = None;
                let [cancel, confirm] = picker.buttons();
                if cancel.contains(point) {
                    self.quit = true;
                } else if confirm.contains(point) {
                    self.confirm_picker();
                } else if event.row == picker.area.y && event.column < picker.area.x + 6 {
                    self.core.send(Command::Back);
                } else if event.row > picker.area.y && event.row + 3 < picker.area.bottom() {
                    let index = picker.first + usize::from(event.row - picker.area.y - 1);
                    if index < self.view.rows.len() {
                        self.core.send(Command::CursorTo(index));
                        self.picker_enter();
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_picker(&mut self, area: Rect, buf: &mut Buffer) {
        self.refresh();
        self.resize_row_windows(usize::from(area.height));
        let picker = self.picker.as_mut().unwrap();
        picker.area = area;
        if area.height < 4 || area.width < 20 {
            return;
        }
        let base = Style::default()
            .bg(panels::rgb(self.theme.bg))
            .fg(panels::rgb(self.theme.fg));
        let button = base
            .bg(panels::rgb(self.theme.accent))
            .fg(panels::rgb(self.theme.bg));
        buf.set_style(area, base);
        let width = usize::from(area.width);
        buf.set_string(area.x, area.y, "  Up  ", button);
        buf.set_stringn(
            area.x + 6,
            area.y,
            format!(" {}", self.view.active_dir.display()),
            width - 6,
            base,
        );
        let count = usize::from(area.height - 4);
        picker.first = self
            .view
            .cursor
            .saturating_sub(count / 2)
            .min(self.view.rows.len().saturating_sub(count));
        let rows = self.view.rows.window();
        for (offset, row) in rows
            .cached
            .iter()
            .skip(picker.first.saturating_sub(rows.first))
            .take(count)
            .enumerate()
        {
            let y = area.y + 1 + offset as u16;
            let style = if picker.first + offset == self.view.cursor {
                button
            } else {
                base
            };
            let mark = if matches!(row.mark, panels::stack::Mark::Marked) {
                "*"
            } else {
                " "
            };
            buf.set_stringn(
                area.x,
                y,
                format!("{mark} {} {}", row.icon(), row.name),
                width,
                style,
            );
        }
        let prompt = match &mut picker.name {
            Some(name) => {
                let field = Rect::new(area.x + 9, area.bottom() - 3, area.width - 9, 1);
                if let Some(pos) = name.render(field, buf, base) {
                    buf[pos].set_style(button);
                }
                "Save as: ".into()
            }
            None if picker.directory => "Select current folder".into(),
            None if picker.multiple => format!("Space to mark files  {}", self.view.marked),
            None => "Select a file".into(),
        };
        buf.set_stringn(area.x, area.bottom() - 3, prompt, width, base);
        let message =
            picker
                .error
                .or(self.view.error.as_deref())
                .unwrap_or(if picker.name.is_some() {
                    "Ctrl+U clears name · Ctrl+Enter saves"
                } else {
                    "Enter opens folder · Ctrl+Enter confirms"
                });
        buf.set_stringn(area.x, area.bottom() - 2, message, width, base);
        let [cancel, confirm] = picker.buttons();
        let label = if picker.name.is_some() {
            "   Save   "
        } else if picker.directory {
            "  Select  "
        } else {
            "   Open   "
        };
        buf.set_string(cancel.x, cancel.y, "[ Cancel ]", base);
        buf.set_string(confirm.x, confirm.y, label, button);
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
        let text = scene
            .spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>();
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
                pixel: None,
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
