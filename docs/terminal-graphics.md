# Desktop and SSH

STAR/FOLD opens a desktop window with Rust, eframe, wgpu and STAR/CORE.
The local window runs the file manager controller in process. The graphical
relay serves STAR/PORT clients and works without a display on the host.

## Local windows

```sh
starfold ~/Pictures
starfold --session work ~/projects
starfold --play ./movie.mp4
starfold --capabilities
```

Ordinary launches create independent workspaces. A named workspace uses its own
saved state. The window handles keyboard, paste and pointer input directly.
F8 and Shift+F8 change themes. The former cell presentation, F9 switch, Kitty
bridge and terminal fallback have been retired. Old presentation settings
are ignored. Use `starfold list DIR --json` to read a listing without a display.

## Remote windows

Install STAR/FOLD on the remote host and use STAR/PORT locally. The host
must be reachable with a working SSH login and `starfold` on its PATH.

```sh
starport fold --standalone --ssh your-host
starport fold --standalone --ssh your-host --session work
starport fold --standalone --ssh your-host --session work --attach-only
```

STAR/PORT starts the host relay and displays the resulting graphical scenes.
`starfold --sessions` on the host lists live graphical sessions.
A build with `--no-default-features --features terminal-graphics` includes the
graphical server without the local window. The feature name is retained for
compatibility with existing packagers.

## Portal file chooser

The Playtronics file chooser passes the destination through `PT_PICKER_OUTPUT`.
Save requests set `PT_SAVE_NAME`. Folder and multiple-file requests use
`PT_PICK_DIRECTORY` and `PT_PICK_MULTIPLE`. The chooser renders its own native
controls and never restores a workspace, Preview or Commander. Click a row
once to highlight it. Double-click a folder to enter it, or press Enter or
Right. The folder picker returns the current directory
when you click Select or press Ctrl+Enter. For saves, edit the filename and
click Save or press Ctrl+Enter. Existing files require a different name.
Cancel or Escape closes the window without returning a path.

## Historical terminal implementation

The following notes describe the former terminal experiments and their
verification. Their commands and compatibility claims apply to older builds.

<details><summary>Archived terminal implementation notes</summary>

# Native graphical STAR/FOLD inside Kitty

This presentation uses the established STAR/FOLD controller with STAR/CORE's native
Rust renderer. There is no Electron, Chromium, webview, HTML, CSS or JavaScript
rendering. The earlier separate GPUI desktop experiment remains on
`experiment/graphical-presentation`; this mode draws inside the existing terminal.

## Run

```sh
nix build .#graphical
./result/bin/starfold-graphical ~/Pictures
starfold-graphical --session work ~/projects
starfold-graphical --sessions
starfold-graphical --attach --session work
starfold-graphical --capabilities
```

For a local release build:

```sh
nix develop -c cargo build --release --features terminal-graphics
target/release/starfold graphical ~/Pictures
```

No separate graphical runtime or display server is required by the renderer.
Kitty supplies the final image display. Normal `starfold` chooses graphical presentation in supported Kitty terminals
and cells elsewhere. F9 switches live; `--cells` and `--graphical` override the
saved preference for one launch. F8 / Shift+F8 change themes, with Alt+T aliases. The graphical layout defaults to 100% of the terminal’s
measured size. Increase it explicitly if desired:

```sh
STAR_GRAPHICS_SCALE=150 starfold-graphical
```

Accepted scale values are 100–200. Labels and chrome use the terminal’s font
and size when Kitty can report them; file labels are clipped to one line.
The same theme colors, hit targets, stack/Commander layout and 60×21 floor apply.
STAR/CORE resolves Kitty’s reported font locally, including for SSH attachments.
Override it with `STAR_GRAPHICS_FONT="JetBrainsMono Nerd Font"`; optionally use
`STAR_GRAPHICS_FONT_SIZE=16` for a pixel size override. If the terminal font
cannot be found, an installed monospace font or bundled Liberation Mono is used.
Swash rasterization can differ slightly from Kitty’s antialiasing and hinting.
The graphical presentation uses STAR/CORE's shared AMP pane frames, title strips
and buttons, with independent file panes and a compact tab rail. Embedded
STAR/AMP keeps its own player artwork and controls. Its native canvas is placed
at its original physical size rather than stretched through the preview pane;
helpers advertising `native_pixels_v1` receive the exact allocation and precise
surface-local pointer coordinates. Older helpers retain whole-cell sizing.

Preview occupies the full browser width below the file list in both graphical
and cell presentations, including in a narrow dock. Commander shares one
Preview below its independent file panes. Resizing, expanding Preview and
switching presets keep that arrangement. Drag the top divider to adjust
Preview height. Operations appears below Preview and keeps its transfer
estimates and queue.

The [earlier rack study](graphical/treatments/README.md) and its
[Classic](graphical/treatments/native-classic.png),
[Mocha](graphical/treatments/native-mocha.png) and
[Latte](graphical/treatments/native-latte.png) captures document the previous
presentation. Native painting and pointer input now use CORE's same placement
edges, including panel padding and resized rows.

Reconnect after changing the terminal font family. Installed fonts supply Unicode
fallback.
BMP image previews are enabled in both terminal modes.
In graphical image previews, click **Scale** in the inspection toolbar (the Preview
header in compact windows) or press `z`
with Preview focused to cycle **1x**, **pixels**, and **smooth**. Pixels enlarges
at whole-number factors with nearest-neighbor sampling; 1x never enlarges.
Oversized images fit within the preview; large sources still use bounded
thumbnails. The selected mode is saved in `preview.image_scale`.
Use **− / +** beside the scale control to zoom, or press `-` / `+` with Preview
focused. `Ctrl` + mouse wheel zooms over the image. Click the percentage or press
`0` to reset. Percentages are relative to the selected scale mode; pixel mode
rounds enlargement to whole pixel blocks. Images stay clipped inside Preview.

Drag the top border of Preview up or down to resize it. The mouse changes to a
vertical resize cursor over the divider. Focusing Preview does not change its
height; the chosen size belongs to the current tab for the running session.
The handle is unavailable while a modal is open and cannot start a file drag.
Directory previews use compact rows with continuous branch lines. The footer
uses the ASCII footer’s state and priority: `? help`, recent notifications,
then operation progress (including rate and ETA), then contextual hints when idle.
Marked totals, location, and graphics status remain on the right. Hints use
compact inline text rather than graphical keycap buttons.

## Animated image previews

Animated GIFs play automatically in Preview, retaining transparency, frame
intervals and loop counts. Image zoom and the pixel/smooth sampling toggle work
on every frame. The native frontend receives a lossless APNG asset once and
plays it locally; animation frames are not repeatedly transferred over SSH.
The ordinary cell view advances composited frames through its image backend.
Older graphical frontends receive individual frames until they support negotiated
local animation playback.

Decoding runs off the UI thread, with cancellation, a deadline, a 64 MB lossless compressed frame
budget and a 4,096-frame cap. Extremely large animations fall back to a still
preview; sequences exceeding the frame budget play a bounded portion and log
that truncation. Native transport thumbnails never enlarge small pixel art.

## SSH

Every launch creates an independent session, locally and over SSH. Windows do
not mirror, share selection or playback, or replace one another. A new window
restores a saved workspace snapshot into its own state file, including pane
sizes and movie position.

`--session work` selects a named workspace and reports an error if it is already
running. `--attach --session work` explicitly resumes a disconnected controller;
it cannot take over a window that is still open. `--sessions` lists running
controllers. Ordinary launches require no session name.

```sh
nix build .#graphical-host
starfold-graphical --ssh HOST --session work /remote/path
starfold-graphical --ssh HOST --remote-executable /path/to/starfold --session work
starfold-graphical --ssh HOST --attach --session work
```

The local machine runs the Rust raster renderer. The remote executable runs the
persistent application controller and filesystem workers. Both are native Rust.
SSH authentication finishes before terminal raw mode. A renderer/frontend failure
leaves remote operations and persistent session state available for reattachment.
The remote executable must include the `terminal-graphics` feature.

### Build the macOS frontend

Check out `experiment/terminal-graphics` and build the native frontend on the
Mac running Kitty:

```sh
git switch experiment/terminal-graphics
git pull --ff-only
nix develop -c cargo build --locked --release --features terminal-graphics
target/release/starfold graphical --ssh HOST --remote-executable /path/to/remote/starfold
```

The remote executable must be the feature-enabled binary, rather than a wrapper
that always launches the ordinary CLI. Video audio plays through the Mac's
output device and starts at 80%; click the audio percentage or press **M** to mute. Launching a renderer on the
SSH host without the local Kitty integration sends audio to that host instead.

### Remote movie quality

Graphical frontends running on the terminal computer negotiate original-file
streaming. A frontend rendering directly inside an unbridged SSH shell uses the
bounded preview proxy, avoiding full-resolution RGBA frames over the SSH TTY.
Launching locally with `starfold --ssh HOST`, or using the registered local Kitty
frontend, retains original-file playback. With Preview focused,
press **O** or click **mode** to cycle **Auto → Original → Preview**. Auto starts
with Original and falls back to Preview if opening or decoding fails. Original
keeps the source quality and buffers instead of reducing resolution when the
connection falls behind. Preview uses the adaptive, lower-bandwidth proxy.
Older clients retain that proxy without requiring an upgrade.

Original streams seekable file ranges over SSH and decodes video and the selected
audio track on the presentation machine. It avoids server-side video/audio
re-encoding and retains the source resolution before fitting it into the window.
The playback status shows **SSH stream**, the mode, source bitrate, buffered bytes
and dropped frames. Both machines need matching feature-enabled builds.

The compressed-data cache is bounded to 64 MiB, with an 8 MiB read-ahead target
and a 4 MiB initial buffer. Seeking starts a new stream generation; stale replies
cannot enter the new decoder. This does not eliminate network or rendering
limits: sustained playback needs sufficient bandwidth and a fast local decoder.

Kitty presentation remains SDR RGBA, with HDR tone mapping where needed; original
transport does not provide native HDR output or surround-audio passthrough.
Embedded and external subtitles currently require Preview mode. Turn subtitles
off before returning to Original; automatic forced subtitles are not rendered
in Original mode.

Playback details distinguish the stream mode from the source dimensions.
`source 3840×1608` describes the file, not a 4K delivery guarantee.
`SSH stream · Preview · up to 480p · H.264/AAC` means a compressed preview;
Original mode transfers the original media bytes for decoding on the frontend.

Movie audio plays on the machine running the frontend. For Mac speakers,
launch `starfold --ssh user@host` from a **local Mac shell**, or install the
Kitty bridge below. Running that command after logging into Linux still runs
the frontend and sound on Linux. A plain SSH TTY does not relay sound to Kitty.
For movies, **a** opens the audio-track picker (choose Auto or a track; Off
mutes the stream). **m** toggles mute. The host/local **a** toggle belongs to
music preview, not movie playback.

### Launch after an ordinary SSH login

With the experimental STAR/CORE Kitty integration installed on the **client
machine**, use the normal workflow:

```sh
ssh HOST
starfold-graphical
```

The remote launcher detects the integration and starts the local native Rust
frontend inside the same Kitty window. It reuses the existing SSH TTY: no second
connection, additional login, host alias guessing or `--ssh` flag. Rendering,
font resolution and desktop drag handling stay local; the remote session owns
files, operations, navigation and previews. Copy/Move menus can release the
desktop pointer immediately, with Move cleanup deferred until remote delivery.

Install the Kitty watcher and fixed local frontend once per client machine as
described in [STAR/CORE's integration instructions](https://github.com/bstar/starcore/tree/experiment/terminal-graphics/integrations/kitty).
Open a new Kitty window after installation. The remote STAR/FOLD build must
also be current and feature-enabled. Without the integration, an ordinary SSH
launch retains the original remote frontend and its desktop drop limitation.
General Kitty remote control does not need to be enabled.

## Feature alignment

This presentation retains Fold's stacked navigation, Commander panes, independent
sorting/filtering, tabs, Places/bookmarks, previews, operations, marks, file locks,
copy conflicts, persistent errors, archive actions and authorization prompts.
Keyboard and pointer input use the existing controller. Desktop drag/drop is a
separately detected OSC 72 extension; image support alone does not supply it.
Clipboard output is local OSC 52, with tmux buffer support where needed.

Clickable file rows, text actions and native surface controls use the hand
pointer. File rows receive a faint theme-aware hover tint across their filename
and metadata columns. Hover is rendered locally, including over SSH, and does
not move selection or change marks. Selected rows retain their selection fill;
modal overlays suppress hover feedback in the panes behind them.

The native path row is a clickable breadcrumb trail (`~ / Pictures / Pixel Art`).
Each segment navigates its pane to that ancestor; the current segment is bold.
Long paths collapse on the left, with an ellipsis that opens the hidden parent.
Filter and truncated-list indicators remain on the right.
Clickable breadcrumbs, tabs, header actions, menu rows and dialog buttons advertise
hand-pointer regions to CORE. Hover feedback uses local OSC 22 output without an SSH
round trip; the preview resize cursor retains priority during divider dragging.

Native file drags capture the pressed file or marked set before selection changes.
Kitty OSC 72 coordinates are projected through the same pixel placements used
for painting. Kitty owns its gesture through the terminal drop event; ordinary
mouse release cannot queue a second operation. Both terminal and fallback drags
open the existing Copy/Move chooser. Source scrolling is held, destination edge
and wheel scrolling remain available, and self-drops are rejected. Unchanged
hover acceptance is not echoed repeatedly through the graphical relay.
Valid targets show the same highlighted pending-file row as cell mode, naming
the incoming file or marked-set count, operation and destination. Native lists
paint this hint above their rows; leaving a valid target or cancelling the drag
removes it. Desktop offers without filenames show “incoming files”.
After a successful file transfer, the receiving pane focuses the first copied
file and scrolls it into view. Conflict-renamed copies select their actual new
name; skipped or failed items do not become completion selections. Dropping
into a visible subfolder opens that folder to reveal the result.

Raster previews are decoded once, resized once per geometry and reused during
ordinary repaints. The duplicate half-block preview is omitted in pixel mode.
A completed graphical thumbnail wakes the scene immediately instead of waiting
for the idle refresh. CLI and cell-fallback previews retain their existing paths.

## Verification

```sh
nix develop -c cargo test --all
nix develop -c cargo test --features terminal-graphics
nix develop -c cargo clippy --all-targets --all-features -- -D warnings -A dead_code
```

The shared CORE tests verify native pixels, Unicode shaping/clipping, image cache
reuse, resize, password masking, invalid input, dirty-region reconstruction,
pointer input and actual Kitty screenshots. Shared headless tests need no window
system. Linux native Kitty screenshots run under Xvfb. Interactive macOS Kitty
still requires a real logged-in Mac and remains a separate verification gate.

`scripts/test-graphical-drag.py` injects real X11 mouse events into a private
Kitty, verifies OSC 72 was used, clicks Copy and Move, checks exact file bytes,
and bounds hover traffic. Run it only in an isolated Xvfb display; it requires
libX11/libXtst, JetBrainsMono Nerd Font, ImageMagick, and Tesseract to locate
file rows and menu actions in the captured window:

```sh
xvfb-run -a -s '-screen 0 1920x1080x24' python3 scripts/test-graphical-drag.py \
  --private-xvfb --binary target/release/starfold \
  --kitty /path/to/kitty --kitten /path/to/kitten --output /tmp/fold-drag-proof
```

`scripts/test-graphical-external-drag.py` adds a separate GTK3 drag source and
checks that visible Copy/Move rows select the correct action in a narrow tabbed
window. It requires PyGObject/GTK3 and ImageMagick, uses the same arguments above,
and needs a private `2400x1080x24` Xvfb screen. It checks delivered bytes and the
successful Move removes the source only after delivering its bytes. On Linux,
ordinary local URI drops end the desktop gesture before waiting for the action
menu; FOLD then owns both copying and source removal. This avoids Hyprland's
pointer grab making the menu unclickable. Kitty's temporary drag files and macOS
promises retain their terminal offer until consumption is done.
For graphical SSH on Linux, launch the client locally with
`starfold-graphical --ssh HOST`. STAR/CORE captures local URI capabilities and
releases the desktop drag without waiting for disk IO, then streams file data over SSH when
Copy/Move is chosen. Move removes local sources only after successful remote
publication; changed sources and cleanup errors remain in OPERATIONS. Both ends
need a current feature-enabled build. Ordinary SSH shells use this same local
frontend when the STAR/CORE Kitty integration above is installed. Without it,
they retain the Kitty transfer path and its Hyprland mouse limitation.

`scripts/test-graphical-ssh-drag.py` tests real Nautilus drops through a private
loopback SSH connection on Hyprland. It requires Kitty, Nautilus, OpenSSH, grim,
Hyprland's Lua dispatch API and writable `/dev/uinput`. It explicitly injects
mouse input on the desktop and uses temporary files, keys, configs and sessions.
The fixed fixture needs a `1897x1040` desktop area at the given origin. Run:

```sh
python3 scripts/test-graphical-ssh-drag.py --inject-host-mouse --origin 2574,1106 \
  --binary target/release/starfold --kitty /usr/bin/kitty --kitten /usr/bin/kitten \
  --output /tmp/fold-ssh-drag-proof --tree
```

It verifies mouse Copy/Move actions, transferred bytes, symlink preservation and
source removal after Move. Omit `--tree` for the regular-file case. This is a
loopback integration gate, not a WAN measurement.
Add `--plain-ssh --watcher /path/to/starcore/integrations/kitty/star_core.py` to
exercise an ordinary `ssh -tt` login followed by the remote graphical launch,
including terminal negotiation, local frontend startup and the existing TTY
message relay. The installed `~/.local/bin/star-core-terminal` must invoke the
tested build's `--graphical-terminal-client` entrypoint.
Popup layers align to the cell grid so cell-precision mouse events cannot select
the adjacent action when panel padding puts a popup between rows.

`scripts/test-graphical-ssh.py` exercises the real SSH relay and filesystem
operations. `scripts/measure-graphical-latency.py` uses a private fixture and Kitty
>=0.49's screenshot API to measure startup and input through observed pixels:

```sh
python3 scripts/measure-graphical-latency.py \
  --binary target/release/starfold --kitty /path/to/kitty --kitten /path/to/kitten \
  --output /tmp/fold-latency --samples 9 --navigation-only
```

Screenshot timings include remote-control/capture overhead and must not be
reported as pure rendering latency. Browser-era performance and resource numbers
do not describe the native replacement.

Sessions and controller logs live under `~/.local/starfold/graphical` (or
`STARFOLD_DIR/graphical`). Application debug logs remain in the usual log directory.
The source of the shared renderer is in STAR/CORE's `src/terminal_graphics/native.rs`.

### Native chrome and embedded player ownership

The graphical presentation uses CORE native surfaces for compact pane toolbars,
continuous storage meters, and the padded status bar. Tabs keep their close
buttons and grow with the label within a bounded width. Their 28px strip uses
an active underline. File names use 12px text. Breadcrumb text is capped at
12px using CORE's cell metrics, with explicit path separators and a bold current
segment. A thin accent and tinted background indicate the cursor row. Operations
collapses to an idle/history strip and expands for active work, failures, or
explicit focus.
These surfaces are negotiated using the `native_surfaces` frontend capability.
The additive `pixel_layout` capability supplies shared CORE pixel gaps and panel
insets, independent of terminal cell proportions. Rendering and mouse projection
use the same placements, including modal layers and captured scrollbars. Pane
headings use AMP's fixed 12px typography; text bitmaps are not resized. Older clients keep
their original cell geometry.

Preview's native Close button uses AMP's 30×24px header target with a 10px
right inset. Its pointer target follows the painted pixel bounds through
resizing and zoom; the former cell-word position is ordinary header space.

Native pane frames use a flat one-pixel CORE border. The focus outline keeps
AMP's one-pixel corner mask and theme accent (foreground for Silver) at its
physical size through terminal zoom. The same frame wraps previews and compact
file panes whose contents come from the cell controller. Legacy panel markers
supply scroll identity and are removed before pixel painting.

The graphical view resolves the selected theme using AMP's pane palette roles,
including Kanagawa's raised slate frames and darker content wells. Set
`ui.graphical_palette = "classic"` for AMP's original Classic colors; `"theme"`
(the default) follows the selected theme. Cell presentation keeps its theme.

STAR/AMP's native player lives in STAR/AMP (`src/embed/native.rs`). The optional
`native_surface_v1` embed extension returns CORE primitives and owns transport,
seek, volume and visualizer hit geometry. FOLD places the returned surface and
forwards input through the existing supervised child protocol. Older helpers
continue to provide cells. Local animation is capped at 30 FPS and SSH at 15 FPS;
hidden native players stop publishing frames while audio continues.

Native Preview reserves the full AMP player's 230px display at normal density
(460px at 2x), including space for FOLD's header and insets. This uses physical
pixel geometry rather than a fixed number of terminal rows. AMP supplies the
same artwork as its standalone player; FOLD does not stretch it. Short windows
retain a usable file browser and AMP's compact compatibility presentation.
The real-helper regression can also save compositor captures:

```sh
STARFOLD_TEST_AMP=/absolute/path/to/staramp \
STARFOLD_AMP_CAPTURES=/tmp/fold-amp-captures \
nix develop -c cargo test --locked --bin starfold \
  installed_amp_renders_full_artwork_in_native_preview -- --ignored
```

The graphical Nix package includes a matching helper. For a manual build, put the
matching STAR/AMP experimental build on the graphical launcher's private PATH.
An adjacent `starfold-staramp` beside the FOLD executable takes priority over
PATH; keep it linked to the matching AMP launch script rather than a copied
binary. Test this selected helper directly when validating embedded controls.
This does not require replacing the normal `staramp` command. On Linux, a raw
Nix-built helper also needs its dynamic ALSA plugins. In the STAR/AMP checkout,
build `nix build .#alsa-plugins --out-link target/alsa-plugins`, then point the
private helper link at STAR/AMP's `scripts/run-local.sh`. The packaged graphical
app includes this runtime setup automatically. `scripts/test-native-playback.py`
in STAR/AMP verifies playback and native pointer controls with silent audio on
a real output device.

Capture the native layout with an isolated fixture (Kitty 0.49 or newer):

```sh
python3 scripts/test-native-layout.py \
  --binary target/release/starfold --staramp /path/to/staramp \
  --kitty /path/to/kitty --kitten /path/to/kitten --output /tmp/fold-layout
```

Use `--theme catppuccin-latte` for the light-theme fixture and `--x11` under
Linux Xvfb. The script captures Fold, Commander/tabs, a popup, the embedded
player, pause and enlarged text. Its silent WAV checks presentation, not audible
playback. It does not modify the user's application configuration or files.

Graphical workspace navigation supports two mutually exclusive treatments:

```toml
[ui]
workspace_navigation = "numbered_sessions" # default; or "sidebar"
```

Click **Sidebar** in the numbered row, or **Numbered sessions** at the bottom
of the sidebar, to switch immediately and save the preference. Editing the
configuration directly takes effect on the next launch. Numbered sessions show an active
number tile beside the workspace name. The sidebar shows names and locations
in a left column, with a filled active row. It falls back to numbered sessions
below 124 logical columns or 40 rows, preserving space for the browser.
Both treatments keep the active workspace visible as the list grows and provide
New and Manage controls. Manage and right-click open the existing workspace
picker for switching, renaming, reordering, duplicating and closing sessions.
Keyboard shortcuts and ordinary cell-mode tabs keep their existing behavior.

The native footer is a single 28-pixel title-colored strip. It shows the active
pane, marks and transient status on the left, with clickable Places, Filter and
Help labels on the right. Its text uses the shared 11-pixel UI mono font; errors
and warnings retain their theme colors.


The workspace sidebar and pane gaps share the theme’s base background, with a
subtle selected row and text actions. Horizontal and vertical pane gaps use
the same CORE metric, including the Commander split. Native Preview spans the browser width. Operations appears
on its own full-width row below Preview only while the queue contains operations
or transient worker activity is in progress; clearing the queue releases that
space. Completed and failed operations remain visible until removed.



## Native video Preview

Preview shows an animated loading indicator while opening a movie and starting playback. The graphical picture area displays “Reading video from storage…” while the preview worker is waiting for file data, including drive spin-up; it does not query or claim the drive's power state. The indicator remains visible over the loading document and retires the previous movie image while another file opens. Buffering is shown beside the timeline until playback resumes. These states appear in both graphical and cell modes; cell-mode letterboxing matches the surrounding preview pane.

Select a video to see movie details. IMDb title lookup uses an embedded ID or an exact title and release year from the filename, displaying the poster, title, year, cast and IMDb link. Ambiguous remakes retain local metadata. Results and posters are cached for offline use; unavailable lookup leaves playback working. Set `STARFOLD_MOVIE_LOOKUP=off` to use only local tags. Ratings and synopsis appear when embedded in the file. Press **Enter** on
the file or click **Play** in the Preview header to start playback. Audio starts at 80%. Header controls
show the volume percentage and provide Play/Pause, mute, volume, Expand/Restore
and Close. Muting restores the previous volume when toggled again. Click the full
width timeline to seek. Dragging pauses playback and previews the target time;
release seeks once and restores the previous play/pause state. The graphical transport row reuses STAR/AMP's native
play, pause, stop, backward/forward buttons and volume slider. Backward/forward
seek five seconds; Stop returns to the movie details. The matching AMP helper supplies
the artwork, layout and hit testing without opening another audio player.
Focusing Preview keeps its height unchanged; only Expand
or dragging the divider changes it.

Enter on a video file starts its video Preview directly, including MKV files,
without sending it to the music player. Conversion starts from the first decoded
frame, so an incomplete stream header cannot abort FFmpeg during startup or seek.

With Preview focused: **P** or **Space** plays/pauses, **Left/Right** seek five seconds,
**M** toggles mute, **+/-** adjusts volume, and **E** expands/restores Preview.
**F** enters desktop fullscreen; **Shift+F** fills the terminal without changing
its desktop window. **Esc** restores the file manager while playback continues.
**A** opens audio tracks and **S** opens subtitles. Both menus support mouse
selection and keyboard navigation; subtitles include Off and Load subtitle file. Position, buffering, mute and quality appear in
the status footer. Streamed playback is labeled **SSH stream** in the playback
details and status footer. The unplayed timeline track is slightly lighter than
the panel in dark themes.
Audio-device failures allow silent video and show a notice
inside Preview. Ordinary cell mode shows the poster and metadata only.

STAR/CORE owns the native FFmpeg decoder, H.264/AAC encoder, bounded scheduling,
local CPAL audio, timeline surface and media transport. STAR/FOLD selects files
and supplies controls. This does not invoke a browser, Electron, MPV, or a new
window. STAR/AMP remains a separate player owned by its own repository.

For SSH, the host creates a small MPEG-TS/H.264/AAC preview while the Kitty
frontend decodes and plays audio locally. It uses the existing scene connection;
there is no whole-file download, extra login or open media port. Start at 480p /
24 fps / up to 1.5 Mb/s, reduce to 360p / 15 fps / 750 kb/s after repeated stalls,
and try 720p / 30 fps / 3 Mb/s after 20 seconds of smooth playback with measured
transport headroom. AAC is 96 kb/s.
Encoding never upscales and is bounded by the visible Preview. Quality changes
and seeks start a fresh generation at the current position; stale chunks cannot
enter the new decoder. Media uses 32 KiB chunks and a 256 KiB credit window;
control and scene messages have priority. Decoded video queues hold one frame
and audio rings hold half a second of samples. Closing, changing files, quitting
or disconnecting cancels playback and streaming.

Both the host and local Kitty frontend need builds with `terminal-graphics`.
Native build dependencies: FFmpeg with libx264, libavfilter, libswscale and
libswresample, clang/libclang and pkg-config; Linux additionally needs ALSA.
Nix supplies these and matching PipeWire/PulseAudio plugins. macOS archives
require Homebrew FFmpeg with libass, zscale and tonemap filters. Physical macOS
audio/Kitty interaction still needs testing.


### Local fullscreen movies and 4K

```sh
starfold-graphical --play "/path/to/movie.mkv"
starfold-graphical --ssh user@host --play "/remote/path/to/movie.mkv"
```

Local playback decodes the original video dimensions and follows its timestamps;
it does not use the SSH preview proxy. FFmpeg attempts VideoToolbox on macOS and
VAAPI on Linux, falling back to software when device initialization is unavailable.
Nix Linux launchers provide Mesa's VAAPI driver path unless overridden. Intel or
other drivers can be selected through `LIBVA_DRIVERS_PATH`; `STAR_VIDEO_SOFTWARE=1`
disables hardware decoding for diagnosis. Logs report the initialized decoder.

Frames pass to Kitty as raw RGBA, separate from application chrome. Local Kitty
uses temporary-file transfer, avoiding PNG compression and base64 frame expansion.
Movie margins use the preview's themed background. The graphical transport owns
the movie body without a legacy cell caption underneath it. Audio, Subtitles and
Full screen highlight their A/S/F shortcuts, which act when Preview has focus.
The frontend fits frames to the actual physical movie placement before HDR color
conversion and subtitle composition. Enlarging the player restores detail up to
the source dimensions without reopening playback. Kitty handles the final fit.
Hardware decode still downloads frames for CPU
color conversion and subtitle composition; this is not an all-GPU pipeline.

Embedded audio tracks, text/ASS subtitles, PGS/DVD bitmaps and matching SRT/ASS/VTT
sidecars are selectable. Track changes restart at the current position and retain
pause/volume. Local audio uses decoded PCM, prefers the source sample rate and
channel count when supported by the output device, and reports necessary conversion.
It does not promise encoded HDMI bitstream passthrough. HDR is tone-mapped to SDR;
Kitty's RGBA presentation is not HDR output. The SSH path burns the chosen subtitles
and sends the selected audio through its existing adaptive H.264/AAC proxy.
Playback, proxies and posters share a Mobius tone curve that preserves in-range
shadows and midtones while rolling off highlights. It replaces the darker Hable
curve; black remains black. Several seeks queued before transmission open only
the final requested decoder generation.

Desktop fullscreen uses a fixed local Kitty kitten and restores the prior window
state and tab layout. During playback it hides Kitty's tab bar, removes window
padding and margins, and uses a black background. Exit restores the previous tabs,
spacing and background. Movies retain their aspect ratio, with black letterboxing
where needed. Kitty remote control must allow the operation; if unavailable,
terminal fullscreen still works and you can use Kitty's fullscreen key.
Controls sent through the terminal request no reply, so desktop fullscreen cannot
inject control-response bytes into STAR/FOLD's keyboard input. Socket controls use
their separate reply channel.
Controls hide after three seconds while playing and reappear on pointer/key input.
On macOS, the mouse cursor also hides after three idle seconds during fullscreen
playback. Movement reveals it immediately; input, pause, focus loss and leaving
the player restore it. Browsing does not trigger this hide policy. Linux retains
Kitty's own cursor-hiding preference.

Bounded six-second decoder/conversion measurements on an AMD Radeon 8060S with
VAAPI: two actual 3840×2160 movies sustained approximately 24 fps. Generated 4K
24/30 fps sources kept pace; a 60 fps source reached approximately 46 fps.
A 3840×1600 HDR movie also kept pace at approximately 24 fps with tone mapping.
These measurements exclude Kitty upload/display and do not guarantee smooth 4K60.
Run CORE's `movie-bench` example with `--features media` to measure another machine.

On 2026-10-18, the local 3840×2076, 23.976 fps PQ/BT.2020 Predator source
delivered 81 frames in a six-second original-size decoder/conversion baseline.
With processing fitted to 1280×692, three four-second seek/playback checks at
600, 900 and 1800 seconds followed the source cadence after startup, with zero
reported dropped frames or audio underruns. First-frame seek latency was
0.7–1.6 seconds. These checks include muted device playback, but exclude Kitty
upload, visible frame pacing and listening. CORE's ignored
`real_file_preview_seek_diagnostic` test accepts `STAR_VIDEO_TEST_FILE`, optional
`STAR_VIDEO_TEST_AUDIO=1`, and `STAR_VIDEO_TEST_NATIVE=1` for original-size comparison.

</details>
