# STAR/FOLD

[![ci](https://github.com/bstar/starfold/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/bstar/starfold/actions/workflows/ci.yml)
[![nix](https://github.com/bstar/starfold/actions/workflows/nix.yml/badge.svg?branch=main)](https://github.com/bstar/starfold/actions/workflows/nix.yml)
[![arch](https://github.com/bstar/starfold/actions/workflows/arch.yml/badge.svg?branch=main)](https://github.com/bstar/starfold/actions/workflows/arch.yml)
[![license](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A native Rust desktop file manager in the STAR family. The directories you drill through
stack up behind you, the files you mark stay marked wherever you go, and
file operations start immediately with progress and cancellation controls.

![STAR/FOLD showing two directory panes, an image preview, and the operations queue](docs/screenshot.png)

[Status](docs/status.md) says how much of that is built today, area by area.

Unfold your filesystem.

## Get it

Linux releases use Nix, AppImage and native Arch packages. Apple Silicon macOS builds are available
on the [releases page](https://github.com/bstar/starfold/releases/latest).

```sh
nix run github:bstar/starfold        # Nix, on Linux or Apple Silicon macOS
```

[Installing](docs/installing.md) covers every route, including building from
source. There are no system libraries to install first.
On Omarchy, [STAR/FOLD on Omarchy](docs/omarchy.md) covers the launcher, a
file manager key and themes.

## Release updates

Standalone macOS releases and Linux AppImages support background release checks,
verified downloads, and installation on the next launch. Use `starfold update
status` to inspect support and `starfold update disable` to turn it off. Source
checkouts and package-managed installations use their existing update methods.
See [release updates](docs/updates.md), including the graphical experiment's
separate release requirements.

## Try it

```sh
starfold ~/projects
```

Opens the window there: `l` or `enter` drills into a directory, `h` backs out
one level, `space` marks the entry under the cursor, `y` (or `yy`) yanks the
marked entries or highlighted entry, and `p` starts a copy wherever you land.
OPERATIONS tracks the work; `ctrl+shift+x` stops active work and pauses the queue,
and `enter` or `X` resumes it.

```sh
starfold list .
starfold list . --json --hidden
```

Prints the current directory and exits, with no window involved — the same
reader the column itself uses. [On the command line](docs/cli.md) has the
rest of it.

`--json` emits schema 1 with the canonical `directory`, `entries`, and a
`truncated` flag. Entries expose their path, display name, directory/link kind,
size, modification time, and whether they can be selected. Non-UTF-8 paths have
a null path and are unselectable; links are listed without following targets.
STAR/VAULT uses this interface for its backup-aware file selector.

## What it does

- **The fold stack.** Entering a directory pushes a level onto a column; every
  level you have drilled through is still there, folded to one line, and
  `alt+up` / `alt+down` jump between them without losing anything below.
- **Persistent marks.** `space` marks a file wherever you are; the marks
  follow you to a different directory. `y` saves the marked paths for `p` to
  copy, and `m` queues a move to the current directory.
- **An operations queue.** Copies, moves, deletes, renames, compression and extraction
  start automatically in queue order, with progress, copy speed, estimated completion
  and cancellation. Deletes ask for confirmation and use Trash where available;
  permanent deletion is identified before proceeding.
- **Recovery.** Open the file actions menu's Recovery submenu to browse Trash
  or undo a move/rename; `ctrl+z` opens Undo directly. Restore collisions offer
  an editable numbered name, and undo refuses changed items. See
  [recovery](docs/recovery-validation.md) for platform behavior and limits.
- **Drag and drop.** Drag files between panes to choose a copy or move.
- **Intelligent previews.** Music/video previews, Hayro-rendered PDF pages with
  zoom and text mode, archive contents, images, text and directory summaries.
  Other binary files show useful metadata. Unicode file-type icons appear in
  Fold, Commander and previews; no special font is required.
  Open an audio track to play it here using a separately installed,
  embedding-compatible STAR/AMP; without it, the existing opener still works.
  The graphical Nix package includes the AMP helper.
- **File actions menu.** Press `c` with the Stack focused, click `actions` in its heading, Ctrl+click a
  file, or press Menu / Shift+F10 for creation, editing, compression, extraction
  and other file actions. “Copy current path” puts the open directory on the system clipboard.
  Edit runs the terminal editor in Preview. Physical right-click is enabled by default
  and can be disabled in configuration.
  Archive jobs appear in OPERATIONS.
  Archives open as navigable folders through the built-in archive extension,
  with selective extraction, member previews/editing, nested ZIP staging and compression options.
  Content detection handles renamed archives. Save As can convert read-only formats to ZIP;
  see the [tested format matrix](docs/archive-formats.md).
  See [previews and archives](docs/previews-and-archives.md).
- **Recursive filename and content search.** Press F3 or Ctrl+F to search below
  the active directory; Tab in the prompt switches modes. Content results show
  a matching line and label skipped binary or oversized files. `/` still filters
  only the current directory. Results support
  preview, marks and file actions. Escape cancels a scan or closes results;
  closing restores the original directory and cursor.
- **Balance and Studio.** Press `Shift+V` in cells mode or Playtronics to
  switch presets. Preview stays below the file list and spans both Commander
  panes, including after resizing. Drag its top divider to adjust the height.
  Each tab keeps its preference.
- **Commander view and Places.** Press `v` for two independently browsable
  panes. `b` opens searchable bookmarks, mounted devices, network locations,
  Home and Root; selected drives show capacity and identifying details.
  `B` bookmarks the current directory.
- **Workspace tabs.** Each tab keeps its own Fold and Commander session,
  pane locations, sorting, filtering and marks. Tabs can be renamed,
  duplicated, reordered and reopened after closing.
- **Sixteen themes.** The same chrome and theme engine as the rest of the STAR
  family, so a theme set in one looks the same in another. The mouse works
  everywhere the keyboard does.
- **Linux and macOS.** x86_64 and aarch64 on Linux, Apple Silicon on macOS.

## Desktop and SSH

Run `starfold` to open a dedicated desktop window. On Linux the window uses
Wayland or X11. A missing display produces an error. Use `starfold list` for
scripts that only need a directory listing.

For a graphical SSH session, run STAR/PORT on your desktop with STAR/FOLD
installed on the remote machine.

```sh
starport fold --standalone --ssh your-host
```

See [Desktop and SSH](docs/terminal-graphics.md) for launch options and the
file chooser integration.

## What it does not do yet

Recovery from Trash, bulk rename and shell picker output are on the
[file manager roadmap](docs/file-manager-roadmap.md). Commander uses two
independent directory panes alongside the Fold stack; Places can unmount a
selected local drive, while mounting, physical ejection and network login
remain jobs for the operating system.

## Read more

The [documentation](docs/README.md) has a page for each of those. The ones
most people want first:

- [The stack](docs/the-stack.md)
- [Keys and mouse](docs/keys-and-mouse.md)
- [Drag and drop](docs/drag-and-drop.md)
- [Configuration](docs/configuration.md)
- [If something is wrong](docs/troubleshooting.md)

[CONTRIBUTING.md](CONTRIBUTING.md) is for building and changing it,
[CHANGELOG.md](CHANGELOG.md) for what each release holds, and
[SECURITY.md](SECURITY.md) for reporting a vulnerability.

## License

MIT. See [LICENSE](LICENSE).
