# Keys and the mouse

Every key STAR/FOLD knows, in the order the `?` overlay prints them. This
file is generated from the table in `src/ui/keymap.rs`, and a test fails if
the two disagree.

A key reaches its action through five layers, tried in order: an open
overlay takes every key while it is up; the `/` filter's text entry takes
typing next, because a letter typed into it is a letter, not a command;
`g` waiting for a second key (`gg`, `gh`, `gr`) comes next; the focused
module's own bindings are offered the key after that, so a binding under a
module heading works while that module has focus; and the global table
catches whatever nothing above wanted, which is what makes it work from
everywhere. While the filter has focus, every `alt+…` falls through
it and so does `?`, so help and the appearance and panel keys stay reachable
mid-search; `esc` and `enter` are always the way out.

The header highlights each word's keyboard letter. `n` also toggles hidden
files, `f` also opens the filter, and `e` also opens Places. The existing
`.`, `/`, and `b` keys still work. Preview's `c` and Operations' `r`/`c` work only
when that module has focus. The back arrow keeps its `h` navigation key.
Press `c` with the Stack focused, or click `actions` in its heading, to open
the file actions popup.
`F3` or `ctrl+f` opens recursive search below the active directory. In its
prompt, Tab switches between filenames and file contents; content results
show the first matching line and identify skipped binary or oversized files.
`/` still filters only the current directory. In results, `esc` cancels an
active scan and then closes results; `h` closes results immediately. The
original directory and cursor return when results close.

`s` or the `sort` heading opens the sort picker. Choose name, extension,
type, size, modified, created, or accessed time. Its direction row toggles
Low → High or High → Low for size, with corresponding labels for other keys;
`S` toggles direction directly. The picker also toggles directories first.
Timestamp sorts show newest first by default, with unavailable dates last.

In the file list, Ctrl+C copies and Ctrl+X stages a move for the next paste
in this session. The desktop clipboard offers ordinary file paths to other
apps as copies. Ctrl+V in the native window reads the desktop file list.
Use `p` for the internal register, including in an SSH session. Ctrl+Shift+X
stops active work. Ctrl+Q quits.

In Commander view, `tab` cycles left pane, Preview and right pane;
`shift+tab` reverses that cycle. From the left pane, `tab` enters Preview
directly; from the right pane, `shift+tab` enters Preview directly. Changing pane focus preserves the displayed
preview; navigating or selecting a file updates it. `F7` jumps directly into
Preview. `alt+1` focuses the active pane; `alt+2` and `alt+3` reach preview and operations. `y` (or
`yy`) saves the marked entries or highlighted file; `p` queues a copy into
the active pane's directory. `m` queues a move into the opposite pane's
directory. `dd` asks for confirmation before queuing deletion. `v` switches views, `b`
opens Places, and `B` bookmarks the current directory. In Places, type to
search, use arrows and `enter` to open a location, `F2` to rename a bookmark,
`F3` to inspect the selected place, `delete` to remove one after confirmation,
`F5` to rescan mounts, `F6` to unmount a selected local drive, and `F7` to
empty its trash after confirmation.

## tabs

_everywhere_

| key | what it does |
|---|---|
| `ctrl+t`       | new tab |
| `ctrl+w`       | close tab |
| `ctrl+pgdn`    | next tab |
| `ctrl+pgup`    | previous tab |
| `ctrl+p`       | tabs and actions |

## navigation

_everywhere_

| key | what it does |
|---|---|
| `tab`          | next module |
| `shift+tab`    | previous module |
| `alt+1`        | the stack |
| `F7/alt+2`     | the preview |
| `alt+3`        | operations |
| `up/k`         | up one |
| `down/j`       | down one |
| `shift+up/K`   | up ten |
| `shift+down/J` | down ten |
| `pgup`         | page up |
| `pgdn`         | page down |
| `home/gg`      | to the top |
| `end/G`        | to the bottom |
| `enter`        | open |
| `esc`          | cancel |

## stack

_in the stack_

| key | what it does |
|---|---|
| `l/right`      | into the directory |
| `h/left/bs`    | parent directory |
| `alt+up`       | jump to the parent |
| `alt+down`     | jump back down |
| `gh`           | the home directory |
| `gr`           | the root |
| `o`            | open externally |
| `r/F2`         | rename |
| `ctrl+shift+n` | new folder |
| `c`            | file actions menu |
| `F3/ctrl+f`    | search names/text |
| `F5/ctrl+r`    | reload |

## selection

_in the stack_

| key | what it does |
|---|---|
| `space`        | mark, move down |
| `a/ctrl+a`     | mark all here |
| `A`            | invert the marks |
| `u`            | unmark everything |

## operations

_everywhere_

| key | what it does |
|---|---|
| `y/ctrl+c`     | copy marked/cursor |
| `ctrl+x`       | cut for next paste |
| `p/ctrl+v`     | paste here |
| `m`            | move marked here |
| `dd`           | delete (confirm) |
| `X`            | resume queue |
| `ctrl+shift+x` | stop the running op |
| `ctrl+z`       | undo history |

## queue

_in operations_

| key | what it does |
|---|---|
| `enter/r`      | details / resume |
| `s`            | retry as admin |
| `x/delete`     | remove one |
| `esc/c`        | remove waiting |
| `C`            | copy operations |

## preview

_in the preview_

| key | what it does |
|---|---|
| `c`            | close preview |

## view

_everywhere_

| key | what it does |
|---|---|
| `V`            | balance / studio |
| `v`            | fold / commander |
| `b/e`          | places |
| `B`            | bookmark directory |
| `i`            | show, fold preview |
| `./n/ctrl+h`   | hidden files |
| `s`            | choose sort order |
| `S`            | toggle direction |
| `f, /`         | filter this level |
| `z`            | picture scale |

## appearance

_everywhere_

| key | what it does |
|---|---|
| `F8`           | next theme |
| `shift+F8`     | previous theme |

## application

_everywhere_

| key | what it does |
|---|---|
| `?/F1`         | this list |
| `ctrl+l`       | redraw the screen |
| `q/ctrl+q`     | quit |

## The mouse

While an embedded STAR/AMP player has Preview focus (`alt+2`), `space` or
`enter` pauses/resumes, `[` / `]` selects the previous/next track, left/right
seeks five seconds, and `+` / `-` changes volume. `x` or `esc` stops the player
and restores ordinary previews; `i` closes Preview and stops playback. `o`
toggles graphical/text transport buttons; `shift+o` opens the playing track
externally. On newer STAR/AMP, `w` / `shift+w` cycles visualizers forward/back
and `d` cycles seek-bar styles; these choices persist separately for STAR/FOLD.
These controls are scoped to Preview;
browser navigation, marking, global focus shortcuts, and quit keep their
normal meanings. The player's transport, seek, and volume controls are also
clickable. Left-click a visualizer to cycle it; Ctrl+click a visualizer or
seek bar to cycle the seek style; wheel over a visualizer cycles it. Physical
right-click does the same by default; `[ui] right_click = false` uses Ctrl+click for file menus instead of toggling marks.

| where | gesture | what it does |
|---|---|---|
| stack    | click                 | move the cursor |
| stack    | double-click          | open it |
| stack    | ctrl+click            | toggle mark |
| stack    | shift+click           | mark through row |
| stack    | right-click           | actions menu |
| stack    | click a crumb         | jump there |
| stack    | wheel                 | scroll three rows |
| preview  | drag top border       | resize preview |
| modules  | click a fold          | open it |
| modules  | click a word          | what it says |
| status   | click the bar         | open operations |

Drag the Preview divider to resize it. The listing keeps
its minimum height; moving outside the preview continues the captured drag.
Release commits the height. Escape or a window resize ends the gesture. In a wide graphical window, the Preview/Operations deck can
also shrink below its automatic preferred height.

## Context menus

File, directory, tab and drop menus use compact popups. Move the pointer to
highlight an action; hover a submenu for 200 ms or click it to open it.
Up/Down or j/k navigate, Right opens a submenu, Left returns, and Enter
chooses. Esc closes the deepest menu first. A click outside dismisses the
menu without activating the file underneath. New and Archive actions are
grouped into submenus; tab positioning has its own submenu.

Ctrl+P retains the plain tab list. Right opens the selected tab's actions;
closing that popup returns to the list. Unavailable tab actions are dimmed.
