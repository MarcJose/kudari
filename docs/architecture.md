# Architecture

Kudari runs on KDE Plasma and on Windows, each time with the look and the means of the
system: Qt Quick with Kirigami and KDE Frameworks on Plasma, Qt Quick with the FluentWinUI3
style and Win32 on Windows. GNOME, COSMIC and macOS have interfaces of their own, without Qt. X11 is
not planned. This
document describes the layout of the code and the steps that got it there, each of which
left a working, fully tested Kudari behind.

## Layers

```
kudari-core     plain Rust: no Qt, no windows, no platform calls outside traits
  terminal       emulation (kudari-alacritty-terminal) and PTY; process information behind
                 a trait
  input          keys and mouse in Kudari's own types, turned into bytes for the program
  view           selection, selection mode, search, links, hints, scrolling, in cells
  pane           a terminal as the interface shows it: keys, input methods, focus, mouse,
                 wheel, copying, search, links, link numbers and the text for screen
                 readers in its pixels, on top of the view
  render         a frame per terminal: rows with resolved colors and styles, cursor,
                 underlines, box drawing, markers; a front end only paints it
  canvas         draws the paints with the fonts of a terminal on a Canvas of an interface
  atlas          the glyphs of a terminal in one image for the graphics card; a Source draws
                 those it lacks
  quads          frames as triangles for the graphics card, kept for each line; a Canvas
  badge          how large the badge is, where it stands and its image; a front end gives
                 the Letters
  fonts          which glyphs draw a text and the size of a cell; a front end gives the
                 fonts of its platform as a Source
  frames         what a frame draws again: the lines that changed or all of it, and whether
                 the image of the cursor stays
  app            the logic behind the controller: sessions, monitors, bell, auto save,
                 actions, window state, the access of AI agents
  driver         runs the programs of the terminals for the app, applies its settings, and
                 carries out what the app asks for as far as no front end has to show it
  runner         an interface in plain Rust on the app: carries out the effects in order and
                 hands the front end only what it has to show
  screen         the frames of a terminal for such an interface, line by line on a Sheet: that
                 of quads, or one of its own
  pacing         when a frame comes without a change or waits: the blinking of the cursor and
                 the most frames a second
  surface        the terminals of the tab in front on one surface of such an interface: their
                 places, the keys, the mouse, the search, what lies over them and what
                 changes with the time, what the user drags out of them and drops on them,
                 and when a hidden window frees its frames; a front end gives the fonts as a
                 Toolkit
  transfer       copies, moves or links dropped files into the directory of a terminal
  color_names    the names of colors, for the preview of a color under the mouse
  dialogs        the dialogs that wait for the user, with their texts and what an answer does,
                 the welcome at the first start among them
  finder         what the search bar of a terminal has: the text, the switches, the result
  tabs           the picture of a tab with its color, lock and output, and how far the wheel goes
  shortcuts      the keys of the settings matched with a pressed key, and back
  settings       the model and a storage trait
  pages          the pages of the settings as data: groups and rows with their texts, limits
                 and choices, and which rows have no effect at the moment
  search         the search of the settings over these pages, which forgives typing errors
  preferences    the window with the settings: the page that is open, what the search found,
                 the texts not done yet, and the shortcut that waits for its keys
  agent, mcp     the rules for AI agents and the protocol, without a transport
  services       the traits through which the core reaches the platform, with a fallback for
                 all but the clipboard and opening addresses, and the features by which the
                 settings show only what the desktop has
  welcome        what the first start says about a desktop that lacks a shortcut for the
                 window or a place for it
  autostart      the entry that starts Kudari with the session, on Linux
  scripted       what an interface offers to scripts: the methods behind D-Bus and `kudari call`
  start          the ways to start an interface that is a program of its own, what a second
                 start does, and which of them is made for a desktop
  starter        how the configuration of a desktop names Kudari, for a key that starts it
  process        the programs in the terminals, with the parts for Unix, macOS and Windows
  pipe, remote   the connection of `kudari mcp` and `kudari call` to Kudari where there is no D-Bus
  callers        the agents and scripts that come over it, and their way to the thread of the window
kudari (KDE)    Qt Quick, Kirigami, the KDE Frameworks bridge, layer shell, D-Bus, KConfig
kudari-qt       the Qt parts both front ends share, above all the terminal item
kudari-windows  FluentWinUI3 pages, Win32 services, a named pipe, an INI file
kudari-console  kudari.com, the console program beside the Windows program
kudari-difftest tests that compare the copies in third_party with the originals
kudari-freedesktop
                what goes over D-Bus on Linux: the interfaces for AI agents with
                `kudari mcp` and for scripts, the import from Yakuake, and for toolkits that have none, notifications, the icon
                in the tray and the dialogs for a file and for printing. Also the
                translations and the settings of an interface without KDE Frameworks
kudari-cosmic   the interface for COSMIC with libcosmic, in a package of its own
kudari-gnome    the interface for GNOME with libadwaita and an extension, in a package of its own
kudari-macos    the interface for macOS with AppKit, in a workspace of its own
third_party     patched copies: alacritty_terminal and vte as kudari-alacritty-terminal
                and kudari-vte, and cxx-qt until its next release
```

The front end sends the core commands, such as a key press, closing a tab or a changed
setting, and gets effects back, such as new tabs, a terminal to repaint, a notification or
a question for the user. Questions are asynchronous: no dialog blocks the core, which could
otherwise leave the controller in use twice during a nested event loop. Tests can run the
core without Qt, so logic that only the GUI test reached before has unit tests.

The KDE front end is the package at the root of the workspace, so the build, the QML, the
C++ bridge and the translations keep their places. The Qt parts that the Windows front end
shares with it are in `kudari-qt`.

The KDE front end runs on other Wayland desktops, too, and uses what they have: the layer shell
where there is one, else a normal window. No protocol of Wayland tells which screen is in use, so
`src/compositor.rs` has a trait for what Kudari asks a desktop about its screens, with a file for
each desktop that answers: KWin, Sway, Hyprland and niri. On any other desktop, the layer shell
puts the window on the screen in use, and the window takes its size from there. Sway gives a
window of the layer shell no keyboard as it opens, so there the main window is a normal one, which
Sway places by rules that `src/compositor/sway.rs` sends it. Whether a desktop can blur what is
behind a window, `KWindowSystem` tells, so the settings offer that on niri and Hyprland as well.

Plasma brings its look through `KColorScheme`. For the others, `look` in the core makes a color
scheme from light or dark and an accent color, and reads the names of fonts. `src/look.rs` asks
the settings portal for them and listens to their changes.

An interface without Qt builds on `runner` and `surface` instead of `kudari-qt`. It passes on the
keys and the mouse, uploads the frames that `surface` hands out, and draws the few shapes over
them, as the scrollbars, with its own means. `crates/core/tests/smallest_desktop.rs` is the
smallest interface, with a real shell and no window: it shows what a new desktop has to bring,
and checks that the core does the rest. `crates/core/tests/surface.rs` does the same with keys and
the mouse.
What it implements and calls is described in the code: `cargo doc -p kudari-core --no-deps --open`,
from the modules `services`, `runner` and `surface` on.

### COSMIC

`crates/cosmic` is an interface in plain Rust with the controls of COSMIC, the package
`kudari-cosmic`. `tests/gui/cosmic.py` tests it. Without that package, Kudari runs on COSMIC with Qt.
With both installed, the program with Qt looks for the other beside itself and passes on to it in a
session of COSMIC, so every command, shortcut and autostart entry leads to the right one. `start` of the
core knows the interfaces that it can pass on to. A package goes by the interface and not by the
desktop: Plasma, Sway, Hyprland and niri share one program.

- It is a workspace of its own with its own lock file, as `fuzz` is: `libcosmic` has no releases and
  brings hundreds of crates, which nothing else has to download.
- `window` opens a surface of the layer shell and places it by the settings. It takes the keyboard
  as it opens and lets others have it from then on. A second start opens or closes the window of the
  first one, through D-Bus.
- `terminals` is a widget that passes keys, input methods and the mouse on to `surface` of the core
  and draws the shapes over the terminals. `gpu` uploads the frames, `fonts` gets the glyphs from `cosmic-text`,
  which the toolkit uses as well.
- `bar` has the tabs and the buttons beside them, `finder` the search bar, and `dialogs` shows the
  dialogs of the core in the window.
- `menu` shows the menus of the core, each as a window of its own, which can reach out of that of
  Kudari. While one has the keyboard, the window stays open. COSMIC gives the keyboard to nobody as
  a menu closes, so the window asks for it first, and the menu goes two frames later: a request that
  comes after its end has no effect where no other window is open.
- `settings` shows the pages of the core in a window like those of other programs. The window with
  the terminals goes below the others meanwhile, so that it does not cover the settings, and stays
  open. As they close, it comes back with the keyboard.
- `grip` is the lower edge of the window, which changes its height. The settings get it once, when the
  user lets go; until then, the terminals keep their size.
- `frame` lies around the window and passes on what the widgets in it want, such as the places where
  something can be dropped, without which no drop arrives at all. It hears the shortcuts before the
  field of the search does, which would take some of them for its own. The toolkit keeps the last place of a pointer that left a surface
  of the layer shell, and hints would stay. And when the window gets another size, the toolkit first
  tells a wrong one, which the programs in the terminals must not get.
- `shortcut` writes the shortcut for the window. COSMIC takes none from programs, but reads those of
  the user from a file and follows its changes. Kudari has one line there, which starts it again, and
  leaves everything else in the file as it is.
- `screen` finds the screen in use, where there are several: COSMIC tells it to nobody, but a surface
  that names no screen goes there. One of a single clear pixel opens for a moment to see where.
- The notifications and the icon in the tray come from `kudari-freedesktop`. A dialog that the menu
  of the icon asks for is in the window, so it opens the window.
- The dialogs for a file and for printing are those of the desktop portal. The window goes below the
  others meanwhile, as for the settings. `print` draws the pages as a PDF. COSMIC itself has no dialog
  for printing: it needs the portal of GTK.
- AI agents have a bus name of their own, as the toolkit holds the one of Kudari. The connection also
  serves the interface for scripts, under the name that all desktops share. The question about
  an agent takes no key to allow it, only a click.
- The toolkit lets only widgets at the clipboard. `services` therefore keeps what was copied, and
  which terminals want to paste, until `terminals` gets to it with the next event.
- The toolkit draws the window again with each message. The look at titles and monitors twice a
  second therefore goes to the widget as an operation and becomes a message only when something
  changed. With nothing to do, nothing is drawn.
- The colors and the font come from the theme of COSMIC. The toolkit tells of some changes only
  itself, so `terminals` compares the theme at each frame. The blur of the menus is that of the
  toolkit. `window` asks for its own: behind all of the window if the settings say so, or only
  behind the search and the tabs with a frosted theme.
- The toolkit tells screen readers little more than that it has windows. `reader` therefore puts
  together what a window shows, with AccessKit: the parts of the window say what they have inside,
  and an operation of the toolkit finds where that is and what has the keyboard. Without a screen
  reader, nothing of it runs.
- `reader` of the core has the text of the terminals with its words, lines and places, and tells what
  is the echo of a key and when output is said. AccessKit also tells of every text that changed, so
  output would be said twice. The terminal has no text for a moment before it gets a new one, except
  for the echo of a key, which Orca waits for.
- Its settings are in `~/.config/kudari-cosmic/kudari.ini`. Both interfaces can be installed, and each
  keeps its file in memory while it runs, so they do not share one. The first start takes over those
  in `kudarirc`.
- It can be started in three ways: `open` from the menu of programs, which opens the window,
  `session` at the login, which never touches a window that is there, and without either, as the
  shortcut does, which opens or closes the window.

### GNOME

`crates/gnome` is an interface in plain Rust with GTK and the controls of `libadwaita`, the package
`kudari-gnome`. An extension for GNOME Shell in the same package brings its window down from the top of
the screen. `tests/gui/gnome.py` tests both. The program with Qt passes on to it as it does to that for
COSMIC, and it has the same ways to start.

- It is a workspace of its own with its own lock file, as `crates/cosmic`.
- `window` does what the app wants of the window, and gives it the size of the settings. A second
  start opens or closes the window of the first one, through D-Bus. As a menu opens, the window has no
  keyboard for a moment. So it only counts as left once the keyboard stays away.
- `grip` is the lower edge of the window, as the one for COSMIC: a window without a frame gets none
  from GNOME.
- `bar` has the tabs and the buttons beside them. The tabs are those of `libadwaita`, whose pages
  stay empty, as all terminals share one widget. The bar takes no keys: they are for the terminals.
- `menu` makes the menus of GNOME from those of the core. GNOME gives a menu the keyboard only after a
  click in the window, and a drop is none, so the menu for dropped files closes itself on a click
  beside it. Before GTK 4.24, their entries have no names for a screen reader, so it gives them some.
  `finder` is the search bar, and `dialogs` shows the dialogs of the core. Only the one for the color of a tab is a window of its own, that of
  GTK. The question about an AI agent comes on its own while the user may type, so its button that
  denies has the keyboard.
- `settings` is the window with the settings, with the rows of `libadwaita` for what `pages` of the core
  has. The controls stay while a page is open: each knows how to show what the settings say, and a
  change from elsewhere goes through all of them. A field with text counts once the user leaves it. The
  window with the terminals is not above the others while the settings are open, as it would cover them.
- GNOME has no layer shell, and no program can place its window or take a key from anywhere. So
  `extension` does that, in GNOME Shell itself: it offers an interface on D-Bus, by which `shell`
  asks for the free areas of the screens and tells where the window belongs. Only the program with
  the name of Kudari on D-Bus may do that. The extension knows the window by the names that GTK gives
  it there and by its process, so no other window can pretend to be it. It puts the window there before the first frame shows, keeps it above the others and out of the
  switcher of windows, and moves it as it opens and closes. A window that belongs below another
  screen would cross that one, so it fades instead, as all windows do if the user wants less motion.
  An extension names the versions of GNOME Shell that it runs in. Each distribution builds the package
  with the GUI test in its own version, so that a version counts only once it was tested.
- The key is a setting of the extension. It calls the action `toggle` of Kudari, or starts Kudari if
  that does not run.
- GNOME turns the extension off while the screen is locked. Kudari watches its name on D-Bus and
  places the window again once it is back. Without the extension, the window is a normal one, and the
  first start offers to turn the extension on. GNOME finds a new one only at the next login.
- `services` connects the core with GNOME. The notifications and the way for AI agents are those of
  `crates/freedesktop`, and the autostart entry is that of the core. The dialogs for files and printers
  come from GTK, as only they belong to the window: GNOME puts a dialog without one behind the others
  and tells that it is ready. They go with the window. The icon in the tray is that of
  `kudari-freedesktop`, where an extension of others brings a tray.
- `print` draws the output of a terminal as a PDF with Pango, on a thread of its own. Where the lines go
  on the paper is in `paper` of the core, which the interface for COSMIC uses as well.
- `terminals` is a widget that passes keys, input methods and the mouse on to `surface` of the core.
  GTK tells no text for a key with Ctrl, so `keys` makes the control characters, and for a keyboard
  with other letters than Latin ones, it takes the letter that another of the user's keyboards has
  there. It tells the core how fast the fingers left a touchpad, and the history scrolls on from there,
  as everything does in GNOME. The programs of COSMIC do not, so neither does Kudari there.
- `reader` is for screen readers. GTK knows the controls, but not what the terminals show. So each
  terminal in front has a part without a picture, with its text and the keyboard. Its keys go on to the
  widget with all of them. A reader that asks gets the text as it is now. While one listens, it hears
  of the echo of a key as a change of the text, and Orca says it with the key. New output it hears as
  an announcement, once it pauses, and as nothing else, or it would come twice.
- `picture` is the `Sheet` of this interface: GTK draws the terminals itself, as every other text of
  GNOME, and neither shaders nor an atlas of glyphs are needed. The parts of a line stay until it
  changes, so GTK draws only the lines that did. Texts are also sharp where GNOME scales by a
  fraction, which a picture of Kudari's own would not be.
- `fonts` gets the glyphs from Pango, with the smoothing that the desktop has.
- `look` has the colors of the theme, and the font that the user chose in GNOME for text in columns.
  The toolkit tells no color by its name, only that of a widget. So the window holds a hidden one for
  each color that the terminals need, and a theme of the user counts as well. Only blue, cyan and
  magenta are fixed: a program that writes in blue means blue, whatever the accent color is. A
  change reaches the terminals before the next frame, together with the rest of the window.
- Its settings are in `~/.config/kudari-gnome/kudari.ini`. The first start takes over those in
  `kudarirc`.

### macOS

`crates/macos` is an interface in plain Rust with AppKit, through the crates of `objc2`. Its window
slides down from the menu bar.

- It is a workspace of its own with its own lock file, as `crates/gnome`. The CI builds and tests it
  on a Mac with Apple silicon.
- `window` does what the app wants of the window: a panel without a frame at the top of the screen
  under the pointer, or of the one the settings name, below the menu bar. It takes the keyboard without
  making Kudari the active program, as a menu does. So it shows over programs that fill a screen, and
  the program before gets the keyboard back as it closes. It is on every desktop of Mission Control,
  but not among the windows that it and Command+` go through.
- The terminals and the bar slide down into the window and up out of it, while the window stays where it is:
  sliding itself, it would cross the menu bar and the screen above its own. They do not slide where
  the user wants less motion in the settings for accessibility.
- Kudari has no icon in the Dock and no menu bar of its own. `tray` puts its icon into the menu bar,
  which opens and closes the window, and has the menu of the window for the right button. `hotkey`
  gives Kudari its key from anywhere, F12 at first, as a hot key of Carbon: that needs no permission
  for accessibility, as watching every key would. It finds a letter where the layout of the keyboard
  has it. macOS 15 takes no hot key with Option alone or with Shift, as those type characters.
- `dialogs` shows the dialogs of the core as alerts of macOS, which come down from the top of the
  window as sheets. A field in them takes the keyboard only while Kudari is the active program. So a
  dialog makes Kudari active, and the program before gets the keyboard back as the window closes.
- `bar` is the bar below the terminals. macOS has tabs only for windows with a title, so Kudari draws
  its own as macOS does: they share the width of the bar, and the cross to close one shows at its left
  while the mouse is over it. The colors are those of the system, and the buttons are buttons of macOS
  with its symbols.
- `search` is the search bar between the terminals and the tabs, for the `finder` of the core. While its
  field has the keyboard, the window still runs the shortcuts of Kudari that the field does not need.
- `fields` has the fields for text, which know Command+V and the like themselves: in other programs,
  those come from the menu "Edit", and Kudari has no menu bar of its own.
- `look` gives the terminals the colors of macOS, light or dark as the settings want it or as macOS is.
  They change while Kudari runs, with the accent color as well. The lower corners of the window are
  round, and a material of macOS blurs what shines through the terminals where the settings want that.
- `settings` is the window with the settings, laid out as those of macOS: the search and the pages at
  the left, one page at the right. It makes Kudari the active program while it is open, and the
  terminals go below it. Its rows come from `pages` of the core, and it keeps their controls while the
  settings change. What the user does there arrives as mail, so that AppKit never calls into settings
  that are in use.
- `stage.rs` is a test program with a `main` of its own, as macOS opens windows only on the main thread
  and Rust runs no test there. `cargo test` starts it. It opens the settings and
  builds the dialogs, uses their controls, leaves pictures of all of them and prints a few pages. The CI
  keeps those as `pictures-macos`. `tests/macos/gui.py` uses the whole program with keys and the mouse.
- `files` and `print` ask for a file or a printer for the output of a terminal, as sheets of the window
  like the dialogs. The pages are a view that macOS draws page by page, for the preview as well.
- `notices` shows the notifications in the notification center, and a click on one opens the window.
  macOS has those and the login items only for a program in a bundle. Without one, Kudari writes the
  notifications to the log, and the settings leave out the switch for the login.
- AI agents come over a Unix socket in the folder for temporary files that macOS gives each user. Each
  dialog has a number that its answer names: an agent can end while the user answers, and the answer
  must not go to the next dialog.
- `reader` is for VoiceOver. AppKit knows the buttons and fields, but not what Kudari draws itself. So
  each terminal in front has a part with its text, and each tab has one that brings it to the front or
  opens its menu. VoiceOver asks for the text when it needs it. While it runs, it also hears of the
  echo of a key, the cursor that the user moved and the selection. New output it hears as an
  announcement, as in the other interfaces.
- `carry` reads files, addresses and text that the mouse drops on a terminal, and starts the drag of
  selected text out of one. `grip` is the lower edge of the window, which changes its height; the
  settings get it once, when the user lets go. `failed` covers the terminals with the reason why a
  shell did not start, and a button for another try.
- `menu` builds menus of macOS from those of the core. An open menu leaves the code that opened it
  waiting until it closes. So the run loop opens it, not the queue that brings what the terminals
  report, and the terminals go on below an open menu.
- `screens` names the screens as macOS shows them, and counts the area that the menu bar and the Dock
  leave free.
- `view` passes keys, input methods and the mouse on to `surface` of the core. A key goes through the
  input method of macOS unless Control or Command is held, and the input method tells whether it typed
  a text, composes one, or does what the key stands for, as Return. Option types characters on a Mac,
  as `@` on a German keyboard, and counts as Alt only where it types none of its own. Command is Meta.
- `keys` names the keys by their place on the keyboard, which is the same in every layout. It also has
  the shortcuts of this interface, which the store of the settings hands to the core through
  `Store::own_shortcuts`: with Command, as other terminals have them, as Option types characters. The
  settings keep the names of the core for them, and `symbols` writes them as macOS does.
- `picture` is the `Sheet` of this interface. It keeps what to draw for each line until the line
  changes, and Core Graphics draws it in the view, as every text of macOS: neither shaders nor an
  atlas of glyphs are needed. Core Graphics also draws without a screen, so the tests on the CI see the
  pixels of a frame.
- `fonts` gets the glyphs from Core Text. Without a font in the settings, the terminals take the
  monospaced font of the system, in the size of the font for columns that the user chose in macOS.
- `post` brings what the threads of the terminals report to the main thread, and wakes the window
  when the programs are due for a look or a cursor blinks.
- `language` takes the order of languages from the settings of macOS.
- Its settings are in `~/Library/Application Support/Kudari/kudari.ini`.

## Drawing

Before each frame, `frames` tells whether the lines that changed are enough or the whole frame
has to be drawn, as with a selection or the matches of a search, which the emulator tells no
changes of. `render` gives the frame as paints: fills, shades and texts with their places,
colours and styles. `RkImageItem` in `kudari-qt` draws them in one of two ways, which the setting
`Appearance/Renderer` chooses: `auto` (the default) takes the graphics card where Qt Quick
draws through its RHI, `gpu` the same, `cpu` the processor everywhere.

`canvas` draws the paints with the fonts of the terminal on whatever an interface gives it: it
finds the glyphs of the texts and groups them by font and colour. In `kudari-qt` that is a
`QPainter`, or the graphics card through `quads`.

On the graphics card, a frame is geometry: two triangles for each fill and glyph, in the
order the frame paints them, with a material and shaders of Kudari's own. `quads` in the core
builds it; the interface uploads the corners and the part of the atlas that changed.

- Each glyph is drawn once by `QPainter` into an atlas of the item, white or in its own
  colours, at its place within a pixel of the device, and cut to its pixels. A glyph shown
  at the same place within a pixel covers the same pixels as in a painted frame. A text
  that no font has glyphs for becomes a tile of its own, as `drawText` draws it.
- A fill takes a white pixel of the atlas, so that fills and glyphs keep their order.
- The badge lies between the background and the cells as an image of its own, drawn
  anew only when it changes; the geometry has a layer under it and those of the lines over
  it. `badge` lays it out; the platform only measures and draws its text.
- The corners of each line are kept apart, in what lies under its glyphs, its glyphs and
  what lies over them, and the geometry is put together from them in the order a whole
  frame paints them, in a buffer for every eight lines. A frame of lines that changed builds
  only theirs; scrolling, a selection or a new size build all. The item keeps no image of its
  frames.
- A frame that does not fit in the atlas is painted instead, and the atlas starts again.

The shaders are in `crates/qt/shaders`, baked by `tools/shaders.py` into `.qsb` files with
the variants for every backend of Qt Quick; builds need no Qt Shader Tools.

With the processor, and with the software renderer of Qt Quick, `QPainter` paints the frame
into an image of the item, and a frame of a few changed lines paints only those, into the
image of the frame before. The texture of the image keeps its storage on the graphics card
and takes only the parts that changed.

On both ways, the cursor has an image of its own over the frame, so that blinking and a
cursor that moves alone draw only its cells.

## Steps

Every step is one or a few commits. After each, the KDE version behaves as before, the unit
and GUI tests pass, and the coverage stays at 90% or more.

1. **Workspace.** `crates/core` holds the modules that are neutral already: sessions,
   keytab, box drawing, colors, the INI reader, the settings model with a storage trait,
   and the random input for tests. KConfig becomes one implementation of the storage.
2. **Input.** Own key and modifier types replace Qt's key codes. Key sequences, the kitty
   keyboard protocol, the keypad, mouse reports and the preparation of pasted text move
   into the core; Qt only translates its events.
3. **View.** Selection, selection mode, search, links and scrolling move from the terminal
   item into the core and work in cells instead of pixels.
4. **Frame.** The core resolves colors and gives the shapes of cursors, underlines and box
   drawing; the terminal item paints the frame with `QPainter` and nothing else.
5. **App.** The logic of the controller moves into `core::app` with commands and effects;
   the Qt controller becomes an adapter. Dialogs become asynchronous.
6. **Services.** Traits for the global shortcut, notifications, the clipboard, opening
   links, theme colors, window placement, and a hook for translations.
7. **Agents.** The agent interface and `kudari mcp` get a transport trait; D-Bus stays in
   the KDE front end.
8. **Operating system.** Process information and signals go behind a trait. The CI builds
   and tests the core on Windows and macOS as well, so assumptions of Linux show up early.
   On Unix, what the system tells about a process is a `Table` of its own: `/proc` on Linux,
   `libproc` and `sysctl` on macOS, which has no `/proc`.

All eight steps are complete, and the Windows front end below builds on the same core.

## Windows

The Windows front end offers what the KDE one does, in the way Windows does it. What has no
counterpart there stays out: the import from Yakuake and the effects of KWin. Scripts use
`kudari call` instead of D-Bus. It needs Windows 11: Windows 10 gets no updates since October 2025.

### Layout

```
crates/core      unchanged: everything without Qt
crates/qt        kudari-qt: the terminal item, the Qt keys, the terminal backend, the
                 controller, a C++ bridge for plain Qt (menus, file and print dialogs,
                 badge, fonts) and the QML of the terminal pane
(root)           kudari: Kirigami pages, KDE Frameworks, D-Bus, KConfig
crates/windows   kudari-windows: Fluent pages, Win32, the named pipe, an INI file
crates/console   kudari-console: kudari.com, for the console
```

The controller is a QObject of cxx-qt and cannot be generic, so it reaches its front end
through a trait object set at startup: the services of step 6, and what only the shell of a
front end has, such as menus, actions with their shortcuts and the dialogs. The
QML of KDE imports Kirigami, so the terminal pane in kudari-qt does without it and takes its
colors and spacing from a small theme object instead, while tabs and window have their own
QML per front end. The front ends share the settings pages as well, with the parts of their forms
per front end (step 9 below).

### Steps

Each step leaves the KDE version as it was, with all its tests passing.

1. **The last dialogs.** Saving the output, printing and the size of the scrollback still
   open dialogs with a nested event loop. They become asynchronous like the questions, since
   both front ends share the controller.
2. **kudari-qt.** The shared Qt parts move out of the KDE package, and the controller gets
   its trait object. The KDE version behaves as before, which the GUI test shows.
3. **The terminal on Windows.** The backend builds on Windows, with ConPTY through
   `alacritty_terminal`. `process::windows` implements `Programs` from the process tree
   (`CreateToolhelp32Snapshot`): busy while the shell has children, the name of the newest
   one. Only interrupting (Ctrl+C), terminating and killing exist there, so `Programs` says
   which signals it supports and the menu shows only those. Flow control does nothing. A
   reader between the PTY and the emulator picks up OSC 7 and `OSC 9;9` for the working
   directory and OSC 133 for the prompt. Linux keeps `/proc` and uses the same marks where
   a shell sends them.
4. **Shells.** New tabs start Command Prompt, Windows PowerShell 5, PowerShell 7 or a WSL
   distribution (from `wsl.exe --list --quiet`), and the setting names the default. Kudari
   sets up shell integration itself: a `PROMPT` with OSC 133 and `OSC 9;9` for the Command Prompt,
   and a prompt function for PowerShell. Their OSC 133 marks carry a random key of the
   terminal, and where a terminal has a key, marks without it do not count: a file shown with `cat`
   or `Get-Content` cannot fake a prompt. A setting turns it off.
5. **A window.** Kudari for Windows opens a borderless, topmost window with the
   FluentWinUI3 style, on the screen under the pointer and within its work area, with tabs,
   splits and terminals. It slides in through a QML animation, as there is no compositor
   effect for it. Settings live in `%APPDATA%\Kudari\kudari.ini`, which needs a writer
   next to the INI reader of the core. The translations of `po/` go into the binary, read by
   a small gettext reader in the core that knows contexts.
6. **Services.** The global shortcut through `RegisterHotKey`. F12 belongs to the debugger,
   so the first start asks for another key. The clipboard of Qt, without a primary
   selection. Toast notifications in the group of their event, which need the identity of the
   MSIX package, falling back to the tray. Links through `ShellExecuteW`. Accent color and light or dark mode from the
   settings of Windows, Mica or Acrylic through `DwmSetWindowAttribute` on Windows 11. A
   tray icon, a single instance, and a second start that toggles the window.
7. **Agents.** The agent interface goes over a named pipe for the user only: a security
   descriptor with the user's SID, `PIPE_REJECT_REMOTE_CLIENTS`, and
   `FILE_FLAG_FIRST_PIPE_INSTANCE` against a program that opens the name first. One
   connection is one agent, and `GetNamedPipeClientProcessId` names its program for the
   question, which the window shows in its QML with a button in the tab bar that ends the
   access. `kudari mcp` connects with `SECURITY_IDENTIFICATION`, checks that the
   server runs as the same user, and implements `mcp::Instance` over the pipe. The core
   has the pipe in `pipe` and the lines that cross it in `remote`, with a Unix socket for
   the same elsewhere. PSReadLine has no bracketed paste, so while commands wait for the
   user's Return, an agent types only between the signed OSC 133 marks of the command line
   and of the command. The vi mode of PSReadLine gets no mark of a command line, as keys act
   there instead of going into it. Without the
   shell integration of Kudari, an agent cannot type.
8. **Packages.** The program, `kudari.exe` in the packages and `kudari-windows.exe` as cargo
   builds it beside the `kudari` of KDE, is a program without a console, so that none opens with
   the window. `mcp`, `--version` and `--help` write to the console they came from. Shells do
   not wait for such a program, so beside it lies `kudari.com` from `crates/console`, a
   program of the console without Qt. Shells find it before `kudari.exe`, and it runs these
   commands with `kudari.exe` and waits for them, or starts the window on its own. The alias
   of the package starts it under the name `kudari-console.exe`.
   `tools/windows-package.ps1` gathers it with Qt (`windeployqt`), the runtime of Visual
   C++ and the licenses, signs it, and makes a ZIP archive and an MSIX package with the
   alias `kudari`. The certificate is self-signed for now: the CI signs with a throwaway
   one and installs the package, a release with the one in its secrets. winget installs
   the ZIP archive, as it trusts no self-signed package. The SBOM of the crates gets Qt and
   the runtime added. `tests/windows/gui.ps1` drives the window through UI Automation, as a
   screen reader would: tabs, menus, the about dialog, every page of the settings, a switch
   there, and quitting.
9. **Parity with KDE.** What the KDE version offers in its window, Windows offers as well:
   the grip below the tab bar, a tab bar that does what the one of KDE does, and the
   settings. Their pages live in kudari-qt and are the
   same for both. They import the directory `qrc:/qml/form`, where each front end puts the
   parts of its forms with the API of Kirigami Addons' FormCard: thin wrappers around it on
   KDE (`qml/form`), Fluent controls on Windows (`crates/windows/qml/form`). `tests/check.py`
   lints the pages against both. What belongs to one front end only, such as themes, D-Bus
   or the choice of shells, the pages show where `Controller::supports` says so. The
   shortcuts have a page of their own on Windows, with the global one, and the first start
   offers another global one, as F12 alone belongs to the debugger there. Where KDE has
   themes, Windows lets the user choose light or dark instead of following the system,
   through `QStyleHints::setColorScheme`. The menus of the bar are windows of their own
   (`Popup.Window`), so that they reach beyond the window, and open upwards at the bottom
   of the screen.

All nine steps are complete.

### Decisions

- The global shortcut is Ctrl+F12 by default. F12 alone belongs to the debugger, Win+` to
  the drop-down window of Windows Terminal, and Ctrl+` to the terminal of VS Code. The first
  start offers another key.
- Windows 11 only, as Microsoft no longer updates Windows 10.
- A certificate of Kudari's own signs the packages, without costs or a third party. Users
  trust it once for the MSIX package. winget installs the ZIP archive, as it trusts no
  self-signed package.
- Kudari loads libraries only from its own folder, from System32 and from the folder of Qt,
  never from the working directory or PATH (`SetDefaultDllDirectories` at the start of
  `main`). `alacritty_terminal` looks for `conpty.dll` with every new terminal, and a library
  of that name in the folder Kudari was started in would otherwise run inside it. The
  packages carry `conpty.dll` with its `OpenConsole.exe` from Windows Terminal next to
  `kudari.exe`, signed by Microsoft and checked against a pinned checksum: the console host of
  Windows takes the output of programs many times slower. Where `OpenConsole.exe` is missing
  or blocked, `conpty.dll` starts the console host of Windows.

## Windows with WinUI 3, a draft

`crates/winui` is an interface with the controls of Windows 11 in plain Rust, without Qt. It is
no part of a release: its library, `windows-reactor`, is a preview, and Kudari for Windows stays
with Qt until that changes. The draft keeps the core honest about what an interface needs, and
the CI builds and tests it with every change: `tests/windows/winui.ps1` drives its window.

- It is a workspace of its own with its own lock file, as `fuzz` is, so that nothing else
  downloads the libraries of Microsoft. They come from one commit, as their last release lacks
  the mouse wheel.
- `terminals` passes keys and the mouse on to `surface` of the core, draws its frames with
  Direct3D 11 and the shapes over them with Direct2D. `fonts` gets the glyphs from DirectWrite.
- `window` and `settings` show the tabs, the menus, the dialogs and the pages of the core with
  controls of WinUI. What the dialogs, the search and the settings do is in the core as well.
- `input` is a window of its own for the keyboard, on a thread of its own, as the library
  has no dead keys and no input methods. `reader` gives the text to screen readers there.
- The library builds the whole window again with each message. Output, keys and timers
  therefore go past it, through `post`, and only what shows in the controls goes to it.
- `slide` moves the window down and up again, once for each frame of the desktop, also past the
  library.
- The library does not tell where a control is. `drag` moves tabs by what each of them hears of
  the pointer.
- WinUI does not start where `SetDefaultDllDirectories` limits the folders of libraries. The
  draft takes the working directory out of the search with `SetDllDirectoryW`, and
  `conpty.dll` names its folders itself.
- Its settings are in `%APPDATA%\Kudari-WinUI\kudari.ini`, apart from those of Kudari, and so is
  its entry for the start with the session.
- `notices` shows the notifications of Windows, which needs no package for that: a name in the
  registry is enough. A click on one opens the window, and those left go as the user sees it.
- `print` asks for a printer with the dialog of Windows and writes the pages of `paper` with GDI.
- Without a graphics card, or with `Appearance/Renderer` as `cpu`, WARP of Windows draws the same
  frames with the processor.
- AI agents and scripts reach it over the pipe of Kudari, with `kudari-winui mcp` and
  `kudari-winui call`. Where Kudari itself runs already, they reach that one.
