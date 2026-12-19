# Themes

A theme is one TOML file. The format belongs to
[STAR/CORE](https://github.com/bstar/starcore), the crate STAR/AMP, STAR/CORD
and STAR/FOLD share, and its
[`docs/themes.md`](https://github.com/bstar/starcore/blob/main/docs/themes.md)
is the reference: what the file holds, how a palette is derived from eight
colours, and how a base16 scheme becomes a theme.

This page is only what is particular to STAR/FOLD.

## Picking one

```toml
[ui]
theme = "catppuccin-mocha"
```

`F8` and `Shift+F8` cycle the built-ins while it is running (`alt+t` and
`alt+shift+t` also work). The footer
briefly shows the selected theme. `"system"` follows the desktop through
Stylix. The built-in ids are listed on
[the configuration page](configuration.md#theming).

The shared themes are the same files STAR/AMP and STAR/CORD read, so setting a
theme in one gives you the same look in the others. A theme file written for
one works here and the other way round: each program ignores the tables that
belong to the others.

## Light and classic palettes

FOLD also ships these palettes:

| ID | Treatment |
| --- | --- |
| `gruvbox-light` | Warm cream paper with dark brown text and teal accents. |
| `gruvbox-light-soft` | Softer cream with the same Gruvbox accent colors. |
| `dos-shell` | Light gray surfaces, black text and DOS blue accents. |
| `norton-commander` | Deep blue wells with cream text and cyan accents. |
| `windows-311` | Gray frames, white file areas and navy accents. |

They use the existing CORE controls and layout. Set `ui.theme` to an ID above,
or cycle to it live. The choice is saved automatically. Gruvbox colors follow
the [original palette](https://github.com/morhetz/gruvbox/blob/master/colors/gruvbox.vim).

Theme files can optionally supply a `[graphical]` table with `bg`, `inset_bg`,
`fg`, `muted`, `accent`, `selected`, `border` and `error` hex colors. These roles
keep native frame and file-area colors independent; ordinary cell clients keep
the shared theme's roles. `graphical_palette = "classic"` still overrides them.

## Playtronics Outline

Set `theme = "playtronics"` under `[ui]` and keep `graphical_palette = "theme"`.
FOLD reads the active Playtronics workspace's accent once a second. A workspace
without an override uses the palette in STAR/WM's Playtronics config. The
`auto` palette follows Omarchy's accent. Graphite orange is the fallback.
The accent also tints the peach folder outlines, lilac view selector and mint
file marks. The Graphite backgrounds stay the same across palettes.

In graphical mode, workspaces sit above the file panes so Preview can span the
window. Switching themes restores the saved workspace layout.

Choose **Single** or **Commander** beside Help, or press `v` to switch views.
The selector shows one or two pane icons when space is tight. Each pane has
its own navigation and file actions. Home and Reload appear when there is
enough room for the path.

Click **Name**, **Size**, **Modified** or **Type** to sort that pane. Click again to reverse
the order. Narrow panes omit columns that do not fit.

Drag the divider to resize Preview. For images, folders and text, **Expand**
or `i` gives Preview the available space while keeping the file list usable.
**Restore** or `Esc` returns to the previous split. The close button folds
Preview and `i` opens it again. Image scaling remains a separate choice.
Select the compact Operations row to inspect the queue.

## Desktop chrome

`os2-warp` and `nextstep` go further than colour in graphical mode. Their
`[graphical]` table carries `chrome = "warp"` or `chrome = "nextstep"`, which
replaces the rack's panels with the furniture of that desktop: a menu bar
(Places, Filter, Actions, Help), a toolbar with the path in a sunken field, a
column list under raised headings, a preview window with a title strip, and a
status bar of sunken fields. Text is set in the bundled sans face.

The two share that layout and differ where the originals did. OS/2 Warp has
single-pixel bevels, a dark blue selection and title bar, and a scroll bar on
the right with an arrow at each end. NeXTSTEP has two-pixel bevels, a white
selection on the window's grey, a black title bar, and its scroller on the left
with both arrows at the foot.

The chrome needs the workspace sidebar to show its full menu bar; a window too
narrow for the sidebar keeps the rack's workspace strip. In a terminal without
graphical mode both themes are ordinary palettes. Any theme file can ask for
either chrome by adding the key to its own `[graphical]` table.

## Your own

Put `<id>.toml` in `~/.local/starfold/themes/`. A file there wins over a
built-in with the same id, which is how you adjust one without forking it:
copy it, change the two colours you wanted changed, keep the id.

## The `[fold]` table

The one table STAR/FOLD adds. It is optional, and usually absent: the roles a
file listing needs are derived from the same palette everything else comes
from, and held to a contrast floor afterwards.

State one when the derivation gets it wrong for your palette:

```toml
[fold]
marked_fg = "#f5c518"
conflict_fg = "#e06c75"
```

A role you state is used exactly as written — the contrast floor applies only
to derived colours, because a derivation is a way of not writing a dozen
colours, not a committee sitting over the ones somebody did write.

[Configuration](configuration.md#the-fold-roles) lists every role and what it
colours.
