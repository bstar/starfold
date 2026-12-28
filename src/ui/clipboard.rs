//! Local desktop file clipboard. Text travels to the drawing frontend.

fn desktop_unavailable(env: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
    set("SSH_CONNECTION")
        || set("SSH_TTY")
        || (cfg!(target_os = "linux") && !set("DISPLAY") && !set("WAYLAND_DISPLAY"))
}

/// The desktop clipboard this process owns. On X11 a selection lasts only as
/// long as its owner: dropping the clipboard after each copy would hand the
/// files to a clipboard manager if one runs, and otherwise lose them before a
/// paste could ask. Keeping one open serves pastes while STAR/FOLD runs.
#[cfg(not(test))]
static DESKTOP: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);

// Files the tests "copied", in place of the developer's real clipboard.
#[cfg(test)]
thread_local! {
    pub static COPIED_FILES: std::cell::RefCell<Vec<Vec<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Put files on the desktop clipboard as a file manager does, so a desktop or
/// another file manager can paste them (`text/uri-list`). Only local paths
/// mean anything there. Remote paths refer to files on another machine.
pub fn copy_files(paths: &[std::path::PathBuf]) -> Result<&'static str, String> {
    if paths.is_empty() {
        return Err("nothing to copy".into());
    }
    #[cfg(test)]
    {
        COPIED_FILES.with(|copied| copied.borrow_mut().push(paths.to_vec()));
        Ok("copied to clipboard")
    }
    #[cfg(not(test))]
    {
        if desktop_unavailable(|name| std::env::var(name).ok()) {
            return Err("no desktop clipboard on this machine".into());
        }
        let mut desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
        if desktop.is_none() {
            *desktop = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let result = desktop
            .as_mut()
            .expect("opened above")
            .set()
            .file_list(paths)
            .map_err(|e| e.to_string());
        if result.is_err() {
            // A display that went away; open afresh next time.
            *desktop = None;
        }
        result?;
        tracing::info!(files = paths.len(), "copied files to desktop clipboard");
        Ok("copied to clipboard")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_does_not_export_remote_paths_to_a_forwarded_display() {
        let env = |name: &str| match name {
            "SSH_CONNECTION" => Some("client 1234 server 22".into()),
            "DISPLAY" => Some("localhost:10".into()),
            _ => None,
        };
        assert!(desktop_unavailable(env));
    }
}
