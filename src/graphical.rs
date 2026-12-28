//! Desktop launch and persistent graphical controllers for STAR/PORT.
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use clap::Parser;
use starcore::terminal_graphics::session;

#[derive(Parser)]
#[command(
    name = "starfold",
    version,
    about = "STAR/FOLD — native desktop file manager"
)]
struct Options {
    #[arg(short, long)]
    verbose: bool,
    /// Optional workspace name. A running workspace cannot be opened twice.
    #[arg(long)]
    session: Option<String>,
    #[arg(long)]
    sessions: bool,
    /// Report local transport, geometry and input capabilities without attaching.
    #[arg(long)]
    capabilities: bool,
    /// Open a movie directly in desktop full screen, in the local window.
    #[arg(long)]
    play: Option<String>,
    directory: Option<PathBuf>,
}
impl Options {
    fn session_name(&self) -> Result<String> {
        if let Some(name) = &self.session {
            return Ok(name.clone());
        }
        // Generated at the launch site, including when the controller is remote.
        // No local/SSH window can attach to another launch's live workspace.
        // Some clocks (macOS) are too coarse to separate two launches in one
        // process, so the stamp is kept strictly increasing.
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as u64;
        let stamp = LAST
            .fetch_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |last| Some(now.max(last + 1)),
            )
            .map_or(now, |last| now.max(last + 1));
        Ok(format!("window-{:x}-{stamp:x}", std::process::id()))
    }
}
#[derive(Parser)]
struct Relay {
    #[arg(long)]
    graphical_relay: Option<String>,
    #[arg(long)]
    graphical_server: Option<String>,
    #[arg(long)]
    directory: Option<PathBuf>,
    #[arg(long)]
    attach_only: bool,
    #[arg(long)]
    graphical_sessions: bool,
}

pub fn handles_args() -> bool {
    let first = std::env::args().nth(1).unwrap_or_default();
    first == "graphical"
        || first.starts_with("--graphical-")
        || matches!(
            first.as_str(),
            "--session"
                | "--sessions"
                | "--capabilities"
                | "--play"
                | "--help"
                | "-h"
                | "--version"
                | "-V"
        )
}
fn root() -> Result<PathBuf> {
    // HOME is resolved by the host, so local and SSH sessions remain independent.
    Ok(crate::PATHS.base_dir()?.join("graphical"))
}
fn ensure(name: &str, dir: Option<PathBuf>, attach_only: bool) -> Result<PathBuf> {
    let root = root()?;
    session::private_root(&root)?;
    let socket = session::socket_path(&root, name)?;
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        if attach_only {
            return Ok(socket);
        }
        bail!("Workspace '{name}' is already running. Launch without --session for an independent window.");
    }
    if attach_only {
        bail!("Session '{name}' is no longer running. Start a new session explicitly.");
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(format!("{name}.log")))?;
    // A persistent AppImage host needs its own runtime/mount. Launching the
    // current payload would leave its helpers/workers under the client's
    // disposable APPDIR after that client exits.
    let appimage = if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE")
    } else {
        None
    };
    let mut command = Command::new(
        appimage
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or(std::env::current_exe()?),
    );
    if appimage.is_some() {
        command.env_remove("APPIMAGE").env_remove("APPDIR");
    }
    command.args(["--graphical-server", name]);
    if let Some(dir) = dir {
        command.arg("--directory").arg(dir);
    }
    use std::os::unix::process::CommandExt;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            return Ok(socket);
        }
        if let Some(status) = child.try_wait()? {
            bail!(
                "Graphical session failed to start ({status}); see {}",
                root.join(format!("{name}.log")).display()
            );
        }
        if Instant::now() >= deadline {
            bail!("Timed out waiting for graphical session");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
pub fn main() -> Result<()> {
    if !std::env::args()
        .nth(1)
        .unwrap_or_default()
        .starts_with("--graphical-")
    {
        let skip = if std::env::args().nth(1).as_deref() == Some("graphical") {
            2
        } else {
            1
        };
        let args = std::iter::once("starfold".to_string()).chain(std::env::args().skip(skip));
        let options = Options::parse_from(args);
        if options.sessions {
            for name in session::list(&root()?)? {
                println!("{name}");
            }
            return Ok(());
        }
        #[cfg(not(feature = "native-window"))]
        bail!("This build only serves graphical sessions for STAR/PORT");
        #[cfg(feature = "native-window")]
        {
            if options.capabilities {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&crate::desktop::capabilities())?
                );
                return Ok(());
            }
            #[cfg(target_os = "linux")]
            if std::env::var_os("WAYLAND_DISPLAY").is_none()
                && std::env::var_os("DISPLAY").is_none()
            {
                bail!("STAR/FOLD needs a desktop display. For SSH use starport fold --standalone --ssh HOST");
            }
            let name = options.session_name()?;
            let play = options
                .play
                .map(|path| std::path::absolute(path).map(|p| p.to_string_lossy().into_owned()))
                .transpose()?;
            crate::PATHS.init_private_dirs();
            let _log = starcore::logging::init(&crate::PATHS, options.verbose)?;
            let app = controller(&name, options.directory)?;
            return crate::desktop::run(app, play);
        }
    }
    let options = Relay::parse();
    if options.graphical_sessions {
        for name in session::list(&root()?)? {
            println!("{name}");
        }
        return Ok(());
    }
    if let Some(name) = options.graphical_relay {
        let socket = ensure(&name, options.directory, options.attach_only)?;
        return session::relay(&socket);
    }
    let name = options
        .graphical_server
        .context("Missing graphical session name")?;
    let root = root()?;
    session::private_root(&root)?;
    session::socket_path(&root, &name)?;
    crate::PATHS.init_private_dirs();
    let _log = starcore::logging::init(&crate::PATHS, true)?;
    let mut app = controller(&name, options.directory)?;
    if disposable(&name) {
        app.end_when_unattached(UNATTACHED_GRACE);
    }
    session::serve_exclusive(&root, &name, app)
}

fn controller(name: &str, directory: Option<PathBuf>) -> Result<crate::ui::app::App> {
    let root = root()?;
    session::private_root(&root)?;
    session::socket_path(&root, name)?;
    let saved = root.join(format!("{name}.toml"));
    if crate::picker_output().is_none() && !saved.exists() {
        // Restore a snapshot, never the live controller or its writable state.
        // This also migrates the former local/default workspaces without losing
        // pane dimensions or a remembered movie position.
        if let Some(previous) = latest_workspace(&root, crate::PATHS.session_file()?)? {
            std::fs::copy(previous, &saved)?;
        }
    }
    let (core, cfg, path, saved) = crate::window_parts(directory, Some(saved))?;
    let mut app = crate::ui::app::App::new(
        core,
        cfg,
        path,
        Some(saved),
        starcore::graphics::Graphics::disabled(),
    );
    app.enable_graphical();
    Ok(app)
}

/// How long an unnamed session survives its window: longer than the client's
/// five-second reconnect, so a dropped link can still come back to it.
const UNATTACHED_GRACE: Duration = Duration::from_secs(30);

/// Whether a session belongs to one launch only. Named `--session` workspaces
/// are meant to be reattached and so outlive their windows.
fn disposable(name: &str) -> bool {
    name.starts_with("window-")
}

fn latest_workspace(root: &std::path::Path, normal: PathBuf) -> Result<Option<PathBuf>> {
    let mut paths = vec![normal];
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "toml")
        {
            paths.push(path);
        }
    }
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return None;
            }
            Some((metadata.modified().ok()?, path))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_ordinary_launch_has_an_independent_session() {
        {
            let options = Options::parse_from(["starfold"]);
            let first = options.session_name().unwrap();
            let second = options.session_name().unwrap();
            assert_ne!(first, second);
            assert!(first.starts_with("window-"));
            assert!(disposable(&first), "a launch's own session ends with it");
            session::socket_path(std::path::Path::new("/tmp/test"), &first).unwrap();
        }
        assert!(Options::try_parse_from(["starfold", "--attach"]).is_err());
        let named = Options::parse_from(["starfold", "--session", "work"]);
        assert_eq!(named.session_name().unwrap(), "work");
        assert!(
            !disposable("work"),
            "a named workspace waits to be reattached"
        );
    }

    #[test]
    fn workspace_restore_copies_state_without_sharing_writes() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("local.toml");
        std::fs::write(&original, "last_dir = '/saved'\n").unwrap();
        let previous = latest_workspace(root.path(), root.path().join("missing"))
            .unwrap()
            .unwrap();
        assert_eq!(previous, original);
        let fresh = root.path().join("window-new.toml");
        std::fs::copy(previous, &fresh).unwrap();
        std::fs::write(&fresh, "last_dir = '/independent'\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(original).unwrap(),
            "last_dir = '/saved'\n"
        );
    }
}
